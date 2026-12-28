# 第 2 批功能说明：连接、配对、发现与协议

两台电脑在同一局域网内共用一套键鼠，还能互传剪贴板和文件。这一批是两台电脑之间的通信层，拆成两个 Rust 库：

- `ms-proto`：消息有哪些，怎么变成字节、怎么变回来。
- `ms-net`：身份、加密连接、配对码、局域网发现、断线重试的计时规则。

不包括：什么时候发什么消息、文件怎么落盘、键鼠怎么注入，那些由上层负责。

## 总要求

- Rust 2024 版，工具链 1.101.0；库代码里不许出现 `unsafe`、`unwrap`、`expect`、会越界的下标和有损的 `as` 转换，也不许 panic。对端发来任何字节都不能让程序崩溃或占用超出上限的内存。
- 只用给定的依赖，不加新的。
- 代码越少越好：能用一个类型表达的不写两个；没有调用方的功能不写。注释用简体中文，只写「为什么」。
- 只有一个协议版本，不做任何旧版兼容。
- 每个错误的文字用简体中文，能让人看懂哪一步出了问题。

## 一、消息（`ms-proto`）

### 接口

```rust
pub const PROTO_VER: u16 = 3;              // 协议有不兼容变化时加一；会随局域网广播发出去
pub const MAX_MESSAGE: usize = 2 * 1024 * 1024;   // 一条消息编码后的上限
pub const MAX_PERIPHERALS: usize = 12;
pub const MAX_PHYSICAL_MONITORS: usize = 16;
pub const OS_WINDOWS: u8 = 1;  pub const OS_MACOS: u8 = 2;  pub const OS_LINUX: u8 = 3;

pub enum Msg { /* 下表每种消息一个分支，分支名与载荷结构体同名：Ping(Ping)、ReleaseAll(ReleaseAll)… */ }
impl Msg {
    pub fn encode_into(&self, out: &mut Vec<u8>) -> Result<(), ProtoError>; // 追加到 out 末尾；失败时 out 恢复原样
    pub fn decode(bytes: &[u8]) -> Result<Msg, ProtoError>;                 // bytes 恰好是一条消息
}
// 每种载荷都有 impl From<载荷> for Msg
```

- 编码用 bincode 2 的标准配置，直接编码整个 `Msg` 枚举，不另加类型字节。
- 超过上限、多出尾巴、缺字节、未知分支都返回错误。解码时按上限限制分配，不能因为一个伪造的长度就申请大块内存。
- 分支顺序就是线上编号：按下表顺序排，以后只能往后加。用测试锁定每个分支的编号。
- 剪贴板和文件的数据块（`Vec<u8>`）必须整段复制，不能逐字节走 serde；1 MiB 的块编码、解码都应在 0.1 毫秒左右。
- 所有类型派生 `Debug, Clone, PartialEq` 和 serde；能 `Copy`、`Eq` 的也派生。`Msg` 派生 `Debug, Clone, PartialEq`。

### 公共类型

| 类型 | 字段 |
|---|---|
| `Rect` | `x, y, w, h: f64`，左上角为原点 |
| `Edge` | `Left, Right, Top, Bottom`，屏幕的四条边 |
| `MonitorPhysical` | `rect: Rect`，`width_mm, height_mm: f32`，0 表示不知道 |
| `BatteryLevel` | `percent: u8`，`charging: bool` |
| `PeripheralLevel` | `name: String`，`percent: Option<u8>`（有线或读不到为空），`estimated: bool`（估算值），`wired: bool` |

### 消息表（按编号顺序）

