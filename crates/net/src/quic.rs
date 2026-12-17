//! QUIC 传输（quinn）：endpoint 建立、连接、消息收发（DEVELOPMENT.md §4.1）。
//!
//! 流划分见 SPEC.md §3：控制/键鼠/剪贴板走可靠流，鼠标移动走 Datagram。
//! 本模块提供 endpoint 与 connection 原语；持久会话循环在 T-204 之上构建。

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use quinn::{
    ClientConfig, Endpoint as QuinnEndpoint, EndpointConfig, ServerConfig, TokioRuntime,
    TransportConfig,
};
use rustls_pki_types::CertificateDer;

use ms_proto::{HEADER_LEN, MAX_PAYLOAD, Msg, decode, encode};

use crate::cert::{Identity, fingerprint_of};
use crate::qos::{DSCP_CS1, DSCP_EF, DscpUdpSocket};
use crate::verify::{AnyClientCert, AnyServerCert};

/// ALPN 协议标识。v1：全部输入走可靠流（旧版本仅支持此项）；v2：线路格式与消息
/// 编号完全相同，另约定鼠标移动可走不可靠数据报（SPEC §3）；v3：在 v2 基础上握手后
/// 互发 DeviceInfo（0x0C）；v4：在 v3 基础上同步设备名称（DeviceName 0x0D）；v5：线路
/// 格式不变，另声明本端监听 [`ALPN_FILES`] 文件专用连接；v6：在 v5 基础上支持跨屏拖放
/// 落点消息（DragDrop 0x0E）；v7：另支持被控端拖起文件、回到控制端松手（DragHold 0x35 /
/// DragPull 0x36）；v8：另支持拖动中告知对端显示文件图标（DragCarry 0x37）；v9：握手时互报
/// 操作系统（PlatformInfo 0x0F），同系统组合据此调整；v10：鼠标移动带发送时刻
/// （MouseMoveStamped 0x19），供接收端统计单程延迟抖动；v11：交换显示器物理尺寸（DisplayPhysical
/// 0x1A）；v12：对齐参考线（AlignGuide 0x1B）；v13：经连接同步本机与外设电量
/// （PeripheralBattery 0x1C）。两端按 TLS ALPN 协商到共同
/// 最高版本，新消息只发给支持它的对端。
const ALPN_V1: &[u8] = b"mouseshare/1";
const ALPN_V2: &[u8] = b"mouseshare/2";
const ALPN_V3: &[u8] = b"mouseshare/3";
const ALPN_V4: &[u8] = b"mouseshare/4";
const ALPN_V5: &[u8] = b"mouseshare/5";
const ALPN_V6: &[u8] = b"mouseshare/6";
const ALPN_V7: &[u8] = b"mouseshare/7";
const ALPN_V8: &[u8] = b"mouseshare/8";
const ALPN_V9: &[u8] = b"mouseshare/9";
const ALPN_V10: &[u8] = b"mouseshare/10";
const ALPN_V11: &[u8] = b"mouseshare/11";
const ALPN_V12: &[u8] = b"mouseshare/12";
const ALPN_V13: &[u8] = b"mouseshare/13";
/// 文件专用连接：发送方从低优先级（DSCP CS1）socket 拨向对端监听端口，只承载文件
/// 流（FileOffer/FileChunk/FileDone，线路格式同主连接），拥塞窗口与键鼠主连接分开。
const ALPN_FILES: &[u8] = b"mouseshare-files/1";
/// 数据报发送缓冲（字节）：约百余帧移动，覆盖 1kHz 鼠标约 0.1 秒。
const MOTION_DATAGRAM_SEND_BUFFER: usize = 4 * 1024;
/// 本版本支持的 ALPN，优先级从高到低。
const SUPPORTED_ALPN: &[&[u8]] = &[
    ALPN_V13, ALPN_V12, ALPN_V11, ALPN_V10, ALPN_V9, ALPN_V8, ALPN_V7, ALPN_V6, ALPN_V5, ALPN_V4,
    ALPN_V3, ALPN_V2, ALPN_V1,
];
/// 监听端额外接受的 ALPN：v5 端点接受文件专用连接。
const SERVER_EXTRA_ALPN: &[&[u8]] = &[ALPN_FILES];
/// 文件连接的流发送窗口：限速时排队的数据不超过约 0.5 秒，避免缓冲掩盖限速。
const FILES_SEND_WINDOW: u64 = 4 * 1024 * 1024;
/// QUIC idle timeout（SPEC §2：8s）。
const IDLE_TIMEOUT: Duration = Duration::from_secs(8);
/// QUIC keep-alive（小于 idle 的一半，维持连接迁移）。
const KEEPALIVE: Duration = Duration::from_secs(3);

