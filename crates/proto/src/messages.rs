use bincode::{Decode, Encode};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 矩形，左上角为原点。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Encode, Decode)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// 屏幕的四条边。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

/// 一块显示器的位置和毫米尺寸，尺寸为 0 表示不知道。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Encode, Decode)]
pub struct MonitorPhysical {
    pub rect: Rect,
    pub width_mm: f32,
    pub height_mm: f32,
}

/// 本机电池。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct BatteryLevel {
    pub percent: u8,
    pub charging: bool,
}

/// 一个外设的电量；有线或读不到时 `percent` 为空，`estimated` 表示估算值。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct PeripheralLevel {
    pub name: String,
    pub percent: Option<u8>,
    pub estimated: bool,
    pub wired: bool,
}

/// 两台电脑之间的一条消息。分支顺序就是线上编号，只能往后加。
#[derive(Debug, Clone, PartialEq, Encode, Decode)]
pub enum Msg {
    ScreenInfo(ScreenInfo),
    DeviceInfo(DeviceInfo),
    DeviceName(DeviceName),
    PlatformInfo(PlatformInfo),
    DisplayPhysical(DisplayPhysical),
    PeripheralBattery(PeripheralBattery),
    Ping(Ping),
    Pong(Pong),
    EnterScreen(EnterScreen),
    LeaveScreen(LeaveScreen),
    ReleaseAll(ReleaseAll),
    Suspend(Suspend),
    AlignGuide(AlignGuide),
    KeyEvent(KeyEvent),
    MouseButton(MouseButton),
    Scroll(Scroll),
    MouseMove(MouseMove),
    ClipboardOffer(ClipboardOffer),
    FileOffer(FileOffer),
    Chunk(Chunk),
    DragDrop(DragDrop),
    DragHold(DragHold),
    DragPull(DragPull),
    DragCarry(DragCarry),
    PairCommit(PairCommit),
    PairReveal(PairReveal),
}

macro_rules! into_msg {
    ($($name:ident),+ $(,)?) => {
        $(impl From<$name> for Msg {
            fn from(payload: $name) -> Self {
                Msg::$name(payload)
            }
        })+
    };
}

#[rustfmt::skip]
into_msg! {
    ScreenInfo, DeviceInfo, DeviceName, PlatformInfo, DisplayPhysical, PeripheralBattery,
    Ping, Pong, EnterScreen, LeaveScreen, ReleaseAll, Suspend, AlignGuide,
    KeyEvent, MouseButton, Scroll, MouseMove,
    ClipboardOffer, FileOffer, Chunk, DragDrop, DragHold, DragPull, DragCarry, PairCommit, PairReveal,
}

/// 本机全部屏幕合起来的矩形和缩放；连接后的第一条消息。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Encode, Decode)]
pub struct ScreenInfo {
    pub virtual_rect: Rect,
    pub scale: f32,
}

/// 机型。`form`：0 未知，1 笔记本，2 一体机，3 小主机，4 塔式；用数字是为了让旧端把新外观当未知。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct DeviceInfo {
    pub form: u8,
    pub model: String,
}

/// 电脑的名字：`yours` 为假是报自己的，为真是把对方改名。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct DeviceName {
    pub name: String,
    pub yours: bool,
}

/// 本机系统，取 `OS_*`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct PlatformInfo {
    pub os: u8,
}

/// 每块显示器的位置和毫米尺寸。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Encode, Decode)]
pub struct DisplayPhysical {
    pub monitors: Vec<MonitorPhysical>,
}

/// 本机电池与无线外设电量。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct PeripheralBattery {
    pub own: Option<BatteryLevel>,
    pub items: Vec<PeripheralLevel>,
}

/// 心跳；`t0` 是发送方自己的毫秒计时。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct Ping {
    pub seq: u32,
    pub t0: u64,
}

/// 心跳的回音，内容原样带回。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct Pong {
    pub seq: u32,
    pub t0: u64,
}

/// 光标从这条边进入对端；`ratio` 0–1，从左到右或从上到下。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Encode, Decode)]
pub struct EnterScreen {
    pub entry_edge: Edge,
    pub ratio: f32,
}

/// 控制权离开对端。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct LeaveScreen;

/// 松开对端所有按住的键。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct ReleaseAll;

/// 本机要睡眠了。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct Suspend;

/// 在对端边缘显示或收起对齐参考线。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Encode, Decode)]
pub struct AlignGuide {
    pub edge: Edge,
    pub ratio: f32,
    pub on: bool,
}

/// 按键；`shadow` 是此刻光标应在的位置。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Encode, Decode)]
pub struct KeyEvent {
    pub hid: u16,
    pub down: bool,
    pub shadow: (f32, f32),
}

/// 鼠标按键；`shadow` 是此刻光标应在的位置。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Encode, Decode)]
pub struct MouseButton {
    pub btn: u8,
    pub down: bool,
    pub shadow: (f32, f32),
}

/// 滚动；`precise` 为触控板式的连续滚动。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Encode, Decode)]
pub struct Scroll {
    pub dx: f32,
    pub dy: f32,
    pub precise: bool,
}

/// 光标的绝对位置；`sent_us` 是发送方计时的微秒数，会回绕。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Encode, Decode)]
pub struct MouseMove {
    pub seq: u32,
    pub x: f32,
    pub y: f32,
    pub sent_us: u32,
}

/// 剪贴板内容的种类；`Html` 是一段 HTML 片段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub enum ClipboardFormat {
    Text,
    Html,
    Png,
}

/// 一份剪贴板内容的开头，后面跟着总共 `size` 字节的 [`Chunk`]。
///
/// `copy` 是发送方这次连接里的第几次复制，从 1 开始。几条流谁先到说不准，要靠它分新旧。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct ClipboardOffer {
    pub copy: u64,
    pub format: ClipboardFormat,
    pub size: u32,
}

/// 一个文件的开头，后面跟着总共 `size` 字节的 [`Chunk`]。同一次复制的文件 `copy` 相同，
/// 和剪贴板内容一起编号；`dropped` 表示是拖放来的。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct FileOffer {
    #[bincode(with_serde)]
    pub id: Uuid,
    pub name: String,
    pub size: u64,
    pub copy: u64,
    pub dropped: bool,
}

/// 接着开头的一段数据；全部发完就正常结束这条流。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct Chunk {
    pub data: Vec<u8>,
}

/// 带过来的文件在对端松手。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct DragDrop {
    #[bincode(with_serde)]
    pub files: Vec<Uuid>,
}

/// 这批文件先放在原处，等对方松手。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct DragHold {
    #[bincode(with_serde)]
    pub files: Vec<Uuid>,
}

/// 对方已松手，请发这批文件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct DragPull {
    #[bincode(with_serde)]
    pub files: Vec<Uuid>,
}

/// 正带着几个文件进入对端。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct DragCarry {
    pub files: u32,
}

/// 核对配对码的第一步：先交出随机数的摘要，表示已经选定、不能再改。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct PairCommit {
    pub hash: [u8; 32],
}

/// 第二步：双方的摘要都到了，才公开随机数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct PairReveal {
    pub nonce: [u8; 32],
}
