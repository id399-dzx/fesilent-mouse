//! ms-platform —— 平台抽象层（DEVELOPMENT.md §2.2）。
//!
//! 只含 trait 与中立类型，不依赖任何系统 API；具体实现位于
//! ms-platform-windows / ms-platform-macos。坐标与键码约定见 SPEC.md §8：
//! 左上原点、y 向下、f64 物理像素；键码统一 USB HID Usage ID（page 0x07）。

pub mod battery;
pub mod brightness;
pub mod display_modes;
pub mod scroll;
pub mod smooth_scroll;
pub mod stub;
pub mod synthetic;

use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

// ─────────────────────────── 基础类型 ───────────────────────────

/// USB HID Usage ID（Keyboard/Keypad page 0x07）的中立键码。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct HidKey(pub u16);

impl fmt::Display for HidKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "HID(0x{:02X})", self.0)
    }
}

/// 鼠标按键。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Button {
    Left,
    Right,
    Middle,
    /// 侧键（后退）
    X1,
    /// 侧键（前进）
    X2,
}

/// 矩形（左上原点，物理像素）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// 本机多显示器并集抽象的虚拟屏幕（DEVELOPMENT.md §4.3）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VirtualScreen {
    pub rect: Rect,
    /// 主屏缩放比（UI 提示用；坐标本身已是物理像素）
    pub scale: f32,
}

/// 一块显示器的像素矩形（与 [`VirtualScreen::rect`] 同一坐标系）与物理尺寸（F-1067）。
/// 毫米为 0 表示读不到，`source` 写来源或读不到的原因（日志用）。
#[derive(Debug, Clone, PartialEq)]
pub struct PhysicalMonitor {
    pub rect: Rect,
    pub width_mm: f64,
    pub height_mm: f64,
    pub source: String,
}

/// 捕获层产出的原始输入事件。
/// 鼠标移动为相对位移（Raw Input / tap 的 delta，未加速），
/// 由 ms-core 的影子光标模型累积为绝对坐标（TECH-REVIEW A-4）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum InputEvent {
    Key {
        key: HidKey,
        down: bool,
    },
    /// 鼠标移动：`dx/dy` 为相对位移（REMOTE 影子累积用，TECH-REVIEW A-4）；
    /// `ax/ay` 为捕获时的绝对光标位置（LOCAL 边缘判定用，更可靠）。
    MouseMove {
        dx: f64,
        dy: f64,
        ax: f64,
        ay: f64,
    },
    Button {
        btn: Button,
        down: bool,
    },
    /// precise=true 表示平滑滚动（Mac 触控板/精密滚轮）
    Scroll {
        dx: f64,
        dy: f64,
        precise: bool,
    },
}

/// 剪贴板中立内容（协议格式映射见 DEVELOPMENT.md §5.2）。
#[derive(Debug, Clone, PartialEq)]
pub enum ClipboardContent {
    Text(String),
    /// 纯 HTML fragment（UTF-8）；CF_HTML 头部封装在 Windows 实现内处理
    Html(String),
    Png(Vec<u8>),
}

/// 把 HTML fragment 退化为纯文本：去标签 + 解码常见实体。用于写剪贴板时附带
/// 一份纯文本格式，使**只认纯文本的目标**（浏览器地址栏/搜索栏、终端等）也能粘贴
/// （否则只写 HTML 格式时这些控件无内容可粘）。退化文本仅作兼容回退，富文本控件
/// 仍优先用 HTML 格式。
pub fn html_to_text(html: &str) -> String {
    // 1) 去标签：丢弃 `<...>` 之间的内容；块级标签换行近似排版
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    let mut tag = String::new();
    for ch in html.chars() {
        match ch {
            '<' => {
                in_tag = true;
                tag.clear();
            }
            '>' => {
                in_tag = false;
                let lower = tag.to_ascii_lowercase();
                let is_close = lower.starts_with('/');
                let name = lower.trim_start_matches('/');
                let block = name.starts_with("p")
                    || name.starts_with("div")
                    || name.starts_with("li")
                    || name.starts_with("tr");
                // 闭合块标签 / 自闭合 <br> 处换行（开标签不换，避免重复空行）
                if name.starts_with("br") || (block && is_close) {
                    out.push('\n');
                }
            }
            _ if in_tag => tag.push(ch),
            _ => out.push(ch),
        }
    }
    // 2) 解码常见实体
    let out = out
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'");
    // 3) 收尾：去掉首尾空白（保留中间换行/空格，URL 等不被破坏）
    out.trim().to_string()
}

