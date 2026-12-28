#![allow(dead_code)] // 每个测试文件只用到其中一部分

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use ms_net::{Conn, Endpoint, FilesEndpoint, Identity, MsgRecvStream, MsgSendStream};
use ms_proto::{Msg, PairCommit, PairReveal};
use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, ring};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::sign::{CertifiedKey, SingleCertAndKey};
use rustls::{DigitallySignedStruct, Error, SignatureScheme};
use sha2::{Digest, Sha256};

pub const INPUT: &str = "fesilent-mouse/3";
pub const FILES: &str = "fesilent-mouse-files/3";

pub fn loopback() -> SocketAddr {
    ([127, 0, 0, 1], 0).into()
}

/// 出问题时让测试报错，而不是一直挂着。
pub async fn soon<F: Future>(future: F) -> F::Output {
    tokio::time::timeout(Duration::from_secs(10), future)
        .await
        .expect("等太久了")
}

pub struct Pair {
    pub listener: Endpoint,
    pub listener_id: Identity,
    pub dialer_id: Identity,
    pub accepted: Conn,
    pub dialed: Conn,
}

/// 两个端点用键鼠连接连好。
pub async fn pair() -> Pair {
    let (listener_id, dialer_id) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let listener = Endpoint::new(loopback(), &listener_id).unwrap();
    let dialer = Endpoint::new(loopback(), &dialer_id).unwrap();
    let addr = listener.local_addr().unwrap();
    let (accepted, dialed) =
        soon(async { tokio::join!(listener.accept(), dialer.connect(addr)) }).await;
    Pair {
        listener,
        listener_id,
        dialer_id,
        accepted: accepted.unwrap().unwrap(),
        dialed: dialed.unwrap(),
    }
}

/// 用文件端点拨进来的连接：(接受方, 拨出方)。
pub async fn file_link() -> (Endpoint, Conn, Conn) {
    let listener = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let dialer = FilesEndpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let addr = listener.local_addr().unwrap();
    let (accepted, dialed) =
        soon(async { tokio::join!(listener.accept(), dialer.connect(addr)) }).await;
    (listener, accepted.unwrap().unwrap(), dialed.unwrap())
}

/// 开一条流并把第一条消息送到，返回两端。
pub async fn stream(
    from: &Conn,
    to: &Conn,
    first: &ms_proto::Msg,
) -> (MsgSendStream, MsgRecvStream) {
    let mut tx = from.open_msg_stream().await.unwrap();
    tx.send(first).await.unwrap();
    let mut rx = soon(to.accept_msg_stream()).await.unwrap();
    assert_eq!(&soon(rx.recv()).await.unwrap().unwrap(), first);
    (tx, rx)
}

#[derive(Debug)]
struct TrustAnyone(CryptoProvider);

impl ServerCertVerifier for TrustAnyone {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        unreachable!()
    }
    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// 出示 `cert` 的证书、却用 `key` 的私钥签名；两者相同就是正常身份。
pub fn credentials(cert: &Identity, key: &Identity) -> Arc<SingleCertAndKey> {
    let key = PrivateKeyDer::Pkcs8(key.key_der().to_vec().into());
    let key = ring::sign::any_supported_type(&key).unwrap();
    let chain = vec![CertificateDer::from(cert.cert_der().to_vec())];
    Arc::new(SingleCertAndKey::from(CertifiedKey::new(chain, key)))
}

/// 不经过 ms-net、直接用 quinn 拨号的客户端，用来扮演不守规矩的对端。
pub fn raw_client(alpn: &str, credentials: Option<Arc<SingleCertAndKey>>) -> quinn::Endpoint {
    let provider = Arc::new(ring::default_provider());
    let builder = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(TrustAnyone(ring::default_provider())));
    let mut tls = match credentials {
        Some(credentials) => builder.with_client_cert_resolver(credentials),
        None => builder.with_no_client_auth(),
    };
    tls.alpn_protocols = vec![alpn.into()];
    let mut endpoint = quinn::Endpoint::client(loopback()).unwrap();
    let crypto = QuicClientConfig::try_from(tls).unwrap();
    endpoint.set_default_client_config(quinn::ClientConfig::new(Arc::new(crypto)));
    endpoint
}

/// 同上，扮演服务端。
pub fn raw_server(alpn: &str, credentials: Arc<SingleCertAndKey>) -> quinn::Endpoint {
    let provider = Arc::new(ring::default_provider());
    let mut tls = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_cert_resolver(credentials);
    tls.alpn_protocols = vec![alpn.into()];
    let crypto = QuicServerConfig::try_from(tls).unwrap();
    quinn::Endpoint::server(
        quinn::ServerConfig::with_crypto(Arc::new(crypto)),
        loopback(),
    )
    .unwrap()
}

/// 裸连接上的一条消息：4 字节小端长度 + 内容。
pub fn frame(msg: &Msg) -> Vec<u8> {
    let mut body = Vec::new();
    msg.encode_into(&mut body).unwrap();
    [&u32::try_from(body.len()).unwrap().to_le_bytes(), &*body].concat()
}

/// 从裸连接的流里读一条消息。
pub async fn read_msg(rx: &mut quinn::RecvStream) -> Msg {
    let mut len = [0; 4];
    soon(rx.read_exact(&mut len)).await.unwrap();
    let mut body = vec![0; u32::from_le_bytes(len) as usize];
    soon(rx.read_exact(&mut body)).await.unwrap();
    Msg::decode(&body).unwrap()
}

pub fn commitment(nonce: &[u8; 32], fingerprint: &[u8; 32]) -> [u8; 32] {
    Sha256::new()
        .chain_update(nonce)
        .chain_update(fingerprint)
        .finalize()
        .into()
}

/// 一个裸客户端，加密握手完成，还没有核对配对码：(监听端, 监听端指纹, 裸端指纹, 裸连接)。
pub async fn raw_dial() -> (Endpoint, [u8; 32], [u8; 32], quinn::Connection) {
    let listener_id = Identity::generate().unwrap();
    let listener = Endpoint::new(loopback(), &listener_id).unwrap();
    let id = Identity::generate().unwrap();
    let client = raw_client(INPUT, Some(credentials(&id, &id)));
    let dialing = client
        .connect(listener.local_addr().unwrap(), "test")
        .unwrap();
    // 要有人在等，监听端才会应答；取消等待不影响已经开始的握手。
    let raw = tokio::select! {
        raw = soon(dialing) => raw.unwrap(),
        _ = listener.accept() => panic!("还没核对配对码就接受了"),
    };
    (listener, listener_id.fingerprint(), id.fingerprint(), raw)
}

/// 一个守规矩的裸客户端，已经连上 `listener`：(我们这端, 裸连接)。
pub async fn raw_peer() -> (Endpoint, Conn, quinn::Connection) {
    let (listener, _, own, raw) = raw_dial().await;
    let nonce = [7; 32];
    let hash = commitment(&nonce, &own);
    let mut tx = raw.open_uni().await.unwrap();
    for msg in [PairCommit { hash }.into(), PairReveal { nonce }.into()] {
        tx.write_all(&frame(&msg)).await.unwrap();
    }
    let accepted = soon(listener.accept()).await.unwrap().unwrap();
    // 把对方核对用的那条流取走，之后接受到的就是测试自己开的流。
    raw.accept_uni().await.unwrap();
    (listener, accepted, raw)
}
