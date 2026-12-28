use std::collections::BTreeSet;
use std::time::Duration;

use ms_proto::{Msg, PairCommit, PairReveal};
use rustls::crypto::ring::default_provider;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::time::timeout;

use crate::identity::hex;
use crate::{Conn, NetError, Result};

/// 核对配对码的时限；正常只要两个来回。
const PATIENCE: Duration = Duration::from_secs(5);

/// 两端各出一个随机数，算出 6 位配对码。
///
/// 先交换摘要，都到齐了才公开随机数：中间人看到任何数字之前就得把自己的定死，
/// 没法反复试到两边显示同一个数。
pub(crate) async fn agree(conn: &Conn, own: &[u8; 32]) -> Result<String> {
    timeout(PATIENCE, exchange(conn, own))
        .await
        .map_err(|_| NetError::Pairing)?
}

async fn exchange(conn: &Conn, own: &[u8; 32]) -> Result<String> {
    let mut nonce = [0; 32];
    default_provider()
        .secure_random
        .fill(&mut nonce)
        .map_err(|_| std::io::Error::other("系统给不出随机数"))?;
    let mut tx = conn.open_msg_stream().await?;
    let hash = commitment(&nonce, own);
    tx.send(&PairCommit { hash }.into()).await?;

    let mut rx = conn.accept_msg_stream().await?;
    let Some(Msg::PairCommit(theirs)) = rx.recv().await? else {
        return Err(NetError::Pairing);
    };
    tx.send(&PairReveal { nonce }.into()).await?;
    let Some(Msg::PairReveal(revealed)) = rx.recv().await? else {
        return Err(NetError::Pairing);
    };
    let peer = conn.peer_fingerprint();
    if commitment(&revealed.nonce, &peer) != theirs.hash {
        return Err(NetError::Pairing);
    }
    Ok(pairing_code((own, &nonce), (&peer, &revealed.nonce)))
}

/// 随机数的摘要。算进自己的指纹，对方就不能把我们的照搬回来。
fn commitment(nonce: &[u8; 32], fingerprint: &[u8; 32]) -> [u8; 32] {
    Sha256::new()
        .chain_update(nonce)
        .chain_update(fingerprint)
        .finalize()
        .into()
}

/// 一端的指纹和随机数。
type Side<'a> = (&'a [u8; 32], &'a [u8; 32]);

/// 两端先排序，才能算出同一个数。
fn pairing_code(a: Side, b: Side) -> String {
    let hash = [a.min(b), a.max(b)]
        .into_iter()
        .fold(Sha256::new(), |hash, (fingerprint, nonce)| {
            hash.chain_update(fingerprint).chain_update(nonce)
        })
        .finalize();
    let number = hash
        .iter()
        .fold(0, |rest, byte| (rest * 256 + u32::from(*byte)) % 1_000_000);
    format!("{number:06}")
}

/// 信任的对方指纹；直接存成 JSON 文件，内容是有序不重复的十六进制字符串。
#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct TrustStore {
    fingerprints: BTreeSet<String>,
}

impl TrustStore {
    /// 信任这个指纹。
    pub fn trust(&mut self, fingerprint: &[u8; 32]) {
        self.fingerprints.insert(hex(fingerprint));
    }

    /// 撤销信任；原来有才返回 `true`。
    pub fn revoke(&mut self, fingerprint: &[u8; 32]) -> bool {
        self.fingerprints.remove(&hex(fingerprint))
    }

    /// 是否信任这个指纹。
    pub fn is_trusted(&self, fingerprint: &[u8; 32]) -> bool {
        self.fingerprints.contains(&hex(fingerprint))
    }

    /// 是否一个都没有。
    pub fn is_empty(&self) -> bool {
        self.fingerprints.is_empty()
    }

    /// 有没有信任的指纹对应这个广播编号；编号必须是完整的 32 个字符。
    pub fn contains_discovery_id(&self, id: &str) -> bool {
        self.fingerprints
            .iter()
            .any(|fingerprint| fingerprint.get(..32) == Some(id))
    }
}