#[derive(Debug, thiserror::Error)]
pub enum NetError {
    #[error("TLS 配置错误: {0}")]
    Tls(String),
    #[error("连接错误: {0}")]
    Connect(String),
    #[error("流错误: {0}")]
    Stream(String),
    #[error("协议错误: {0}")]
    Proto(#[from] ms_proto::ProtoError),
    #[error("发现错误: {0}")]
    Discovery(String),
    #[error("IO 错误: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, NetError>;

fn crypto_provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn transport_config() -> Arc<TransportConfig> {
    let mut tc = TransportConfig::default();
    if let Ok(t) = IDLE_TIMEOUT.try_into() {
        tc.max_idle_timeout(Some(t));
    }
    tc.keep_alive_interval(Some(KEEPALIVE));
    // 移动数据报只关心最新位置：发送缓冲很小，拥塞时由 quinn 丢弃最旧的帧，
    // 避免过时轨迹排队（默认 1MiB 在 1kHz 鼠标下可积压数十秒）。
    tc.datagram_send_buffer_size(MOTION_DATAGRAM_SEND_BUFFER);
    Arc::new(tc)
}

fn server_config(identity: &Identity, alpn: &[&[u8]]) -> Result<ServerConfig> {
    let provider = crypto_provider();
    let verifier = Arc::new(AnyClientCert::new(Arc::clone(&provider)));
    let mut tls = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| NetError::Tls(e.to_string()))?
        .with_client_cert_verifier(verifier)
        .with_single_cert(identity.rustls_cert_chain(), identity.rustls_key())
        .map_err(|e| NetError::Tls(e.to_string()))?;
    tls.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
    let qsc = QuicServerConfig::try_from(tls).map_err(|e| NetError::Tls(e.to_string()))?;
    let mut sc = ServerConfig::with_crypto(Arc::new(qsc));
    sc.transport_config(transport_config());
    Ok(sc)
}

fn client_config(identity: &Identity, alpn: &[&[u8]]) -> Result<ClientConfig> {
    let provider = crypto_provider();
    let verifier = Arc::new(AnyServerCert::new(Arc::clone(&provider)));
    let tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| NetError::Tls(e.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_client_auth_cert(identity.rustls_cert_chain(), identity.rustls_key())
        .map_err(|e| NetError::Tls(e.to_string()))?;
    let mut tls = tls;
    tls.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
    let qcc = QuicClientConfig::try_from(tls).map_err(|e| NetError::Tls(e.to_string()))?;
    let mut cc = ClientConfig::new(Arc::new(qcc));
    cc.transport_config(transport_config());
    Ok(cc)
}

/// QUIC endpoint：同时充当服务端（监听被发现）与客户端（主动连接）。
///
/// `Clone` 廉价（共享同一 endpoint），供会话期间的后台任务接受文件专用连接。
#[derive(Clone)]
pub struct Endpoint {
    ep: QuinnEndpoint,
    /// 保留对底层 DSCP socket 的引用，供平台层（Windows qWAVE）取原始句柄。
    /// 仅 Windows 经 `raw_socket()` 读取；其它平台 DSCP 在建 socket 时已生效，故标记允许未用。
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    socket: Arc<DscpUdpSocket>,
}

impl Endpoint {
    /// 在 `bind` 上建立 endpoint（双向能力）。
    ///
    /// 使用带 DSCP 标记的自定义 UDP socket（NFR-08，见 [`crate::qos`]）：全部 QUIC
    /// 流量标记为 EF，便于路由器 QoS / Wi-Fi WMM 优先调度，缓解网络拥塞时的鼠标卡顿。
    /// macOS/Linux 上即时生效；Windows 的 DSCP 由 qWAVE 在连接后补（T-708）。
    pub fn new(bind: SocketAddr, identity: &Identity) -> Result<Self> {
        Self::with_alpn(bind, identity, SUPPORTED_ALPN)
    }

    /// 模拟只支持到 v4 的版本（无文件专用连接），仅供兼容性测试。
    #[doc(hidden)]
    pub fn new_legacy_v4(bind: SocketAddr, identity: &Identity) -> Result<Self> {
        Self::with_alpn(bind, identity, &[ALPN_V4, ALPN_V3, ALPN_V2, ALPN_V1])
    }

    /// 模拟只支持到 v12 的版本（不经连接同步电量），仅供兼容性测试。
    #[doc(hidden)]
    pub fn new_legacy_v12(bind: SocketAddr, identity: &Identity) -> Result<Self> {
        Self::with_alpn(bind, identity, &SUPPORTED_ALPN[1..])
    }

    /// 模拟只支持到 v11 的版本（不显示对齐参考线），仅供兼容性测试。
    #[doc(hidden)]
    pub fn new_legacy_v11(bind: SocketAddr, identity: &Identity) -> Result<Self> {
        Self::with_alpn(bind, identity, &SUPPORTED_ALPN[2..])
    }

    /// 模拟只支持到 v10 的版本（不交换显示器物理尺寸），仅供兼容性测试。
    #[doc(hidden)]
    pub fn new_legacy_v10(bind: SocketAddr, identity: &Identity) -> Result<Self> {
        Self::with_alpn(bind, identity, &SUPPORTED_ALPN[3..])
    }

    /// 模拟只支持到 v9 的版本（移动不带时间戳），仅供兼容性测试。
    #[doc(hidden)]
    pub fn new_legacy_v9(bind: SocketAddr, identity: &Identity) -> Result<Self> {
        Self::with_alpn(bind, identity, &SUPPORTED_ALPN[4..])
    }

    /// 模拟只支持 v1 的旧版本端点，仅供兼容性测试。
    #[doc(hidden)]
    pub fn new_legacy_v1(bind: SocketAddr, identity: &Identity) -> Result<Self> {
        Self::with_alpn(bind, identity, &[ALPN_V1])
    }

    /// 模拟只支持 v1/v2 的版本（无 DeviceInfo），仅供兼容性测试。
    #[doc(hidden)]
    pub fn new_legacy_v2(bind: SocketAddr, identity: &Identity) -> Result<Self> {
        Self::with_alpn(bind, identity, &[ALPN_V2, ALPN_V1])
    }

    /// 模拟只支持到 v3 的版本（无名称同步），仅供兼容性测试。
    #[doc(hidden)]
    pub fn new_legacy_v3(bind: SocketAddr, identity: &Identity) -> Result<Self> {
        Self::with_alpn(bind, identity, &[ALPN_V3, ALPN_V2, ALPN_V1])
    }

    fn with_alpn(bind: SocketAddr, identity: &Identity, alpn: &[&[u8]]) -> Result<Self> {
        let socket = DscpUdpSocket::bind(bind, DSCP_EF)?;
        // 只有支持 v5 的端点才接受文件专用连接，旧版模拟端点保持旧的 ALPN 集合。
        let mut server_alpn = alpn.to_vec();
        if alpn.iter().any(|p| {
            [
                ALPN_V5, ALPN_V6, ALPN_V7, ALPN_V8, ALPN_V9, ALPN_V10, ALPN_V11, ALPN_V12, ALPN_V13,
            ]
            .contains(p)
        }) {
            server_alpn.extend_from_slice(SERVER_EXTRA_ALPN);
        }
        let mut ep = QuinnEndpoint::new_with_abstract_socket(
            EndpointConfig::default(),
            Some(server_config(identity, &server_alpn)?),
            socket.clone(),
            Arc::new(TokioRuntime),
        )
        .map_err(|e| NetError::Connect(e.to_string()))?;
        ep.set_default_client_config(client_config(identity, alpn)?);
        Ok(Self { ep, socket })
    }

    /// 底层 UDP socket 的原始句柄（Windows：供 qWAVE 标记 DSCP，见 T-708）。
    #[cfg(windows)]
    pub fn raw_socket(&self) -> std::os::windows::io::RawSocket {
        self.socket.raw_socket()
    }

    pub fn local_addr(&self) -> Result<SocketAddr> {
        self.ep.local_addr().map_err(NetError::Io)
    }

    /// 主动连接对端。
    pub async fn connect(&self, addr: SocketAddr) -> Result<Conn> {
        let connecting = self
            .ep
            .connect(addr, "mouseshare")
            .map_err(|e| NetError::Connect(e.to_string()))?;
        let conn = connecting
            .await
            .map_err(|e| NetError::Connect(e.to_string()))?;
        Ok(Conn { conn })
    }

    /// 接受下一个入站连接（完成握手）。
    pub async fn accept(&self) -> Option<Result<Conn>> {
        let incoming = self.ep.accept().await?;
        Some(match incoming.await {
            Ok(conn) => Ok(Conn { conn }),
            Err(e) => Err(NetError::Connect(e.to_string())),
        })
    }

    pub async fn close(&self) {
        self.ep.close(0u32.into(), b"bye");
        self.ep.wait_idle().await;
    }
}

/// 文件专用连接的发起端：单独的低优先级 UDP socket（DSCP CS1），只作客户端。
///
/// 键鼠与文件若共用一条连接，大文件会占满同一拥塞窗口，并以同样的 EF 标记挤进
/// 路由器 / Wi-Fi 队列，鼠标包只能排在文件后面。文件改走这条连接后：拥塞窗口互不
/// 影响；网络设备按 DSCP 让键鼠先行（macOS/Linux 立即生效，Windows 经 qWAVE 背景类）。
pub struct FilesEndpoint {
    ep: QuinnEndpoint,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    socket: Arc<DscpUdpSocket>,
}

impl FilesEndpoint {
    pub fn new(bind: SocketAddr, identity: &Identity) -> Result<Self> {
        let socket = DscpUdpSocket::bind(bind, DSCP_CS1)?;
        let mut ep = QuinnEndpoint::new_with_abstract_socket(
            EndpointConfig::default(),
            None,
            socket.clone(),
            Arc::new(TokioRuntime),
        )
        .map_err(|e| NetError::Connect(e.to_string()))?;
        let mut cc = client_config(identity, &[ALPN_FILES])?;
        let mut tc = TransportConfig::default();
        if let Ok(t) = IDLE_TIMEOUT.try_into() {
            tc.max_idle_timeout(Some(t));
        }
        tc.keep_alive_interval(Some(KEEPALIVE));
        tc.send_window(FILES_SEND_WINDOW);
        tc.datagram_receive_buffer_size(None);
        cc.transport_config(Arc::new(tc));
        ep.set_default_client_config(cc);
        Ok(Self { ep, socket })
    }

    /// 底层 UDP socket 的原始句柄（Windows：供 qWAVE 以背景类标记）。
    #[cfg(windows)]
    pub fn raw_socket(&self) -> std::os::windows::io::RawSocket {
        self.socket.raw_socket()
    }

    /// 拨向对端主端点（`addr` 为主连接的对端地址）。
    pub async fn connect(&self, addr: SocketAddr) -> Result<Conn> {
        let connecting = self
            .ep
            .connect(addr, "mouseshare")
            .map_err(|e| NetError::Connect(e.to_string()))?;
        let conn = connecting
            .await
            .map_err(|e| NetError::Connect(e.to_string()))?;
        Ok(Conn { conn })
    }
}

/// 一条 QUIC 连接。
///
/// `quinn::Connection` 是 `Arc` 句柄，`Clone` 廉价（只增引用计数，共享同一连接）。
/// 派生 `Clone` 以便守护进程把同一连接交给后台流分发任务与剪贴板/文件发送任务共享。
#[derive(Clone)]
pub struct Conn {
    conn: quinn::Connection,
}

impl Conn {
    /// 握手对端证书的 SHA-256 指纹（pinning 用，T-203）。
    pub fn peer_fingerprint(&self) -> Option<[u8; 32]> {
        let identity = self.conn.peer_identity()?;
        let certs = identity.downcast::<Vec<CertificateDer<'static>>>().ok()?;
        certs.first().map(|c| fingerprint_of(c))
    }

    pub fn remote_addr(&self) -> SocketAddr {
        self.conn.remote_address()
    }

    /// 协商到的协议版本（1–13）；未协商 ALPN 视为 1。
    pub fn protocol_version(&self) -> u8 {
        let protocol = self
            .conn
            .handshake_data()
            .and_then(|data| data.downcast::<quinn::crypto::rustls::HandshakeData>().ok())
            .and_then(|data| data.protocol);
        match protocol.as_deref() {
            Some(p) if p == ALPN_V13 => 13,
            Some(p) if p == ALPN_V12 => 12,
            Some(p) if p == ALPN_V11 => 11,
            Some(p) if p == ALPN_V10 => 10,
            Some(p) if p == ALPN_V9 => 9,
            Some(p) if p == ALPN_V8 => 8,
            Some(p) if p == ALPN_V7 => 7,
            Some(p) if p == ALPN_V6 => 6,
            Some(p) if p == ALPN_V5 => 5,
            Some(p) if p == ALPN_V4 => 4,
            Some(p) if p == ALPN_V3 => 3,
            Some(p) if p == ALPN_V2 => 2,
            _ => 1,
        }
    }

    /// 两端是否协商了 v2+（鼠标移动可走数据报）且连接允许发送数据报。
    pub fn motion_datagrams(&self) -> bool {
        self.protocol_version() >= 2 && self.conn.max_datagram_size().is_some()
    }

    /// 对端是否理解 DeviceInfo（v3+）。
    pub fn device_info(&self) -> bool {
        self.protocol_version() >= 3
    }

    /// 对端是否支持设备名称同步（v4+）。
    pub fn name_sync(&self) -> bool {
        self.protocol_version() >= 4
    }

    /// 对端是否接受文件专用连接（v5+）。
    pub fn file_link(&self) -> bool {
        self.protocol_version() >= 5
    }

    /// 对端是否理解跨屏拖放落点（v6+）。
    pub fn drag_drop(&self) -> bool {
        self.protocol_version() >= 6
    }

    /// 对端是否支持「被控端拖起、控制端松手」（v7+）。
    pub fn drag_hold(&self) -> bool {
        self.protocol_version() >= 7
    }

    /// 对端是否会报告操作系统（v9+）。
    pub fn platform_info(&self) -> bool {
        self.protocol_version() >= 9
    }

    /// 对端是否理解带发送时刻的鼠标移动（v10+）。
    pub fn move_stamps(&self) -> bool {
        self.protocol_version() >= 10
    }

    /// 对端是否经连接同步本机与外设电量（v13+）。
    pub fn peripheral_battery(&self) -> bool {
        self.protocol_version() >= 13
    }

    /// 对端是否显示对齐参考线（v12+，F-1067 二期）。
    pub fn align_guide(&self) -> bool {
        self.protocol_version() >= 12
    }

    /// 对端是否交换显示器物理尺寸（v11+，F-1067）。
    pub fn display_physical(&self) -> bool {
        self.protocol_version() >= 11
    }

    /// 本连接路径的累计计数（发出包数、判定丢失包数），用于统计丢包率。
    pub fn path_counters(&self) -> (u64, u64) {
        let path = self.conn.stats().path;
        (path.sent_packets, path.lost_packets)
    }

    /// 当前平滑 RTT（未饱和截断的原值），用于统计分布。
    pub fn rtt(&self) -> Duration {
        self.conn.rtt()
    }

    /// 对端是否支持拖动中显示文件图标（v8+）。
    pub fn drag_feedback(&self) -> bool {
        self.protocol_version() >= 8
    }

    /// 本连接是否为文件专用连接（对端经 [`FilesEndpoint`] 拨入）。
    pub fn is_file_link(&self) -> bool {
        self.conn
            .handshake_data()
            .and_then(|data| data.downcast::<quinn::crypto::rustls::HandshakeData>().ok())
            .and_then(|data| data.protocol)
            .is_some_and(|p| p == ALPN_FILES)
    }

    /// 当前平滑 RTT 估计（毫秒，饱和到 u32），用于连接质量显示（FR-606）。
    pub fn rtt_ms(&self) -> u32 {
        self.conn.rtt().as_millis().min(u32::MAX as u128) as u32
    }

    /// 导出 TLS 会话密钥材料（RFC 5705），用于 SAS 计算（DEVELOPMENT §4.5）。
    /// 两端用相同 label 导出得到相同密钥。
    pub fn export_keying_material(&self, label: &[u8], len: usize) -> Option<Vec<u8>> {
        let mut out = vec![0u8; len];
        self.conn
            .export_keying_material(&mut out, label, b"")
            .ok()?;
        Some(out)
    }

    /// 计算与对端一致的 6 位配对码（SAS）。需已知本端指纹。
    pub fn compute_sas(&self, own_fp: &[u8; 32]) -> Option<String> {
        let peer_fp = self.peer_fingerprint()?;
        let secret = self.export_keying_material(
            crate::pairing::SAS_EXPORT_LABEL,
            crate::pairing::SAS_EXPORT_LEN,
        )?;
        Some(crate::pairing::compute_sas(&secret, own_fp, &peer_fp))
    }

    /// 经单向流发送一条消息（每消息一流，简单可靠；持久流复用见 T-204）。
    pub async fn send_uni(&self, msg: &Msg) -> Result<()> {
        let bytes = encode(msg)?;
        let mut s = self
            .conn
            .open_uni()
            .await
            .map_err(|e| NetError::Stream(e.to_string()))?;
        s.write_all(&bytes)
            .await
            .map_err(|e| NetError::Stream(e.to_string()))?;
        s.finish().map_err(|e| NetError::Stream(e.to_string()))?;
        s.stopped().await.ok();
        Ok(())
    }

    /// 接受下一条单向流并解出一条消息。
    pub async fn recv_uni(&self) -> Result<Msg> {
        let mut s = self
            .conn
            .accept_uni()
            .await
            .map_err(|e| NetError::Stream(e.to_string()))?;
        let buf = s
            .read_to_end(MAX_PAYLOAD + HEADER_LEN)
            .await
            .map_err(|e| NetError::Stream(e.to_string()))?;
        let (msg, _) = decode(&buf)?;
        Ok(msg)
    }

    /// 经 Datagram 发送（鼠标移动用，不可靠，SPEC §3）。
    pub fn send_datagram(&self, msg: &Msg) -> Result<()> {
        let bytes = encode(msg)?;
        self.conn
            .send_datagram(bytes::Bytes::from(bytes))
            .map_err(|e| NetError::Stream(e.to_string()))
    }

    /// 接收下一个 Datagram 并解码。
    pub async fn recv_datagram(&self) -> Result<Msg> {
        let b = self
            .conn
            .read_datagram()
            .await
            .map_err(|e| NetError::Stream(e.to_string()))?;
        let (msg, _) = decode(&b)?;
        Ok(msg)
    }

    /// 连接是否已终止（关闭/超时/错误）。
    pub fn is_closed(&self) -> bool {
        self.conn.close_reason().is_some()
    }

    /// 等待连接终止（对端关闭/超时/错误）。重连循环用它检测断连。
    pub async fn wait_closed(&self) {
        let _ = self.conn.closed().await;
    }

    /// 打开一条单向流用于多消息传输（文件传输：每文件一流，SPEC §3）。
    pub async fn open_msg_stream(&self) -> Result<MsgSendStream> {
        let s = self
            .conn
            .open_uni()
            .await
            .map_err(|e| NetError::Stream(e.to_string()))?;
        Ok(MsgSendStream { inner: s })
    }

    /// 接受下一条单向流，按帧读取多条消息。
    pub async fn accept_msg_stream(&self) -> Result<MsgRecvStream> {
        let s = self
            .conn
            .accept_uni()
            .await
            .map_err(|e| NetError::Stream(e.to_string()))?;
        Ok(MsgRecvStream {
            inner: s,
            frame: vec![0; HEADER_LEN],
            received: 0,
        })
    }

    pub fn close(&self) {
        self.conn.close(0u32.into(), b"bye");
    }
}

/// 发送侧持久流：在一条 QUIC 单向流上按帧写多条消息。
pub struct MsgSendStream {
    inner: quinn::SendStream,
}

impl MsgSendStream {
    pub async fn send(&mut self, msg: &Msg) -> Result<()> {
        let bytes = encode(msg)?;
        self.inner
            .write_all(&bytes)
            .await
            .map_err(|e| NetError::Stream(e.to_string()))
    }

    /// 设置本流在同一连接内的发送优先级（quinn：数值越大越先发，默认 0）。
    /// 只影响本端发送调度，不改变线路格式与协议。
    pub fn set_priority(&self, priority: i32) -> Result<()> {
        self.inner
            .set_priority(priority)
            .map_err(|e| NetError::Stream(e.to_string()))
    }

    /// 正常结束流。
    pub async fn finish(&mut self) -> Result<()> {
        self.inner
            .finish()
            .map_err(|e| NetError::Stream(e.to_string()))?;
        match self.inner.stopped().await {
            Ok(None) => Ok(()),
            Ok(Some(code)) => Err(NetError::Stream(format!("对端已停止接收：{code}"))),
            Err(error) => Err(NetError::Stream(error.to_string())),
        }
    }

    /// 取消：重置流，对端读取将报错（用于文件传输取消，FR-503）。
    pub fn reset(&mut self) {
        let _ = self.inner.reset(1u32.into());
    }
}

/// 接收侧持久流：从一条 QUIC 单向流按帧读消息。
pub struct MsgRecvStream {
    inner: quinn::RecvStream,
    frame: Vec<u8>,
    received: usize,
}

impl MsgRecvStream {
    /// 可取消地读一帧。半帧状态保存在流对象，select!定时器不会丢掉已消费字节。
    /// quinn::RecvStream::read本身cancel-safe；read_exact的局部缓冲不具备该保证。
    pub async fn recv(&mut self) -> Result<Option<Msg>> {
        while self.received < HEADER_LEN {
            match self
                .inner
                .read(&mut self.frame[self.received..HEADER_LEN])
                .await
            {
                Ok(Some(count)) => self.received += count,
                Ok(None) if self.received == 0 => return Ok(None),
                Ok(None) => return Err(NetError::Stream("帧头未完成即结束".into())),
                Err(error) => return Err(NetError::Stream(error.to_string())),
            }
        }
        let len = u32::from_le_bytes([self.frame[1], self.frame[2], self.frame[3], self.frame[4]])
            as usize;
        if len > MAX_PAYLOAD {
            return Err(NetError::Stream(format!("帧载荷超限: {len}")));
        }
        self.frame.resize(HEADER_LEN + len, 0);
        while self.received < self.frame.len() {
            match self.inner.read(&mut self.frame[self.received..]).await {
                Ok(Some(count)) => self.received += count,
                Ok(None) => return Err(NetError::Stream("帧载荷未完成即结束".into())),
                Err(error) => return Err(NetError::Stream(error.to_string())),
            }
        }
        let (message, _) = decode(&self.frame)?;
        self.received = 0;
        self.frame.resize(HEADER_LEN, 0);
        Ok(Some(message))
    }
}

#[cfg(test)]
mod cancellation_tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[tokio::test]
    async fn 接收半帧被定时器取消后仍能恢复完整消息() {
        for split in [2, HEADER_LEN + 1] {
            let a_id = Identity::generate().unwrap();
            let b_id = Identity::generate().unwrap();
            let a = Endpoint::new("127.0.0.1:0".parse().unwrap(), &a_id).unwrap();
            let b = Endpoint::new("127.0.0.1:0".parse().unwrap(), &b_id).unwrap();
            let (client, server) = tokio::join!(a.connect(b.local_addr().unwrap()), b.accept());
            let client = client.unwrap();
            let server = server.unwrap().unwrap();
            let message = Msg::from(ms_proto::Ping { seq: 7, t0: 123 });
            let encoded = encode(&message).unwrap();
            let mut send = client.open_msg_stream().await.unwrap();
            send.inner.write_all(&encoded[..split]).await.unwrap();
            let mut receive = server.accept_msg_stream().await.unwrap();
            assert!(
                tokio::time::timeout(Duration::from_millis(40), receive.recv())
                    .await
                    .is_err()
            );
            send.inner.write_all(&encoded[split..]).await.unwrap();
            let result = tokio::time::timeout(Duration::from_secs(1), receive.recv())
                .await
                .unwrap()
                .unwrap();
            assert!(matches!(
                result,
                Some(Msg::Ping(ms_proto::Ping { seq: 7, t0: 123 }))
            ));
            send.send(&Msg::from(ms_proto::Ping { seq: 8, t0: 456 }))
                .await
                .unwrap();
            assert!(matches!(
                receive.recv().await.unwrap(),
                Some(Msg::Ping(ms_proto::Ping { seq: 8, .. }))
            ));
            client.close();
            server.close();
        }
    }
}