| 消息 | 字段 | 含义 |
|---|---|---|
| `ScreenInfo` | `virtual_rect: Rect, scale: f32` | 本机全部屏幕合起来的矩形和缩放；连接后的第一条消息 |
| `DeviceInfo` | `form: u8, model: String` | 机型。`form`：0 未知，1 笔记本，2 一体机，3 小主机，4 塔式；用数字是为了以后加新外观时旧端当未知处理 |
| `DeviceName` | `name: String, yours: bool` | `yours=false` 报自己的名字；`true` 把对方改名为 `name` |
| `PlatformInfo` | `os: u8` | 本机系统，取上面的 `OS_*` |
| `DisplayPhysical` | `monitors: Vec<MonitorPhysical>` | 每块显示器的位置和毫米尺寸 |
| `PeripheralBattery` | `own: Option<BatteryLevel>, items: Vec<PeripheralLevel>` | 本机电池与无线外设电量 |
| `Ping` | `seq: u32, t0: u64` | 心跳；`t0` 是发送方自己的毫秒计时 |
| `Pong` | `seq: u32, t0: u64` | 原样带回 |
| `EnterScreen` | `entry_edge: Edge, ratio: f32` | 光标从这条边进入对端；`ratio` 0–1，从左到右或从上到下 |
| `LeaveScreen` | 无 | 控制权离开对端 |
| `ReleaseAll` | 无 | 松开对端所有按住的键 |
| `Suspend` | 无 | 本机要睡眠了 |
| `AlignGuide` | `edge: Edge, ratio: f32, on: bool` | 在对端边缘显示或收起对齐参考线 |
| `KeyEvent` | `hid: u16, down: bool, shadow: (f32, f32)` | 按键；`shadow` 是此刻光标应在的位置 |
| `MouseButton` | `btn: u8, down: bool, shadow: (f32, f32)` | 鼠标按键 |
| `Scroll` | `dx: f32, dy: f32, precise: bool` | 滚动；`precise` 为触控板式的连续滚动 |
| `MouseMove` | `seq: u32, x: f32, y: f32, sent_us: u32` | 光标的绝对位置；`sent_us` 是发送方计时的微秒数，会回绕 |
| `ClipboardOffer` | `copy: u64, format: ClipboardFormat`（`Text`、`Html`、`Png`）, `size: u32` | 一份剪贴板内容的开头 |
| `FileOffer` | `id: Uuid, name: String, size: u64, copy: u64, dropped: bool` | 一个文件的开头 |
| `Chunk` | `data: Vec<u8>` | 接着上面两种开头的一段数据（F-1115 改成这样，细节见 `3-sharing.md`） |
| `DragDrop` | `files: Vec<Uuid>` | 带过来的文件在对端松手 |
| `DragHold` | `files: Vec<Uuid>` | 这批文件先放在原处，等对方松手 |
| `DragPull` | `files: Vec<Uuid>` | 对方已松手，请发这批文件 |
| `DragCarry` | `files: u32` | 正带着几个文件进入对端 |
| `PairCommit` | `hash: [u8; 32]` | 核对配对码第一步：随机数的摘要 |
| `PairReveal` | `nonce: [u8; 32]` | 第二步：公开随机数 |

## 二、身份（`ms-net`）

```rust
pub struct Identity { … }   // Clone
impl Identity {
    pub fn generate() -> Result<Self, NetError>;                 // 新的 Ed25519 自签证书
    pub fn from_der(cert: Vec<u8>, key: Vec<u8>) -> Self;        // 从磁盘读回来的两段 DER（证书；PKCS#8 私钥）
    pub fn cert_der(&self) -> &[u8];
    pub fn key_der(&self) -> &[u8];
    pub fn fingerprint(&self) -> [u8; 32];                       // 证书 DER 的 SHA-256
}
pub fn discovery_id(fingerprint: &[u8; 32]) -> String;           // 指纹前 16 字节的小写十六进制，32 个字符
```

证书里的名字写什么都行，身份只看指纹。坏的 DER 在 `from_der` 时不报错，到建立端点时返回错误。

## 三、连接（`ms-net`）

### 接口