/// 事件回调。实现方在捕获线程同步调用；**必须 O(1) 返回、不得阻塞**
/// （钩子/tap 回调时限见 TECH-REVIEW A-2/A-3），重活交给消费侧。
pub type EventSink = Box<dyn FnMut(InputEvent) + Send + 'static>;

// ─────────────────────────── 错误类型 ───────────────────────────

#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    #[error("功能尚未实现: {0}")]
    Unimplemented(&'static str),
    #[error("系统权限不足: {0}")]
    PermissionDenied(String),
    #[error("系统 API 调用失败: {0}")]
    Api(String),
    #[error("IO 错误: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, PlatformError>;

// ─────────────────────────── 能力 trait ───────────────────────────

/// 本机键鼠捕获。
pub trait InputCapture: Send {
    /// 周期检查捕获线程是否仍可用；故障须由应用解除 grab 并释放输入。
    fn check_health(&self) -> Result<()> {
        Ok(())
    }
    /// 开始捕获；grab=true 时拦截事件不让本机响应（控制对端期间）。
    fn start(&mut self, sink: EventSink, grab: bool) -> Result<()>;
    /// 动态切换 grab（进入/退出 REMOTE 的控制权事务，DEVELOPMENT §2.3）。
    fn set_grab(&mut self, grab: bool) -> Result<()>;
    fn stop(&mut self) -> Result<()>;
    /// 将光标钉在屏幕中心并隐藏（REMOTE 期间防止本机光标移动）。
    fn confine_cursor(&mut self, on: bool) -> Result<()>;
}

/// 键鼠事件注入。
pub trait InputInject: Send {
    fn key(&mut self, key: HidKey, down: bool) -> Result<()>;
    /// 绝对移动（本机虚拟屏幕坐标，物理像素）。
    fn mouse_move_to(&mut self, x: f64, y: f64) -> Result<()>;
    /// 切屏入口/返回的显式定位，与连续移动分开，平台可保留必要的warp事务。
    fn mouse_warp_to(&mut self, x: f64, y: f64) -> Result<()> {
        self.mouse_move_to(x, y)
    }
    fn mouse_button(&mut self, btn: Button, down: bool) -> Result<()>;
    fn scroll(&mut self, dx: f64, dy: f64, precise: bool) -> Result<()>;
    /// 普通滚轮是否平滑滚动（只影响非精密滚动的到达方式，不改变总量）。默认不支持。
    fn set_smooth_scroll(&mut self, _enabled: bool) {}
    /// 单按 Shift（中间不按别的键、不点鼠标）是否切换本机中英输入法。用于 Windows 键盘控制 Mac，
    /// 对齐 Windows 微软拼音的习惯；只有需要的平台实现，默认无操作。
    fn set_shift_toggles_input_source(&mut self, _enabled: bool) {}
    /// 释放所有按下状态。断连/切换/权限回退的安全事务成员（FR-305），
    /// 实现必须幂等且尽力而为（单键失败不中断其余释放）。
    fn release_all(&mut self) -> Result<()>;

    /// 不再跟踪某个已注入按下的按钮（之后 `release_all` 不会抬起它）：由别处负责抬起，
    /// 例如跨屏拖放交给拖放桥收尾。默认无操作。
    fn forget_button(&mut self, btn: Button) {
        let _ = btn;
    }
}

/// 系统剪贴板访问。
pub trait ClipboardAccess: Send {
    /// 读取当前内容；机密标记内容（FR-405）返回 None。
    fn read(&mut self) -> Result<Option<ClipboardContent>>;
    /// 写入；实现应同时放入该平台全部等价格式（DEVELOPMENT.md §5.2）。
    fn write(&mut self, content: &ClipboardContent) -> Result<()>;
    /// 平台变更序号（Windows GetClipboardSequenceNumber / macOS changeCount），
    /// 用于"切换时机同步"判断是否有新内容（FR-402）。
    fn change_count(&mut self) -> Result<u64>;

    /// 读取剪贴板中的文件引用（Finder/资源管理器复制的文件，mac `public.file-url`、
    /// Windows `CF_HDROP`），无文件时返回空。用于粘贴式文件传输（FR-501/502）：
    /// 复制文件后切换控制权，源端读出路径并发往对端落地。默认无（非文件平台/未实现）。
    fn read_files(&mut self) -> Result<Vec<PathBuf>> {
        Ok(Vec::new())
    }

    /// 把一组本地文件路径写入剪贴板，使后续粘贴可落地这些文件（接收端落地后调用，
    /// 让对端 Cmd+V/Ctrl+V 能粘贴）。默认未实现（接收仍会落到接收目录，FR-501）。
    fn write_files(&mut self, paths: &[PathBuf]) -> Result<()> {
        let _ = paths;
        Err(PlatformError::Unimplemented("write_files"))
    }
}

/// 拖放落点的类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropKind {
    /// 松手在文件管理器窗口的空白处：落到窗口当前目录，落地后在窗口里选中。
    FolderWindow,
    /// 松手在窗口里的某个子文件夹图标上：落进该子文件夹。
    Subfolder,
    /// 松手在桌面：落到桌面，并摆到松手处。
    Desktop,
}

