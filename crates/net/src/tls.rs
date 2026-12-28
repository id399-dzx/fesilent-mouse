use std::sync::Arc;

use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use rustls::client::Resumption;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, ring, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::version::TLS13;
use rustls::{
    ClientConfig, DigitallySignedStruct, DistinguishedName, ServerConfig, SignatureScheme,
};

use crate::error::unusable_identity;
use crate::{Identity, Result};

type TlsResult<T> = std::result::Result<T, rustls::Error>;

/// 拨出方的加密配置，只提供 `alpn` 这一种协议标识。
pub(crate) fn client(identity: &Identity, alpn: Vec<u8>) -> Result<QuicClientConfig> {
    let verifier = Arc::new(KeyHolder(provider()));
    let (chain, key) = credentials(identity);
    let mut tls = ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&TLS13])
        .and_then(|builder| {
            builder
                .dangerous()
                .with_custom_certificate_verifier(verifier)
                .with_client_auth_cert(chain, key)
        })
        .map_err(unusable_identity)?;
    tls.alpn_protocols = vec![alpn];
    // 恢复旧会话会跳过证书；每次都完整握手，才能每次都确认对方持有私钥。
    tls.resumption = Resumption::disabled();
    QuicClientConfig::try_from(tls).map_err(unusable_identity)
}

/// 接受方的加密配置，`alpn` 里的协议标识都接受。
pub(crate) fn server(identity: &Identity, alpn: Vec<Vec<u8>>) -> Result<QuicServerConfig> {
    let verifier = Arc::new(KeyHolder(provider()));
    let (chain, key) = credentials(identity);
    let mut tls = ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&TLS13])
        .and_then(|builder| {
            builder
                .with_client_cert_verifier(verifier)
                .with_single_cert(chain, key)
        })
        .map_err(unusable_identity)?;
    tls.alpn_protocols = alpn;
    tls.send_tls13_tickets = 0; // 不发恢复凭据，理由同上
    QuicServerConfig::try_from(tls).map_err(unusable_identity)
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(ring::default_provider())
}

fn credentials(identity: &Identity) -> (Vec<CertificateDer<'static>>, PrivateKeyDer<'static>) {
    let chain = vec![identity.cert_der().to_vec().into()];
    (
        chain,
        PrivateKeyDer::Pkcs8(identity.key_der().to_vec().into()),
    )
}

/// 接受任何自签证书，只确认对方真的持有对应的私钥；信不信任由上层看指纹决定。
#[derive(Debug)]
struct KeyHolder(Arc<CryptoProvider>);

impl KeyHolder {
    fn verify(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> TlsResult<HandshakeSignatureValid> {
        verify_tls13_signature(
            message,
            cert,
            signature,
            &self.0.signature_verification_algorithms,
        )
    }

    fn schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

fn no_tls12() -> TlsResult<HandshakeSignatureValid> {
    Err(rustls::Error::General("只支持 TLS 1.3".into()))
}

impl ServerCertVerifier for KeyHolder {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> TlsResult<ServerCertVerified> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> TlsResult<HandshakeSignatureValid> {
        no_tls12()
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> TlsResult<HandshakeSignatureValid> {
        self.verify(message, cert, signature)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.schemes()
    }
}

impl ClientCertVerifier for KeyHolder {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> TlsResult<ClientCertVerified> {
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> TlsResult<HandshakeSignatureValid> {
        no_tls12()
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> TlsResult<HandshakeSignatureValid> {
        self.verify(message, cert, signature)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.schemes()
    }
}
