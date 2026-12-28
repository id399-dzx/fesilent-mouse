use sha2::{Digest, Sha256};

use crate::Result;
use crate::error::unusable_identity;

/// 本机身份：一张自签证书和它的私钥。
#[derive(Clone)]
pub struct Identity {
    cert: Vec<u8>,
    key: Vec<u8>,
}

impl Identity {
    /// 新的 Ed25519 自签证书。
    pub fn generate() -> Result<Self> {
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ED25519).map_err(unusable_identity)?;
        let cert = rcgen::CertificateParams::new(["fesilent-mouse".to_owned()])
            .and_then(|params| params.self_signed(&key))
            .map_err(unusable_identity)?;
        Ok(Self::from_der(cert.der().to_vec(), key.serialize_der()))
    }

    /// 从磁盘读回来的证书和 PKCS#8 私钥；内容不对要到建立端点时才报错。
    pub fn from_der(cert: Vec<u8>, key: Vec<u8>) -> Self {
        Self { cert, key }
    }

    /// 证书 DER。
    pub fn cert_der(&self) -> &[u8] {
        &self.cert
    }

    /// PKCS#8 私钥 DER。
    pub fn key_der(&self) -> &[u8] {
        &self.key
    }

    /// 证书 DER 的 SHA-256。
    pub fn fingerprint(&self) -> [u8; 32] {
        fingerprint(&self.cert)
    }
}

pub(crate) fn fingerprint(cert_der: &[u8]) -> [u8; 32] {
    Sha256::digest(cert_der).into()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 局域网广播用的编号：指纹前 16 字节的小写十六进制，32 个字符。
pub fn discovery_id(fingerprint: &[u8; 32]) -> String {
    let mut id = hex(fingerprint);
    id.truncate(32);
    id
}