/// 跨屏拖放的落点（T-508）。
#[derive(Debug, Clone, PartialEq)]
pub struct DropTarget {
    pub folder: PathBuf,
    pub kind: DropKind,
    /// 松手时的光标位置（平台全局坐标：macOS 逻辑点，Windows 物理像素）。
    pub point: (f64, f64),
    /// 平台私有：文件管理器顶层窗口句柄（Windows HWND），落地后选中文件用。
    pub window: isize,
}

/// 跨屏拖放桥（T-508）。源端：识别「正拖着文件」并取消本机拖放会话；目标端：
/// 求松手处光标下的文件夹。默认实现表示平台不支持，上层退回粘贴式传输。
pub trait DragBridge: Send {
    /// 系统拖放板的变更序号（macOS 拖放用的 NSPasteboard「Apple CFPasteboard drag」）。
    /// 按下左键时记一次、穿越屏幕边缘时再读一次：变化说明按下之后开始了一次新的拖放。
    fn drag_change_count(&mut self) -> Option<u64> {
        None
    }

    /// 左键按下（本机物理或对端注入）时 `true`、抬起或穿越后 `false`：没有全局拖放板的
    /// 平台（Windows）据此准备边缘接收条。默认无操作。
    fn set_armed(&mut self, armed: bool) {
        let _ = armed;
    }

    /// 当前拖放板上的文件（真实绝对路径）；没有文件返回空。
    fn dragged_files(&mut self) -> Vec<PathBuf> {
        Vec::new()
    }

    /// 结束本机仍在进行的拖放会话（拖动已带到对端）：避免源应用一直等松手，或在交还
    /// 控制时把文件误放到本机。优先让拖放被本程序的接收窗口「接住」（源端不播放弹回
    /// 动画），做不到再取消。返回 `true` 表示本桥会自己抬起被拖住的左键——对端注入的
    /// 左键随后不应再由注入器抬起（否则文件会先落在本机屏幕边缘）。
    fn cancel_local_drag(&mut self) -> bool {
        false
    }

    /// 光标当前位置下的落点：文件管理器窗口的当前目录、其中的子文件夹，或桌面。解析不到
    /// 返回 `None`（上层落到默认接收目录）。可能阻塞（COM / osascript），放到阻塞线程调用。
    fn drop_target_at_cursor(&mut self) -> Option<DropTarget> {
        None
    }

    /// 文件已落到 `target`：在文件管理器里选中它，桌面上摆到松手处（同一次拖放的第
    /// `index` 个文件依次错开）。尽力而为、可能阻塞，放到阻塞线程调用。默认无操作。
    fn after_drop(&mut self, file: &std::path::Path, target: &DropTarget, index: usize) {
        let _ = (file, target, index);
    }
}

/// 不支持拖放的平台。
pub struct NoDrag;

impl DragBridge for NoDrag {}

