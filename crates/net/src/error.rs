use rustls::AlertDescription;

/// 本库的结果类型。
pub type Result<T> = std::result::Result<T, NetError>;

/// 连接、收发或发现过程中的错误。
#[derive(Debug, thiserror::Error)]
pub enum NetError {
    /// 对方不支持我们的协议标识。
    #[error("两台电脑上的软件版本不同，请都更新到最新版")]
    VersionMismatch,
    /// 证书或私钥生成不了、读不懂或不配套。
    #[error("本机的身份证书无法使用：{0}")]
    Identity(String),
    /// 套接字建不起来或端口被占用。
    #[error("网络端口无法使用：{0}")]
    Io(#[from] std::io::Error),
    /// 地址不对或端点已关闭，拨号没有开始。
    #[error("无法向对方发起连接：{0}")]
    Connect(#[from] quinn::ConnectError),
    /// 握手失败，或已有的连接断了。
    #[error("与对方的连接失败或已断开：{0}")]
    Connection(quinn::ConnectionError),
    /// 握手完成了却没有对方的证书。
    #[error("对方没有出示身份证书")]
    NoPeerCertificate,
    /// 对方没按步骤核对配对码，或迟迟不回应。
    #[error("和对方核对配对码没有成功，连接已断开")]
    Pairing,
    /// 数据报太大，或对方不收。
    #[error("数据报发送失败：{0}")]
    Datagram(#[from] quinn::SendDatagramError),
    /// 消息流写到一半失败。
    #[error("向对方发送消息失败：{0}")]
    Write(#[from] quinn::WriteError),
    /// 这条流已经发完或放弃。
    #[error("这条消息流已经结束，不能再用")]
    StreamClosed(#[from] quinn::ClosedStream),
    /// 对方没收完就不再接收。
    #[error("对方中途停止了接收")]
    Stopped,
    /// 对方放弃了这条流，或连接断了。
    #[error("读取对方的消息失败：{0}")]
    Read(std::io::Error),
    /// 流在一条消息中间结束。
    #[error("对方的消息只收到一半就结束了")]
    Truncated,
    /// 对方声称的长度超过上限。
    #[error("对方声称消息有 {0} 字节，超过了上限")]
    TooLong(u32),
    /// 消息编解码失败。
    #[error(transparent)]
    Proto(#[from] ms_proto::ProtoError),
    /// 局域网发现出错。
    #[error("局域网发现出错：{0}")]
    Discovery(#[from] mdns_sd::Error),
}

impl NetError {
    /// 是不是对方自己停下的：放弃了这条流，或不再接收。网络断开不算。
    pub fn stopped_by_peer(&self) -> bool {
        match self {
            NetError::Stopped | NetError::Write(quinn::WriteError::Stopped(_)) => true,
            NetError::Read(error) => error
                .get_ref()
                .and_then(|error| error.downcast_ref::<quinn::ReadError>())
                .is_some_and(|error| matches!(error, quinn::ReadError::Reset(_))),
            _ => false,
        }
    }
}

impl From<quinn::ConnectionError> for NetError {
    fn from(error: quinn::ConnectionError) -> Self {
        use quinn::ConnectionError::{ConnectionClosed, TransportError};
        // 协议标识对不上时，发现问题的一方得到 TransportError，另一方得到 ConnectionClosed。
        let mismatch =
            quinn::TransportErrorCode::crypto(AlertDescription::NoApplicationProtocol.into());
        match error {
            TransportError(ref e) if e.code == mismatch => NetError::VersionMismatch,
            ConnectionClosed(ref e) if e.error_code == mismatch => NetError::VersionMismatch,
            other => NetError::Connection(other),
        }
    }
}

pub(crate) fn unusable_identity(error: impl std::fmt::Display) -> NetError {
    NetError::Identity(error.to_string())
}