```rust
#[derive(Clone)] pub struct Endpoint { … }     // 监听，也能主动连别人
impl Endpoint {
    pub fn new(bind: SocketAddr, identity: &Identity) -> Result<Self>;
    pub fn local_addr(&self) -> Result<SocketAddr>;
    pub async fn connect(&self, addr: SocketAddr) -> Result<Conn>;
    pub async fn accept(&self) -> Option<Result<Conn>>;          // 等到握手完成；端点关闭后返回 None
    pub async fn close(&self);                                    // 关掉所有连接并等它们收尾
    #[cfg(windows)] pub fn raw_socket(&self) -> std::os::windows::io::RawSocket;
}
pub struct FilesEndpoint { … }                  // 只用来拨出文件专用连接
// new、connect、raw_socket 与上面相同

#[derive(Clone)] pub struct Conn { … }          // 克隆只是多一个句柄
impl Conn {
    pub fn peer_fingerprint(&self) -> [u8; 32];
    pub fn remote_addr(&self) -> SocketAddr;
    pub fn is_file_link(&self) -> bool;                           // 对方是用 FilesEndpoint 拨进来的（两端都能判断）
    pub fn pairing_code(&self, own_fingerprint: &[u8; 32]) -> Option<String>;
    pub fn rtt(&self) -> Duration;
    pub fn rtt_ms(&self) -> u32;
    pub fn path_counters(&self) -> (u64, u64);                    // 累计发出的包数、判定丢失的包数
    pub fn send_datagram(&self, msg: &Msg) -> Result<()>;
    pub async fn recv_datagram(&self) -> Result<Msg>;
    pub async fn open_msg_stream(&self) -> Result<MsgSendStream>;
    pub async fn accept_msg_stream(&self) -> Result<MsgRecvStream>;
    pub fn is_closed(&self) -> bool;
    pub async fn wait_closed(&self);
    pub fn close(&self);
}
impl MsgSendStream {
    pub async fn send(&mut self, msg: &Msg) -> Result<()>;
    pub fn set_priority(&self, priority: i32) -> Result<()>;      // 数值大的流先发，默认 0
    pub async fn finish(&mut self) -> Result<()>;                 // 对端全部收到才算成功；对端中途不收了要报错
    pub fn reset(&mut self);                                      // 放弃这条流，对端的读取立刻报错
}
impl MsgRecvStream { pub async fn recv(&mut self) -> Result<Option<Msg>>; }  // 对端正常结束时返回 None

pub type Result<T> = std::result::Result<T, NetError>;
pub enum NetError { … VersionMismatch … Io(std::io::Error) … }   // thiserror；需 Send + Sync
```

### 要求

- QUIC（quinn），只用 TLS 1.3，加密库 ring。双方都必须出示证书；接受任意自签证书，但必须验证对方真的持有对应私钥。信不信任这个指纹由上层决定。拿不到对方证书就不算连上。
- 协议标识（ALPN）：键鼠连接 `fesilent-mouse/3`，文件连接 `fesilent-mouse-files/3`；末尾数字就是 `PROTO_VER`。`Endpoint` 两种都接受，拨出时只用第一种；`FilesEndpoint` 只拨第二种，不监听。
- 对方不支持我们的协议标识时，拨出方和接受方都返回 `NetError::VersionMismatch`，文字是「两台电脑上的软件版本不同，请都更新到最新版」。
- 8 秒没有任何往来就断开；每 3 秒保活一次。
- 键鼠连接的数据报发送缓冲 4 KiB：网络堵住时丢掉最旧的光标位置，不排队。
- 文件连接：流发送窗口 4 MiB（上层限速才有效），不收数据报。
- 流里的一条消息 = 4 字节小端长度 + 内容。长度超过 `MAX_MESSAGE` 直接报错，不分配内存。流在一条消息中间断掉要报错。数据报里直接放一条消息，不带长度。
- `recv` 可以随时取消：放进 `select!` 被别的分支打断后，已经读到的半条消息不能丢，下次接着读。
- 每条流反复用同一块发送缓冲，不为每条消息分配两次。一次 1 MiB 的消息之后不要一直占着大缓冲。
- 一条单向流要等发送方写了数据，对端的 `accept_msg_stream` 才会返回，这是 QUIC 的规则，写进接口注释。

### 自己的 UDP 套接字

键鼠包要让路由器和 Wi-Fi 优先送，文件包要让路，所以两种端点的包带不同的 DSCP：键鼠 46（EF），文件 8（CS1）。DSCP 占 IP 头 TOS 字节的高 6 位。