/// 屏幕信息。
pub trait ScreenInfo: Send {
    /// 多显示器并集的虚拟屏幕外边界（FR-204）。
    fn virtual_screen(&mut self) -> Result<VirtualScreen>;
    /// 键盘布局标识（如 "com.apple.keylayout.ABC" / KLID 字符串），
    /// 用于布局一致性检测（TECH-REVIEW B-3）。
    fn keyboard_layout(&mut self) -> Result<String>;
    /// 本机坐标单位与逻辑像素之比：Windows 坐标为物理像素，等于 DPI/96；
    /// macOS 坐标本身是逻辑点，为 1.0。用于两端光标速度一致的换算。
    fn coordinate_scale(&mut self) -> f32 {
        1.0
    }
    /// 各显示器的像素矩形与物理尺寸（F-1067）。默认返回空：该平台不提供时按比例穿屏。
    fn monitors_physical(&mut self) -> Vec<PhysicalMonitor> {
        Vec::new()
    }
}

/// 开机自启。
pub trait Autostart: Send {
    fn set_enabled(&mut self, on: bool) -> Result<()>;
    fn is_enabled(&mut self) -> Result<bool>;
}

/// 安全存储（macOS Keychain / Windows DPAPI，FR-703）。
pub trait SecureStore: Send {
    fn get(&mut self, key: &str) -> Result<Option<Vec<u8>>>;
    fn set(&mut self, key: &str, value: &[u8]) -> Result<()>;
    fn delete(&mut self, key: &str) -> Result<()>;
}

/// 平台能力工厂：每个平台 crate 暴露一个实现，app 层经 cfg 选择。
pub trait Platform {
    fn name(&self) -> &'static str;
    fn input_capture(&self) -> Result<Box<dyn InputCapture>>;
    fn input_inject(&self) -> Result<Box<dyn InputInject>>;
    fn clipboard(&self) -> Result<Box<dyn ClipboardAccess>>;
    fn screen_info(&self) -> Result<Box<dyn ScreenInfo>>;
    fn autostart(&self) -> Result<Box<dyn Autostart>>;
    fn secure_store(&self) -> Result<Box<dyn SecureStore>>;

    /// 显示设置（分辨率、刷新率、方向、HDR）；默认不支持。
    fn display_modes(&self) -> Option<Box<dyn display_modes::DisplayModes>> {
        None
    }

    /// 外设电量（F-1068 二期）；默认不支持。
    fn batteries(&self) -> Option<Box<dyn battery::Batteries>> {
        None
    }

    /// 显示器亮度（F-1068）；默认不支持。
    fn brightness(&self) -> Option<Box<dyn brightness::Brightness>> {
        None
    }

    /// 跨屏拖放桥（T-508）；默认不支持。
    fn drag(&self) -> Box<dyn DragBridge> {
        Box::new(NoDrag)
    }

    /// 输入捕获/注入所需的系统授权是否已就绪（macOS「辅助功能」；Windows 普通进程无需
    /// 特殊授权，默认 `true`）。供首次使用引导页检测（FR-803）。
    fn has_input_permission(&self) -> bool {
        true
    }

    /// 引导用户开启输入授权：把本应用加入授权列表并打开系统设置对应页。默认 no-op。
    fn open_input_permission_settings(&self) {}
}

#[cfg(test)]
mod tests {
    use super::html_to_text;

    #[test]
    fn html_退化纯文本_链接取可见文本() {
        assert_eq!(
            html_to_text(r#"<a href="https://example.com">点我</a>"#),
            "点我"
        );
    }

    #[test]
    fn html_退化纯文本_解码实体与去标签() {
        assert_eq!(html_to_text("<b>a&amp;b</b>&nbsp;c&lt;d&gt;"), "a&b c<d>");
    }

    #[test]
    fn html_退化纯文本_纯url原样() {
        // 地址栏最常见场景：富文本里就是一个 URL
        assert_eq!(
            html_to_text("<span>https://example.com/a?b=1&amp;c=2</span>"),
            "https://example.com/a?b=1&c=2"
        );
    }

    #[test]
    fn html_退化纯文本_块级换行() {
        assert_eq!(html_to_text("<p>一</p><p>二</p>"), "一\n二");
    }
}
