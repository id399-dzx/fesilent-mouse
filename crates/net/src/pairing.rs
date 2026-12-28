use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::identity::hex;

/// 6 位配对码。两个指纹先排序，两端才能算出同一个数。
pub(crate) fn pairing_code(secret: &[u8; 32], a: &[u8; 32], b: &[u8; 32]) -> String {
    let hash = Sha256::new()
        .chain_update(secret)
        .chain_update(a.min(b))
        .chain_update(a.max(b))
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