quinn 自带的套接字每次发包都会重写 TOS 字节，会冲掉我们的标记，所以要自己实现 `quinn::AsyncUdpSocket`：建套接字时用 `socket2` 设一次 TOS，之后每次只收发一个包，不设 ECN，不做合并发送。

- IPv4 才设 TOS。设置失败只记一条警告（`tracing`），连接照常。
- Windows 会忽略这样设的 TOS，要由上层拿原始句柄另外处理，所以 Windows 上提供 `raw_socket()`；其他系统不提供，也不能有「没用到的字段」警告。
- 提醒：别的包到了但 quinn 还没来读时，不能丢掉唤醒，也不能空转。

## 四、配对（`ms-net`）

配对码：两台电脑第一次连接时各自显示 6 位数字，人眼核对一致才信任对方，这样中间有人冒充时两边数字会不同。

- 每条键鼠连接握手完就做一遍，做完才算连接成功；已经互相信任的也做，因为这一端不知道对方要不要显示数字。文件连接不做。
- 两端各开一条流。先发 `PairCommit`：自己选的 32 字节随机数接上自己的证书指纹，取 SHA-256；**收到对方的 `PairCommit` 之后**才发 `PairReveal` 公开随机数。对方公开的和摘要对不上、不按顺序来、5 秒没做完，都断开。
- 数字：把「指纹 + 随机数」两端的按大小排序后一起做 SHA-256，取成 0–999999 的数，左边补零到 6 位。
- 为什么要先交摘要：中间人两边各有一条连接，如果能在看到数字后再换自己的随机数或证书，试一百万次就能让两边显示同一个数。先锁定后，它只有百万分之一的机会碰对（F-1119；第一版只用 TLS 会话密钥，就有这个弱点）。

```rust
#[derive(Default, Debug, Clone, Serialize, Deserialize)] pub struct TrustStore { … }  // 信任的指纹
impl TrustStore {
    pub fn trust(&mut self, fingerprint: &[u8; 32]);
    pub fn revoke(&mut self, fingerprint: &[u8; 32]) -> bool;    // 原来有才返回 true
    pub fn is_trusted(&self, fingerprint: &[u8; 32]) -> bool;
    pub fn is_empty(&self) -> bool;
    pub fn contains_discovery_id(&self, id: &str) -> bool;       // 有没有信任的指纹对应这个广播编号；编号必须是完整的 32 个字符
}
```

用户磁盘上已有的信任文件必须能读，写出来的格式也不变：JSON 对象，只有一个键 `fingerprints`，值是 64 位小写十六进制字符串组成的数组，按字母顺序，不重复。例：`{"fingerprints":["0101…01","0202…02"]}`。内容损坏时由 serde 报错，上层自己处理。

## 五、局域网发现（`ms-net`）

用 mDNS（`mdns-sd`）广播自己、寻找别人。广播内容只用来展示和选地址，不能当作信任依据。

```rust
#[derive(Debug, Clone, PartialEq, Eq)] pub struct Advertisement {
    pub device_id: String, pub name: String, pub model: String, pub form: u8, pub os: String,
    pub port: u16, pub busy: bool, pub battery: Option<(u8, bool)>, pub peripherals: Vec<PeripheralLevel>,
}
#[derive(Debug, Clone, PartialEq, Eq)] pub struct PeerInfo {
    pub device_id: String, pub name: String, pub proto_ver: u16, pub addrs: Vec<IpAddr>, pub port: u16,
    pub model: Option<String>, pub form: Option<u8>, pub os: Option<String>, pub busy: bool,
    pub battery: Option<(u8, bool)>, pub peripherals: Vec<PeripheralLevel>,
}
pub enum DiscoveryEvent { Found(PeerInfo), Lost { device_id: String } }   // Debug, Clone, PartialEq, Eq

pub struct Discovery { … }
impl Discovery {
    pub fn new() -> Result<Self>;
    pub fn advertise(&mut self, ad: &Advertisement) -> Result<()>;        // 再次调用即更新内容
    pub fn browse(&self, own_device_id: String) -> Result<Browser>;       // 不会看到自己
}   // 丢弃时停止广播并告诉局域网自己走了
impl Browser { pub async fn next(&mut self) -> Option<DiscoveryEvent>; }  // Send；不另开线程
```

