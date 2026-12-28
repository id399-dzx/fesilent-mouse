use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use ms_proto::PROTO_VER;
use quinn::{EndpointConfig, TransportConfig, VarInt};
use tokio::sync::Mutex;
use tokio::task::JoinSet;

use crate::socket::Socket;
use crate::{Conn, Identity, Result, tls};

/// 同时进行的握手上限，免得有人只开头不收尾，占满内存。
const MAX_HANDSHAKES: usize = 64;

/// 键鼠连接的协议标识。
pub(crate) fn input_alpn() -> Vec<u8> {
    format!("fesilent-mouse/{PROTO_VER}").into_bytes()
}

/// 文件连接的协议标识。
pub(crate) fn files_alpn() -> Vec<u8> {
    format!("fesilent-mouse-files/{PROTO_VER}").into_bytes()
}

/// 监听，也能主动连别人；拨出的是键鼠连接，两种连接都接受。
#[derive(Clone)]
pub struct Endpoint {
    dialer: Dialer,
    handshakes: Arc<Mutex<JoinSet<Result<Conn>>>>,
}

impl Endpoint {
    /// 绑定端口并开始监听。要在 tokio 运行时里调用。
    pub fn new(bind: SocketAddr, identity: &Identity) -> Result<Self> {
        let mut transport = transport();
        // 网络堵住时丢掉最旧的光标位置，不排队。
        transport.datagram_send_buffer_size(4 * 1024);
        let transport = Arc::new(transport);

        let crypto = tls::server(identity, vec![input_alpn(), files_alpn()])?;
        let mut server = quinn::ServerConfig::with_crypto(Arc::new(crypto));
        server.transport_config(transport.clone());

        let crypto = tls::client(identity, input_alpn())?;
        // DSCP 46（EF）：键鼠包优先送。
        let dialer = Dialer::new(bind, 46, identity, crypto, transport, Some(server))?;
        Ok(Self {
            dialer,
            handshakes: Arc::default(),
        })
    }

    /// 实际绑定的地址。
    pub fn local_addr(&self) -> Result<SocketAddr> {
        Ok(self.dialer.endpoint.local_addr()?)
    }

    /// 拨出一条键鼠连接。
    pub async fn connect(&self, addr: SocketAddr) -> Result<Conn> {
        self.dialer.connect(addr).await
    }

    /// 等下一个连接完成握手；端点关闭后返回 `None`。可以随时取消，进行到一半的握手不会丢。
    ///
    /// 有人握手失败时返回 `Some(Err(_))`，端点本身仍然可用。
    pub async fn accept(&self) -> Option<Result<Conn>> {
        // 握手各自进行，一个卡住的对端不会挡住别人。
        let mut handshakes = self.handshakes.lock().await;
        loop {
            tokio::select! {
                Some(Ok(result)) = handshakes.join_next() => return Some(result),
                incoming = self.dialer.endpoint.accept(), if handshakes.len() < MAX_HANDSHAKES => {
                    let (incoming, own) = (incoming?, self.dialer.fingerprint);
                    handshakes.spawn(async move { Conn::establish(incoming, &own).await });
                }
                else => {}
            }
        }
    }

    /// 关掉所有连接并等它们收尾。
    pub async fn close(&self) {
        self.dialer.endpoint.close(VarInt::from_u32(0), b"");
        self.dialer.endpoint.wait_idle().await;
    }

    /// 底层套接字的句柄，给上层设置 Windows 的网络优先级用；端点还在时才有效。
    #[cfg(windows)]
    pub fn raw_socket(&self) -> std::os::windows::io::RawSocket {
        self.dialer.raw_socket
    }
}

/// 只用来拨出文件专用连接。
pub struct FilesEndpoint(Dialer);

impl FilesEndpoint {
    /// 绑定端口，不监听。要在 tokio 运行时里调用。
    pub fn new(bind: SocketAddr, identity: &Identity) -> Result<Self> {
        let mut transport = transport();
        // 缓冲小一些，上层停止写入后网络很快就空下来，限速才有效。
        transport
            .send_window(4 * 1024 * 1024)
            .datagram_receive_buffer_size(None);
        let crypto = tls::client(identity, files_alpn())?;
        // DSCP 8（CS1）：文件包给别的流量让路。
        Dialer::new(bind, 8, identity, crypto, Arc::new(transport), None).map(Self)
    }

    /// 拨出一条文件连接。
    pub async fn connect(&self, addr: SocketAddr) -> Result<Conn> {
        self.0.connect(addr).await
    }

    /// 底层套接字的句柄，给上层设置 Windows 的网络优先级用；端点还在时才有效。
    #[cfg(windows)]
    pub fn raw_socket(&self) -> std::os::windows::io::RawSocket {
        self.0.raw_socket
    }
}

/// 两种端点共用的部分：套接字和拨号。
#[derive(Clone)]
struct Dialer {
    endpoint: quinn::Endpoint,
    /// 本机证书的指纹。
    fingerprint: [u8; 32],
    #[cfg(windows)]
    raw_socket: std::os::windows::io::RawSocket,
}

impl Dialer {
    fn new(
        bind: SocketAddr,
        dscp: u32,
        identity: &Identity,
        crypto: quinn::crypto::rustls::QuicClientConfig,
        transport: Arc<TransportConfig>,
        server: Option<quinn::ServerConfig>,
    ) -> Result<Self> {
        let runtime = quinn::default_runtime()
            .ok_or_else(|| io::Error::other("要在 tokio 运行时里建立端点"))?;
        let socket = Arc::new(Socket::bind(bind, dscp)?);
        #[cfg(windows)]
        let raw_socket = std::os::windows::io::AsRawSocket::as_raw_socket(&socket.io);
        let config = EndpointConfig::default();
        let mut endpoint =
            quinn::Endpoint::new_with_abstract_socket(config, server, socket, runtime)?;
        let mut client = quinn::ClientConfig::new(Arc::new(crypto));
        client.transport_config(transport);
        endpoint.set_default_client_config(client);
        Ok(Self {
            endpoint,
            fingerprint: identity.fingerprint(),
            #[cfg(windows)]
            raw_socket,
        })
    }

    async fn connect(&self, addr: SocketAddr) -> Result<Conn> {
        // 名字只是 TLS 要求填的，身份只看指纹。
        let connecting = self.endpoint.connect(addr, "fesilent-mouse")?;
        Conn::establish(connecting, &self.fingerprint).await
    }
}

/// 两种连接共用的传输参数。
fn transport() -> TransportConfig {
    let mut config = TransportConfig::default();
    config
        .max_idle_timeout(Some(VarInt::from_u32(8_000).into()))
        .keep_alive_interval(Some(Duration::from_secs(3)))
        // 只用单向流；没读走的数据默认不封顶，对端开很多流就能占满内存。
        .max_concurrent_bidi_streams(VarInt::from_u32(0))
        .receive_window(VarInt::from_u32(16 * 1024 * 1024));
    config
}
