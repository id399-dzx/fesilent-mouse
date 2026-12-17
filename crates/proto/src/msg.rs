//! 消息载荷定义（DEVELOPMENT.md §4.2）。
//! 每条消息一个独立 struct，编号与通道见 SPEC.md §3（编号在 wire.rs 锁定）。

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 矩形（左上原点、物理像素；SPEC §8）。协议层独立定义，避免依赖平台层。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// 屏幕边缘。ratio 方向约定：沿该边从左→右 / 上→下（SPEC §8）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

/// 屏幕布局：对端相对本端的方位（v1.0 双机一维布局，FR-201）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    pub peer_position: Edge,
}

// ── Stream 0 控制消息 ──

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    pub proto_ver: u16,
    pub device_id: Uuid,
    pub name: String,
    pub app_ver: String,
    /// 键盘布局标识（macOS TISCopyCurrentKeyboardInputSource /
    /// Windows GetKeyboardLayout 串），用于布局一致性检测（TECH-REVIEW B-3）。
    pub kb_layout: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairRequest {
    pub cert_fingerprint: [u8; 32],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairConfirm {
    /// 配对码（SAS）人工确认结果
    pub sas_verified: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ScreenInfo {
    pub virtual_rect: Rect,
    pub scale: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayoutUpdate {
    pub layout: Layout,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EnterScreen {
    pub entry_edge: Edge,
    /// 进入点在该边上的归一化位置 0.0–1.0
    pub ratio: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeaveScreen {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ping {
    pub seq: u32,
    /// 发送端单调毫秒时间戳（不做跨机时钟假设，SPEC §8）
    pub t0: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pong {
    pub seq: u32,
    pub t0: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseAll {}

/// 睡眠预告（FR-604）：对端收到后进入等待态，跳过误判断连。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suspend {}

/// 本机机型（ALPN v3 起，握手交换 ScreenInfo 之后各发一次）：供对端界面按真实外观绘制。
/// `form` 用原始编号而非枚举，未来新增外观时旧版本按「未知」处理而不会解码失败：
/// 0 未知/仅显示器，1 笔记本，2 一体机，3 小主机，4 塔式主机。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub form: u8,
    /// 展示用型号名（如「MacBook Pro」），发送端截断到 64 字符。
    pub model: String,
}

/// 设备名称同步（ALPN v4 起）。`yours = false`：「我的名字是 name」，连接后及本机改名
/// 时发送；`yours = true`：「我把你改名为 name」，接收端采用为自己的名字后再以
/// `yours = false` 回报。name 由发送端截断到 40 字符。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceName {
    pub name: String,
    pub yours: bool,
}

/// 本机操作系统（ALPN v9 起，握手时紧随 DeviceInfo 发送）：两端据此判断同系统/跨系统，
/// 同系统时不交换 Ctrl/Command，两台 Mac 互连时都可主动发起控制。
/// `os` 用原始编号：0 未知，[`OS_WINDOWS`]，[`OS_MACOS`]，[`OS_LINUX`]；未知编号按 0 处理。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformInfo {
    pub os: u8,
}

/// 显示器物理尺寸（ALPN v11 起，握手交换 ScreenInfo / PlatformInfo 之后各发一次；F-1067）：
/// 发起穿屏的一端据此按毫米换算对端入口。`rect` 与 `ScreenInfo.virtual_rect` 同一坐标系
/// （Mac 为点、Windows 为物理像素）；`width_mm`/`height_mm` 为 0 表示未知。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisplayPhysical {
    pub monitors: Vec<MonitorPhysical>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MonitorPhysical {
    pub rect: Rect,
    pub width_mm: f32,
    pub height_mm: f32,
}

/// 对齐参考线（ALPN v12 起，F-1067 二期）：主控端在空间排列里拖动对端屏幕时发送，
/// 对端在入口边 `edge` 的 `ratio` 处显示一条参考线（语义同 EnterScreen）；`on=false` 收起。
/// 接收端 3 秒没收到更新自动收起。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AlignGuide {
    pub edge: Edge,
    pub ratio: f32,
    pub on: bool,
}

/// 本机与无线外设电量（ALPN v13 起，经键鼠可靠流）：握手后各发一次，之后读数变化时再发。
/// 局域网组播被防火墙或路由器拦住时 mDNS 广播的电量到不了对端，已连接时以此为准。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeripheralBattery {
    /// 本机电池（台式机等无电池为 None）。
    pub own: Option<BatteryLevel>,
    /// 无线外设，最多 [`MAX_PERIPHERALS`] 个，名字由发送端截断到 40 字符。
    pub items: Vec<PeripheralLevel>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatteryLevel {
    pub percent: u8,
    pub charging: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeripheralLevel {
    pub name: String,
    /// 0–100；有线或读不到为 None。
    pub percent: Option<u8>,
    /// 读数是估算值（如只报告档位的设备）。
    pub estimated: bool,
    pub wired: bool,
}

/// `PeripheralBattery` 最多携带的外设数，多余由发送端截断。
pub const MAX_PERIPHERALS: usize = 12;

/// `DisplayPhysical` 最多携带的显示器数，多余由发送端截断。
pub const MAX_PHYSICAL_MONITORS: usize = 16;

pub const OS_WINDOWS: u8 = 1;
pub const OS_MACOS: u8 = 2;
pub const OS_LINUX: u8 = 3;

/// 跨屏拖放落下（ALPN v6 起，经键鼠可靠流、紧跟左键抬起发送）：源端把拖着的文件
/// 带过屏幕边缘后在对端松手。`files` 为随后各文件流 FileOffer 的 id；接收端按松手时
/// 光标下的文件夹（资源管理器/Finder 窗口或桌面）落地，不写回剪贴板。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DragDrop {
    pub files: Vec<Uuid>,
}

/// 被控端在拖着文件时被交还控制（ALPN v7 起）：用户在被控端拖起文件、拖回控制端屏幕。
/// 被控端已取消本机拖放并暂存这批文件，`files` 为预分配的文件 id；控制端在本机松开
/// 左键时求落点并回 [`DragPull`]，被控端才发送文件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DragHold {
    pub files: Vec<Uuid>,
}

/// 控制端拖着文件进入被控端屏幕（ALPN v8 起）：被控端在光标旁显示文件图标，
/// 收到 DragDrop 或控制权离开时收起。`files` 为文件数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DragCarry {
    pub files: u32,
}

/// 控制端已在本机松手（ALPN v7 起）：请被控端按 `files` 发送暂存的文件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DragPull {
    pub files: Vec<Uuid>,
}

// ── Stream 1 键鼠（可靠有序）──

/// 键盘事件；冗余携带影子坐标，注入端先校正位置（TECH-REVIEW A-4）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct KeyEvent {
    pub hid: u16,
    pub down: bool,
    pub shadow: (f32, f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MouseButton {
    pub btn: u8,
    pub down: bool,
    pub shadow: (f32, f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Scroll {
    pub dx: f32,
    pub dy: f32,
    pub precise: bool,
}

// ── Datagram 鼠标移动（不可靠，绝对影子坐标 + 序号）──

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MouseMove {
    pub seq: u32,
    pub x: f32,
    pub y: f32,
}

/// v10：带发送时刻的鼠标移动，语义与 [`MouseMove`] 完全相同，只多一个时间戳。
/// `sent_us` 是发送端本会话单调时钟的微秒数（u32 回绕）。两端时钟不同步，
/// 接收端只能用它估计「相对最小值多出的单程延迟」（排队与抖动），不能直接相减当绝对延迟。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MouseMoveStamped {
    pub seq: u32,
    pub x: f32,
    pub y: f32,
    pub sent_us: u32,
}

impl MouseMoveStamped {
    /// 去掉时间戳，交给既有的移动处理逻辑。
    pub fn plain(self) -> MouseMove {
        MouseMove {
            seq: self.seq,
            x: self.x,
            y: self.y,
        }
    }
}

// ── Stream 2 剪贴板 ──

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardData {
    /// 中立 MIME：text/plain; utf-8 | text/html | image/png（DEVELOPMENT §5.2）
    pub mime: String,
    /// 压缩后总字节数（zstd）
    pub total: u32,
    pub chunk: Vec<u8>,
}

// ── Stream 3+ 文件传输 ──

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileOffer {
    pub id: Uuid,
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileAccept {
    pub id: Uuid,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChunk {
    pub id: Uuid,
    pub offset: u64,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDone {
    pub id: Uuid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileCancel {
    pub id: Uuid,
}