- 服务类型 `_mouseshare._udp.local.`（旧版软件用的就是它，保留才能认出局域网里还没更新的电脑）。实例名和主机名用 `device_id`；地址自动取本机所有网卡。
- 广播字段（TXT，每个值不超过 255 字节）：

| 键 | 内容 |
|---|---|
| `ver` | `PROTO_VER`，十进制 |
| `id` | `device_id` |
| `name`、`model`、`os` | 文字；去掉控制字符和首尾空白，最多 63 个字符 |
| `form` | 数字，同 `DeviceInfo.form` |
| `busy` | `1` 正在和别的电脑连着，`0` 空闲 |
| `bat` | 有电池才有：`85` 或 `85c`（`c` 表示在充电或接着电源） |
| `pbat` | 有外设才有：`名字=值` 用 `;` 连接，最多 5 个，总长不超过 220 字节，放不下的整个略去。值：`82` 准确，`82~` 估算，`w` 有线。名字去掉控制字符、`;`、`=`，最多 22 个字符；没有名字，或既不是有线也没有读数的不广播 |

- 解析：缺 `id` 或 `ver` 不是数字的忽略；其他字段缺失或写坏了就当没有，不影响这台设备被发现。电量超过 100 的当没有。
- 只报 IPv4 地址（端点只绑 IPv4，别的拨不通），顺序固定；一个都没有的先不报。
- 名字里的中文按字符截断后，字节数也不能超出 TXT 的限制（63 个汉字是 189 字节，没问题；表情符号每个 4 字节，要考虑）。
- 对端下线或过期时发 `Lost`。

## 六、断线重试的计时规则（`ms-net`）

```rust
pub struct Backoff { … }     // Default
// next_delay()：0.5、1、2、4、8 秒，之后一直 10 秒；reset()：从头开始
pub struct Heartbeat { … }   // Default
// tick() -> bool：每秒发一次心跳前调用；已经连续 3 个心跳没有任何回音时返回 true（判定断线）
// alive()：收到对端任何消息都调用，重新计数；outstanding() -> u32：还没有回音的个数
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum DisconnectReason {   // 只用于日志
    HeartbeatTimeout, ConnectionLost, PeerSuspend, PeerShutdown, AuthRejected, PermissionRevoked, VersionMismatch,
}
```

3 个心跳的意思是：第 1、2、3 次 `tick` 都返回 `false`，中间没有任何回音，第 4 次才返回 `true`。Wi-Fi 上停两秒很常见，不能因此断线。

## 七、要有的测试

- 每种消息编码再解码不变（用 proptest 随机取值）；锁定每个分支的编号；随机字节、截断、多余尾巴、伪造长度都只返回错误；1 MiB 数据块整段复制（可以用「编码后的字节里原样包含整段数据」来验证，另加一个默认忽略的计时测试）。
- 两个端点在回环地址互连：双方看到的对方指纹正确；两端配对码相同，换一次连接会变；流的双向收发、优先级、数据报；`recv` 在长度中间和内容中间被取消后仍能收全；`finish` 在对端不收时报错；`reset` 后对端读取报错；超长长度报错；关闭后 `wait_closed` 返回。
- 文件连接两端 `is_file_link` 都为真，键鼠连接都为假。
- 协议标识不同时两端都得到 `VersionMismatch`。
- 用转发抓包验证：发送一段特征文字，网络上的字节里找不到它。
- 拿别人的证书配自己的私钥，连不上；不带证书的客户端，连不上。
- 信任文件的读写格式、撤销、按广播编号查找（31、32、33 个字符）。
- 广播字段的生成与解析、各种坏值、长名字、表情符号；真实组播的互相发现测试标 `#[ignore]`，本机手动跑。
- 退避序列与心跳规则。

测试里可以用 `unwrap`（文件顶部写 `#![allow(clippy::unwrap_used, clippy::expect_used)]`）。全部测试加起来不超过 20 秒，不依赖机器快慢。
