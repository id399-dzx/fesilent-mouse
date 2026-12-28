//! 顶部黑曜石灵动岛状态胶囊与快控面板（Phase 2：高频交互革命）。
//!
//! 借鉴 BrimDeck 灵动岛的横宽比例与极简克制美学，融合 Fesilent Mouse 的双机协同场景：
//! - **深邃黑曜石玻璃壳**：`#08090D` 高质感暗色半透底 + 1px 极细镜面内高光 + 柔光投影，
//!   在浅色与深色壁纸上均具备极佳对比度，贴合屏幕顶边与刘海区域。
//! - **收起态（Compact）**：极简全圆角胶囊，彩色双环连接指示 + 设备名/延迟 + 迷你传输环。
//! - **微提示态（Toast）**：跨机复制、传输完成、临时锁定时顺滑展开 2.8 秒，附色块或发光点与倒计时细线。
//! - **展开态（Expanded）**：`656 × 344` 横宽双栏布局（左 62% 跨机剪贴板、右 38% 设备快切与传输），
//!   零嵌套卡片边框、手绘矢量线框图标、悬停浮现行内操作、键盘全导航（↑/↓/Tab/Enter/Esc）。

use ms_platform::battery::{PeripheralKind, kind_of};
use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[path = "capsule_deck.rs"]
mod capsule_deck;
#[path = "capsule_display.rs"]
mod capsule_display;
#[cfg(target_os = "macos")]
#[path = "capsule_phone.rs"]
mod capsule_phone;
#[path = "capsule_screen.rs"]
mod capsule_screen;
#[path = "capsule_widgets.rs"]
mod capsule_widgets;
use capsule_deck::*;
use capsule_display::*;
use capsule_screen::*;
#[cfg(target_os = "macos")]
pub(super) use capsule_widgets::draw_search_icon;
pub(super) use capsule_widgets::truncate_chars;
use capsule_widgets::*;

use egui::{
    Align, Color32, CornerRadius, FontId, Layout, Pos2, Rect, RichText, Sense, Stroke, Vec2,
};
use egui_glow::glow::{self, HasContext as _};
use glutin::context::PossiblyCurrentGlContext as _;
use glutin::prelude::GlSurface as _;
use ms_core::control::ControlState;
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;
use winit::raw_window_handle::HasWindowHandle as _;
use winit::window::{Window, WindowId};

use crate::auto_lock::Cause;
use crate::cliphist::{self, Entry, Kind, SemanticKind};
use crate::config::{CapsuleEdge, CapsuleMode, ClipClickAction};
use crate::status::ConnectionPhase;
use crate::transfers::{self, Dir, Phase};

use super::anim_stats::AnimStats;
use super::crossing_overlay::{
    GlWindow, create_capsule_gl_window, hide_native, log_gl_renderer, platform_cursor,
};
#[cfg(target_os = "macos")]
use super::phone_ui::{self, ModelPicker, PhoneAction};
use super::{blocked_crossing_notice, capturing, install_cjk_font, quiet_corner};

/// Windows 上 `set_outer_position` / `request_inner_size` 使用物理像素；macOS 使用逻辑点。
const PHYSICAL_COORDS: bool = cfg!(target_os = "windows");

/// 窗口顶部/底部/侧边安全边距（逻辑点）：macOS 避开菜单栏/程序坞，Windows 避开任务栏。
const TOP_MARGIN: f64 = if cfg!(target_os = "macos") { 28.0 } else { 8.0 };
const BOTTOM_MARGIN: f64 = if cfg!(target_os = "macos") {
    14.0
} else {
    52.0
};
const SIDE_MARGIN: f64 = 8.0;
/// 触碰边界唤出轮询间隔（轻量，仅检查光标位置，零 GL 开销）。
const EDGE_PEEK_POLL: Duration = Duration::from_millis(120);
/// 多久核对一次胶囊还在不在原位（F-1099）。
const PLACE_CHECK: Duration = Duration::from_secs(1);
/// 触碰边界刚浮现后的宽限停留时间，给用户移入胶囊的余裕。
const EDGE_PEEK_GRACE: Duration = Duration::from_millis(1_400);
/// 胶囊与对端穿越边重合时的边界轻停防误触时长。
const SAME_EDGE_DWELL: Duration = Duration::from_millis(140);
/// 切换显示器信号源的二次确认超时时长（防止误点切黑屏）。
const INPUT_CONFIRM_TTL: Duration = Duration::from_secs(3);

/// macOS 底层铺设系统原生实时磨砂模糊与系统柔影，外窗口紧贴玻璃边缘零留白；
/// Windows 保留 10pt 透明投影区并用 GPU 高斯模糊柔影绘制。
const NATIVE_BLUR: bool = cfg!(target_os = "macos");

/// 三种离散态的外窗口逻辑尺寸。
const COMPACT_WIN: (f64, f64) = if NATIVE_BLUR {
    (252.0, 32.0)
} else {
    (272.0, 52.0)
};
/// 停靠左右侧边时的竖排胶囊宽度与最小高度（逻辑点）。
const COMPACT_VERT_WIN_W: f64 = if NATIVE_BLUR { 38.0 } else { 58.0 };
const COMPACT_VERT_MIN_WIN_H: f64 = if NATIVE_BLUR { 52.0 } else { 72.0 };
const TOAST_WIN: (f64, f64) = if NATIVE_BLUR {
    (364.0, 44.0)
} else {
    (384.0, 64.0)
};
const EXPANDED_WIN: (f64, f64) = if NATIVE_BLUR {
    (680.0, 368.0)
} else {
    (700.0, 388.0)
};

/// 悬停防误触停留时间。
const HOVER_OPEN_DELAY: Duration = Duration::from_millis(160);
/// 指针离开展开面板后的缓冲收起时间。
const HOVER_CLOSE_DELAY: Duration = Duration::from_millis(340);
/// 微提示默认展示时长。
const TOAST_DURATION: Duration = Duration::from_millis(2_800);
/// 动画帧间隔（60 FPS）。
const FRAME_INTERVAL: Duration = Duration::from_micros(16_667);
/// 静止态低频刷新间隔（同步 RTT 与传输状态）。
const IDLE_REFRESH: Duration = Duration::from_millis(900);

// ───────────────────────── 液态玻璃通透色板（支持浅色/深色液态玻璃动态切换） ─────────────────────────
static CAPSULE_DARK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn c_dark() -> bool {
    CAPSULE_DARK.load(std::sync::atomic::Ordering::Relaxed)
}

fn c_primary() -> Color32 {
    if c_dark() {
        Color32::from_rgb(242, 245, 252)
    } else {
        Color32::from_rgb(14, 17, 26)
    }
}

fn c_secondary() -> Color32 {
    if c_dark() {
        Color32::from_rgb(198, 206, 226)
    } else {
        Color32::from_rgb(58, 66, 86)
    }
}

fn c_muted() -> Color32 {
    if c_dark() {
        Color32::from_rgb(152, 162, 186)
    } else {
        Color32::from_rgb(96, 104, 126)
    }
}

fn c_blue() -> Color32 {
    if c_dark() {
        Color32::from_rgb(150, 160, 255)
    } else {
        Color32::from_rgb(79, 70, 229)
    }
}

fn c_hairline() -> Color32 {
    if c_dark() {
        rgba(255, 255, 255, 24)
    } else {
        rgba(15, 23, 42, 24)
    }
}

fn c_glass_chip(strong: bool) -> Color32 {
    if c_dark() {
        rgba(255, 255, 255, if strong { 26 } else { 16 })
    } else {
        rgba(255, 255, 255, if strong { 94 } else { 72 })
    }
}

fn c_glass_rim() -> Color32 {
    if c_dark() {
        rgba(255, 255, 255, 42)
    } else {
        rgba(255, 255, 255, 212)
    }
}

const ACCENT_PURPLE: Color32 = Color32::from_rgb(124, 58, 237);
const ACCENT_GREEN: Color32 = Color32::from_rgb(22, 163, 74);
const ACCENT_AMBER: Color32 = Color32::from_rgb(217, 119, 6);
const ACCENT_RED: Color32 = Color32::from_rgb(220, 38, 38);
/// F-1081：收起胶囊上显示延迟数字的门槛（毫秒）。
const RTT_NOTICE_MS: u32 = 30;
const ACCENT_SKY: Color32 = Color32::from_rgb(2, 132, 199);

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    let pr = ((r as u16 * a as u16 + 127) / 255) as u8;
    let pg = ((g as u16 * a as u16 + 127) / 255) as u8;
    let pb = ((b as u16 * a as u16 + 127) / 255) as u8;
    Color32::from_rgba_premultiplied(pr, pg, pb, a)
}

fn medium_font(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name("medium".into()))
}

/// 顶部状态胶囊的一条轻提示。
#[derive(Clone, Debug)]
pub(super) struct CapsuleToast {
    pub badge: String,
    pub title: String,
    pub detail: String,
    pub accent: Color32,
    pub color_swatch: Option<[u8; 3]>,
    pub created_at: Instant,
    pub duration: Duration,
}

impl CapsuleToast {
    pub(super) fn from_clip(notice: &cliphist::ClipNotice) -> Self {
        Self {
            badge: if notice.from_peer {
                "来自另一台".into()
            } else {
                "已同步".into()
            },
            title: notice.title.clone(),
            detail: notice.detail.clone(),
            accent: if notice.from_peer {
                ACCENT_PURPLE
            } else {
                ACCENT_GREEN
            },
            color_swatch: notice.color_rgb,
            created_at: Instant::now(),
            duration: TOAST_DURATION,
        }
    }

    pub(super) fn info(
        badge: impl Into<String>,
        title: impl Into<String>,
        detail: impl Into<String>,
        accent: Color32,
    ) -> Self {
        Self {
            badge: badge.into(),
            title: title.into(),
            detail: detail.into(),
            accent,
            color_swatch: None,
            created_at: Instant::now(),
            duration: TOAST_DURATION,
        }
    }

    fn remaining_ratio(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.created_at).as_secs_f32();
        let total = self.duration.as_secs_f32().max(0.1);
        (1.0 - elapsed / total).clamp(0.0, 1.0)
    }

    fn expired(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.created_at) >= self.duration
    }
}

/// 胶囊右栏单台设备摘要。
pub(super) struct CapsuleDevice {
    pub id: String,
    pub name: String,
    pub battery: Option<(u8, bool)>,
    pub busy: bool,
}

/// 胶囊中合并展示的一台外设电量（本机 + 跨机对端同步）。
#[derive(Clone, Debug)]
pub(super) struct CapsulePeripheral {
    pub name: String,
    pub percent: Option<u8>,
    pub estimated: bool,
    pub wired: bool,
    pub from_peer: bool,
    pub stale: bool,
}

/// 供胶囊绘制的只读运行时快照。
pub(super) struct CapsuleSnapshot {
    pub dark: bool,
    pub mode: CapsuleMode,
    pub edge: CapsuleEdge,
    pub anchor_x: f32,
    pub monitor: Option<String>,
    pub click_action: ClipClickAction,
    pub shortcut_label: String,
    pub running: bool,
    pub phase: ConnectionPhase,
    pub control_state: ControlState,
    pub locked: bool,
    /// 自动锁着的原因；用户自己锁的、没锁都是 None。
    pub auto_lock: Option<Cause>,
    pub rtt_ms: Option<u32>,
    pub peer: Option<[u8; 32]>,
    pub active_device_id: Option<String>,
    pub active_device_name: Option<String>,
    pub active_device_battery: Option<(u8, bool)>,
    pub devices: Vec<CapsuleDevice>,
    pub shelf_items: Vec<crate::shelf::ShelfItem>,
    pub displays: Vec<ms_platform::brightness::DisplayBrightness>,
    pub displays_loading: bool,
    pub peripherals: Vec<CapsulePeripheral>,
    pub peripherals_loading: bool,
    pub local_read: Option<Instant>,
    pub keep_awake: bool,
    /// 分辨率 / 刷新率 / 方向 / HDR 与待确认的改动。
    pub display_modes: crate::display_settings::DisplayState,
    /// 手机屏的状态与设置（只有 Mac 有，F-1103）。
    #[cfg(target_os = "macos")]
    pub phone: crate::phone_screen::Snapshot,
}

/// 胶囊面板回传给 App 执行的动作。
#[derive(Debug, Clone, PartialEq)]
pub(super) enum CapsuleAction {
    None,
    /// 切换分辨率 / 刷新率 / 方向 / HDR（15 秒内需确认）。
    DisplayChange {
        id: String,
        change: crate::display_settings::Change,
    },
    DisplayKeep,
    DisplayRevert,
    OpenSystemDisplays,
    ToggleLock,
    ToggleRunning,
    SelectDevice(String),
    OpenWorkspace,
    PasteClip {
        id: u64,
        plain_text: bool,
    },
    CopyClip {
        id: u64,
        plain_text: bool,
    },
    DecideTransfer(u64, bool),
    CancelTransfer(u64),
    SendShelfFile(u64),
    SendBatch(Vec<std::path::PathBuf>),
    MoveAnchor {
        edge: CapsuleEdge,
        anchor_x: f32,
        monitor: Option<String>,
    },
    SetMode(CapsuleMode),
    RefreshDisplays,
    RefreshBatteries,
    DisplayBrightnessDrag {
        id: String,
        percent: u8,
    },
    DisplayBrightnessRelease {
        id: String,
        percent: u8,
    },
    AllDisplaysBrightness {
        percent: u8,
        release: bool,
    },
    DisplayContrastDrag {
        id: String,
        percent: u8,
    },
    DisplayContrast {
        id: String,
        percent: u8,
    },
    DisplayVolumeDrag {
        id: String,
        percent: u8,
    },
    DisplayVolume {
        id: String,
        percent: u8,
    },
    DisplayInputSource {
        id: String,
        code: u16,
    },
    ToggleKeepAwake,
    SleepDisplay,
    #[cfg(target_os = "macos")]
    Phone(PhoneAction),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeckTab {
    Clipboard,
    Screen,
    #[cfg(target_os = "macos")]
    Phone,
}

impl DeckTab {
    /// 顶栏上从左到右的页签。
    const ALL: &'static [(Self, &'static str)] = &[
        (Self::Clipboard, "剪贴板"),
        (Self::Screen, "屏幕与外设"),
        #[cfg(target_os = "macos")]
        (Self::Phone, "手机屏"),
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Hidden,
    Compact,
    Toast,
    Expanded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClipFilter {
    All,
    Pinned,
    Images,
    FromPeer,
}

impl ClipFilter {
    const ALL: [Self; 4] = [Self::All, Self::Pinned, Self::Images, Self::FromPeer];

    fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Pinned => "收藏",
            Self::Images => "图片",
            Self::FromPeer => "对端",
        }
    }

    fn dot_color(self) -> Option<Color32> {
        match self {
            Self::All => None,
            Self::Pinned => Some(ACCENT_AMBER),
            Self::Images => Some(ACCENT_SKY),
            Self::FromPeer => Some(ACCENT_PURPLE),
        }
    }

    fn next(self) -> Self {
        match self {
            Self::All => Self::Pinned,
            Self::Pinned => Self::Images,
            Self::Images => Self::FromPeer,
            Self::FromPeer => Self::All,
        }
    }

    fn matches(self, entry: &Entry) -> bool {
        match self {
            Self::All => true,
            Self::Pinned => entry.pinned,
            Self::Images => entry.kind == Kind::Png,
            Self::FromPeer => entry.from_peer,
        }
    }
}

/// 一维阻尼弹簧，用于胶囊平滑出现与展开过渡。
#[derive(Clone, Copy, Debug)]
struct Spring {
    x: f32,
    v: f32,
}

impl Spring {
    const fn new(x: f32) -> Self {
        Self { x, v: 0.0 }
    }

    fn step(&mut self, target: f32, omega: f32, zeta: f32, dt: f32) -> bool {
        let dt = dt.clamp(0.001, 0.05);
        let d = self.x - target;
        let wd = omega * (1.0 - zeta * zeta).max(0.01).sqrt();
        let b = (self.v + zeta * omega * d) / wd;
        let e = (-zeta * omega * dt).exp();
        let cos = (wd * dt).cos();
        let sin = (wd * dt).sin();
        let x = (d * cos + b * sin) * e;
        self.x = target + x;
        self.v = e * wd * (b * cos - d * sin) - zeta * omega * x;
        let settled = (self.x - target).abs() < 1e-3 && self.v.abs() < 0.01;
        if settled {
            self.x = target;
            self.v = 0.0;
        }
        !settled
    }
}

pub(super) struct StatusCapsule {
    window: Window,
    gl_context: glutin::context::PossiblyCurrentContext,
    gl_surface: glutin::surface::Surface<glutin::surface::WindowSurface>,
    gl: Arc<glow::Context>,
    egui_glow: egui_glow::EguiGlow,
    stage: Stage,
    visible: bool,
    focused: bool,
    placed_size: Option<(f64, f64)>,
    placed_pos: Option<(f64, f64)>,
    /// 下次核对位置的时刻，以及上次核对时是不是离了位（只在刚离位时记日志）。
    place_check_at: Instant,
    out_of_place: bool,
    edge: CapsuleEdge,
    anchor_x: f32,
    monitor_name: Option<String>,
    drag_origin: Option<(f64, f64, f64, f64)>,
    edge_peek_grace: Option<Instant>,
    edge_dwell_since: Option<Instant>,
    compact_size: (f64, f64),
    deck_tab: DeckTab,
    expanded_display_id: Option<String>,
    pending_input_confirm: Option<(String, u16, Instant)>,
    /// 手机屏页里展开着的型号名单（F-1103）。
    #[cfg(target_os = "macos")]
    phone_picker: Option<ModelPicker>,
    expand_spring: Spring,
    appear_spring: Spring,
    /// 正在进行的弹出 / 缩回动画：起点与方向（true = 展开）。
    pop_anim: Option<(Instant, bool)>,
    /// 缩回动画结束后要切到的形态（收起成胶囊或隐藏），以及是否已交还焦点。
    pending_collapse: Option<CapsuleMode>,
    /// 预览「morph」：自动展开 / 收起的计时起点。
    preview_morph_start: Option<Instant>,
    /// 弹出、缩回和页面里的动画画得顺不顺。
    anim_stats: AnimStats,
    /// 预览逐帧存图的序号。
    preview_frame: u32,
    last_frame: Instant,
    next_wake: Option<Instant>,
    redraw_pending: bool,
    /// 这次重画只是到点刷新：看得见的内容没变就不画（F-1118）
    timed_refresh: bool,
    /// 收起的胶囊画停稳时的样子
    resting: Option<CompactLook>,
    pointer_inside: bool,
    hover_enter_at: Option<Instant>,
    hover_leave_at: Option<Instant>,
    toast: Option<CapsuleToast>,
    search_open: bool,
    search_query: String,
    filter: ClipFilter,
    selected_idx: usize,
    focus_search_once: bool,
    adding_phrase: bool,
    phrase_draft: String,
    phrase_note: String,
    editing_note: Option<(u64, String)>,
    thumb_cache: HashMap<u64, egui::TextureHandle>,
    preview_locked: bool,
    captured_once: bool,
    applied_dark: Option<bool>,
    file_drop_hover: bool,
}

impl StatusCapsule {
    /// 创建顶部黑曜石灵动岛状态胶囊窗口与独立 egui_glow 上下文。
    ///
    /// # Safety
    /// 调用 glutin 的 GL 上下文与表面创建 FFI，须在主线程事件循环活跃期间调用。
    pub(super) unsafe fn new(event_loop: &ActiveEventLoop) -> Result<Self, String> {
        // SAFETY: 委托给已验证的透明 GL 窗口构造器（可交互模式）。
        let GlWindow {
            window,
            gl_context,
            gl_surface,
            gl,
        } = unsafe { create_capsule_gl_window(event_loop, "Fesilent Capsule", COMPACT_WIN)? };
        log_gl_renderer(&gl, "状态胶囊");
        if capturing() {
            let _ = window.set_cursor_hittest(false);
        }
        let gl = Arc::new(gl);
        let egui_glow = egui_glow::EguiGlow::new(event_loop, Arc::clone(&gl), None, None, true);
        install_cjk_font(&egui_glow.egui_ctx);
        install_capsule_style(&egui_glow.egui_ctx, false);

        let now = Instant::now();
        Ok(Self {
            window,
            gl_context,
            gl_surface,
            gl,
            egui_glow,
            stage: Stage::Hidden,
            visible: false,
            focused: false,
            placed_size: None,
            placed_pos: None,
            place_check_at: now,
            out_of_place: false,
            edge: CapsuleEdge::Top,
            anchor_x: 0.5,
            monitor_name: None,
            drag_origin: None,
            edge_peek_grace: None,
            edge_dwell_since: None,
            compact_size: COMPACT_WIN,
            deck_tab: DeckTab::Clipboard,
            expanded_display_id: None,
            pending_input_confirm: None,
            #[cfg(target_os = "macos")]
            phone_picker: None,
            expand_spring: Spring::new(0.0),
            appear_spring: Spring::new(0.0),
            pop_anim: None,
            pending_collapse: None,
            preview_morph_start: None,
            anim_stats: AnimStats::default(),
            preview_frame: 0,
            last_frame: now,
            next_wake: None,
            redraw_pending: false,
            timed_refresh: false,
            resting: None,
            pointer_inside: false,
            hover_enter_at: None,
            hover_leave_at: None,
            toast: None,
            search_open: false,
            search_query: String::new(),
            filter: ClipFilter::All,
            selected_idx: 0,
            focus_search_once: false,
            adding_phrase: false,
            phrase_draft: String::new(),
            phrase_note: String::new(),
            editing_note: None,
            thumb_cache: HashMap::new(),
            preview_locked: false,
            captured_once: false,
            applied_dark: None,
            file_drop_hover: false,
        })
    }

    pub(super) fn id(&self) -> WindowId {
        self.window.id()
    }

    /// 预览模式专用初始化（`FESILENT_UI_PREVIEW_CAPSULE=expanded|screen|phone|toast|compact`）。
    pub(super) fn apply_preview_override(&mut self, value: &str) {
        match value {
            "expanded" => {
                self.preview_locked = true;
                self.deck_tab = DeckTab::Clipboard;
                self.enter_expanded(false);
            }
            "screen" => {
                self.preview_locked = true;
                self.deck_tab = DeckTab::Screen;
                self.expanded_display_id = Some("a".into());
                self.enter_expanded(false);
            }
            // 手机屏页，样子由 FESILENT_UI_PREVIEW_PHONE 定。
            #[cfg(target_os = "macos")]
            "phone" => {
                self.preview_locked = true;
                self.deck_tab = DeckTab::Phone;
                self.phone_picker = phone_ui::preview_picker();
                self.enter_expanded(false);
            }
            "toast" => {
                self.preview_locked = true;
                self.show_toast(
                    CapsuleToast::info(
                        "来自另一台",
                        "收到另一台的剪贴板",
                        "https://github.com/id399-dzx/fesilent-mouse",
                        ACCENT_PURPLE,
                    ),
                    CapsuleMode::AlwaysVisible,
                );
            }
            // 手机连着时往外推的提示，用的就是真的那句。
            "toast-phone" => {
                self.preview_locked = true;
                let (badge, title, detail, _) = blocked_crossing_notice(
                    ms_core::engine::BlockedCrossing::Locked,
                    Some(Cause::Phone),
                    "Ctrl + Alt + L",
                );
                self.show_toast(
                    CapsuleToast::info(badge, title, detail, ACCENT_AMBER),
                    CapsuleMode::AlwaysVisible,
                );
            }
            "compact" => {
                self.preview_locked = false;
                self.sync_mode(CapsuleMode::AlwaysVisible);
            }
            // 动画检查：收起态 1.5 秒后自动展开，3.5 秒后自动收起；
            // 配合 FESILENT_CAPSULE_FRAMES_DIR 把形变过程逐帧存图。
            "morph" => {
                self.preview_locked = false;
                self.sync_mode(CapsuleMode::AlwaysVisible);
                self.preview_morph_start = Some(Instant::now());
            }
            _ => {}
        }
    }

    /// 正在写东西：光标移开也不自动收起，免得写了一半没了。
    fn typing(&self) -> bool {
        #[cfg(target_os = "macos")]
        let searching = self
            .phone_picker
            .as_ref()
            .is_some_and(|picker| !picker.query.is_empty());
        #[cfg(not(target_os = "macos"))]
        let searching = false;
        searching
            || self.adding_phrase
            || self.editing_note.is_some()
            || !self.search_query.is_empty()
    }

    fn compact_corner_radius(&self) -> f64 {
        if self.edge.is_vertical() { 19.0 } else { 16.0 }
    }

    pub(super) fn sync_anchor(
        &mut self,
        edge: CapsuleEdge,
        anchor_x: f32,
        monitor_name: Option<&str>,
    ) {
        let clamped = anchor_x.clamp(0.05, 0.95);
        let orientation_changed = self.edge.is_vertical() != edge.is_vertical();
        let changed = self.edge != edge
            || (self.anchor_x - clamped).abs() > 0.002
            || self.monitor_name.as_deref() != monitor_name;
        self.edge = edge;
        self.anchor_x = clamped;
        self.monitor_name = monitor_name.map(str::to_owned);
        if orientation_changed {
            self.compact_size = if edge.is_vertical() {
                (COMPACT_VERT_WIN_W, COMPACT_VERT_MIN_WIN_H)
            } else {
                COMPACT_WIN
            };
        }
        if changed && self.visible && self.drag_origin.is_none() {
            let Some(size) = self.stage_size() else {
                return;
            };
            if let Some(px) = self.place_anchored(size) {
                self.gl_surface.resize(
                    &self.gl_context,
                    NonZeroU32::new(px.width).unwrap_or(NonZeroU32::MIN),
                    NonZeroU32::new(px.height).unwrap_or(NonZeroU32::MIN),
                );
            }
            if self.stage == Stage::Compact {
                set_capsule_corner_radius_native(&self.window, self.compact_corner_radius());
            }
            self.request_frame();
        }
    }

    pub(super) fn sync_mode(&mut self, mode: CapsuleMode) {
        if self.preview_locked {
            return;
        }
        match mode {
            CapsuleMode::Off => {
                self.toast = None;
                self.collapse_to_hidden(false);
            }
            CapsuleMode::AlwaysVisible => {
                self.edge_peek_grace = None;
                if self.stage == Stage::Hidden {
                    self.enter_stage(Stage::Compact, false);
                }
            }
            CapsuleMode::EdgePeek | CapsuleMode::EventOnly => {
                if self.stage == Stage::Compact && !self.pointer_inside {
                    self.collapse_to_hidden(false);
                }
            }
        }
    }

    pub(super) fn toggle_expanded(&mut self, mode: CapsuleMode) {
        if mode == CapsuleMode::Off {
            return;
        }
        if self.stage == Stage::Expanded {
            self.collapse(mode, true);
        } else {
            self.search_open = true;
            self.enter_expanded(true);
        }
    }

    /// 托盘左键或主设置页直达：展开/切换胶囊并直接切到「屏幕与外设」页签。
    pub(super) fn screen_open(&self) -> bool {
        self.stage == Stage::Expanded && self.deck_tab == DeckTab::Screen
    }
    pub(super) fn toggle_screen_tab(&mut self, mode: CapsuleMode) {
        if self.stage == Stage::Expanded && self.deck_tab == DeckTab::Screen {
            self.collapse(mode, true);
        } else {
            self.deck_tab = DeckTab::Screen;
            self.search_open = false;
            self.enter_expanded(true);
        }
    }

    pub(super) fn show_toast(&mut self, toast: CapsuleToast, mode: CapsuleMode) {
        if mode == CapsuleMode::Off {
            return;
        }
        self.toast = Some(toast);
        if self.stage != Stage::Expanded {
            self.enter_stage(Stage::Toast, false);
        } else {
            self.request_frame();
        }
    }

    pub(super) fn collapse_for_paste(&mut self, mode: CapsuleMode) {
        self.collapse(mode, true);
    }

    fn enter_expanded(&mut self, grab_focus: bool) {
        // 缩回途中又要展开：取消缩回，直接从当前样子重新弹出。
        self.pending_collapse = None;
        self.hover_enter_at = None;
        self.hover_leave_at = None;
        self.selected_idx = 0;
        self.focus_search_once = grab_focus && self.search_open;
        capture_previous_foreground_native();
        self.enter_stage(Stage::Expanded, grab_focus);
    }

    fn collapse(&mut self, mode: CapsuleMode, restore_focus: bool) {
        super::windows_ui::cancel_clear(&self.egui_glow.egui_ctx);
        self.hover_enter_at = None;
        self.hover_leave_at = None;
        self.adding_phrase = false;
        self.editing_note = None;
        self.search_open = false;
        self.search_query.clear();
        #[cfg(target_os = "macos")]
        {
            self.phone_picker = None;
        }
        let was_focused = self.focused;
        self.focused = false;
        if restore_focus || was_focused {
            restore_previous_foreground_native(&self.window);
        }
        if self.stage == Stage::Expanded && self.visible && !self.preview_locked {
            // 先播缩回动画，结束后再真正切形态（见 finish_collapse）。重复请求不重启动画。
            if self.pending_collapse.is_none() {
                self.pop_anim = Some((Instant::now(), false));
            }
            self.pending_collapse = Some(mode);
            self.request_frame();
            return;
        }
        self.finish_collapse(mode);
    }

    fn finish_collapse(&mut self, mode: CapsuleMode) {
        self.pending_collapse = None;
        self.pop_anim = None;
        match mode {
            CapsuleMode::AlwaysVisible => self.enter_stage(Stage::Compact, false),
            CapsuleMode::EdgePeek | CapsuleMode::EventOnly | CapsuleMode::Off => {
                self.collapse_to_hidden(false);
                set_capsule_alpha_native(&self.window, 1.0);
            }
        }
    }

    fn collapse_to_hidden(&mut self, restore_focus: bool) {
        self.stage = Stage::Hidden;
        self.anim_stats.drop_run();
        self.visible = false;
        self.focused = false;
        self.pointer_inside = false;
        self.hover_enter_at = None;
        self.hover_leave_at = None;
        self.edge_peek_grace = None;
        self.edge_dwell_since = None;
        self.drag_origin = None;
        self.pending_input_confirm = None;
        self.next_wake = None;
        hide_native(&self.window);
        if restore_focus {
            restore_previous_foreground_native(&self.window);
        }
    }

    fn enter_stage(&mut self, stage: Stage, focus: bool) {
        let was_hidden = !self.visible;
        self.stage = stage;
        let (target_size, corner_radius) = match stage {
            Stage::Hidden => return,
            Stage::Compact => (self.compact_size, self.compact_corner_radius()),
            Stage::Toast => (TOAST_WIN, 22.0),
            Stage::Expanded => (EXPANDED_WIN, 22.0),
        };
        if was_hidden {
            self.appear_spring = Spring::new(0.0);
        }
        // 窗口一次就设到目标尺寸；展开时的弹出效果只靠绘制变换和窗口透明度（见 draw）。
        self.place_anchored(target_size);
        set_capsule_corner_radius_native(&self.window, corner_radius);
        if stage == Stage::Expanded && !self.preview_locked {
            self.pop_anim = Some((Instant::now(), true));
            set_capsule_alpha_native(&self.window, 0.0);
        } else {
            set_capsule_alpha_native(&self.window, 1.0);
        }
        self.visible = true;
        if focus {
            focus_capsule_native(&self.window);
            self.focused = true;
        } else {
            show_capsule_no_focus_native(&self.window);
        }
        self.request_frame();
    }

    /// 列出当前全部显示器在胶囊坐标系（Windows 物理像素 / macOS 逻辑点）下的矩形。
    fn all_monitor_bounds(&self) -> Vec<(winit::monitor::MonitorHandle, MonitorBounds)> {
        self.window
            .available_monitors()
            .map(|m| {
                let scale = m.scale_factor().max(0.5);
                let pos = m.position();
                let size = m.size();
                let (x, y, w, h) = if PHYSICAL_COORDS {
                    (
                        f64::from(pos.x),
                        f64::from(pos.y),
                        f64::from(size.width),
                        f64::from(size.height),
                    )
                } else {
                    (
                        f64::from(pos.x) / scale,
                        f64::from(pos.y) / scale,
                        f64::from(size.width) / scale,
                        f64::from(size.height) / scale,
                    )
                };
                let bounds = MonitorBounds { x, y, w, h, scale };
                (m, bounds)
            })
            .collect()
    }

    /// 胶囊当前应停靠的显示器：优先匹配记住的显示器名，找不到（如副屏拔掉）回退主显示器。
    fn dock_monitor(&self) -> Option<winit::monitor::MonitorHandle> {
        if let Some(target) = self.monitor_name.as_deref()
            && let Some(found) = self
                .window
                .available_monitors()
                .find(|m| m.name().as_deref() == Some(target))
        {
            return Some(found);
        }
        self.window
            .primary_monitor()
            .or_else(|| self.window.current_monitor())
            .or_else(|| self.window.available_monitors().next())
    }

    /// 此刻这个形态有多大；藏着时没有。
    fn stage_size(&self) -> Option<(f64, f64)> {
        match self.stage {
            Stage::Hidden => None,
            Stage::Compact => Some(self.compact_size),
            Stage::Toast => Some(TOAST_WIN),
            Stage::Expanded => Some(EXPANDED_WIN),
        }
    }

    /// 按锚点算出窗口该在哪、多大，以及那块屏的缩放。
    fn target_frame(&self, size: (f64, f64)) -> Option<((f64, f64, f64, f64), f64)> {
        let monitor = self.dock_monitor()?;
        let scale = monitor.scale_factor();
        let mpos = monitor.position();
        let msize = monitor.size();
        let frame = place_capsule_anchored(
            (f64::from(mpos.x), f64::from(mpos.y)),
            (f64::from(msize.width), f64::from(msize.height)),
            scale,
            size,
            self.edge,
            self.anchor_x,
            TOP_MARGIN,
            BOTTOM_MARGIN,
            PHYSICAL_COORDS,
        );
        if capturing() {
            let unit = if PHYSICAL_COORDS { 1.0 } else { scale };
            let (x, y) = quiet_corner(
                (f64::from(mpos.x) / unit, f64::from(mpos.y) / unit),
                (
                    f64::from(msize.width) / unit,
                    f64::from(msize.height) / unit,
                ),
            );
            return Some(((x, y, frame.2, frame.3), scale));
        }
        Some((frame, scale))
    }

    /// 屏幕改了分辨率或排列，系统会把窗口挪走，常常挪到屏幕外面，又没有事件告诉我们：
    /// 隔一会儿核对一次，不在原位就摆回来（F-1099）。
    fn keep_in_place(&mut self, now: Instant) {
        if now < self.place_check_at || !self.visible || self.drag_origin.is_some() {
            return;
        }
        self.place_check_at = now + PLACE_CHECK;
        let Some(size) = self.stage_size() else {
            return;
        };
        let (Some(((x, y, ..), _)), Ok(at)) =
            (self.target_frame(size), self.window.outer_position())
        else {
            return;
        };
        let unit = if PHYSICAL_COORDS {
            1.0
        } else {
            self.window.scale_factor()
        };
        let at = (f64::from(at.x) / unit, f64::from(at.y) / unit);
        let moved = out_of_place((x, y), at);
        if moved {
            if !self.out_of_place {
                tracing::info!(target: "mouseshare::ui", from_x = at.0, from_y = at.1, x, y, "胶囊被挪走了，摆回原位");
            }
            self.place_anchored(size);
            self.request_frame();
        }
        self.out_of_place = moved;
    }

    /// 按锚点摆放并设尺寸；尺寸当场生效时返回新的物理尺寸（此时不会再收到 Resized，
    /// 调用方若正在绘制，要立即同步 GL 画布，见 TECH-REVIEW B-21）。
    fn place_anchored(&mut self, size: (f64, f64)) -> Option<winit::dpi::PhysicalSize<u32>> {
        let ((x, y, w, h), scale) = self.target_frame(size)?;
        let resize = self.placed_size != Some((w, h));
        if PHYSICAL_COORDS {
            self.window
                .set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
            if resize {
                let _ = self
                    .window
                    .request_inner_size(winit::dpi::PhysicalSize::new(w, h));
            }
        } else {
            self.window
                .set_outer_position(winit::dpi::LogicalPosition::new(x, y));
            if resize {
                let _ = self
                    .window
                    .request_inner_size(winit::dpi::LogicalSize::new(w, h));
            }
        }
        self.placed_size = Some((w, h));
        self.placed_pos = Some((x, y));
        // 系统（macOS 的 winit）改尺寸时不一定当场回报新尺寸，这里自己换算出像素尺寸。
        resize.then(|| {
            let (pw, ph) = if PHYSICAL_COORDS {
                (w, h)
            } else {
                (w * scale, h * scale)
            };
            winit::dpi::PhysicalSize::new(pw.round() as u32, ph.round() as u32)
        })
    }

    fn begin_drag(&mut self) {
        if let (Some((cx, cy)), Some((wx, wy))) = (platform_cursor(), self.placed_pos) {
            self.drag_origin = Some((cx, cy, wx, wy));
            self.hover_enter_at = None;
            self.hover_leave_at = None;
        }
    }

    fn update_drag(&mut self) {
        let Some((sx, sy, wx, wy)) = self.drag_origin else {
            return;
        };
        let Some((cx, cy)) = platform_cursor() else {
            return;
        };
        let Some((w, h)) = self.placed_size else {
            return;
        };
        let raw_x = wx + (cx - sx);
        let raw_y = wy + (cy - sy);
        let all = self.all_monitor_bounds();
        let bounds: Vec<MonitorBounds> = all.iter().map(|(_, b)| *b).collect();
        let (nx, ny) = clamp_drag_across_monitors(&bounds, raw_x, raw_y, w, h, cx, cy);
        if PHYSICAL_COORDS {
            self.window
                .set_outer_position(winit::dpi::PhysicalPosition::new(nx, ny));
        } else {
            self.window
                .set_outer_position(winit::dpi::LogicalPosition::new(nx, ny));
        }
        self.placed_pos = Some((nx, ny));
    }

    fn finish_drag(
        &mut self,
        snap: &CapsuleSnapshot,
        has_transfer: bool,
    ) -> Option<(CapsuleEdge, f32, Option<String>)> {
        self.drag_origin.take()?;
        let (wx, wy) = self.placed_pos?;
        let (w, h) = self.placed_size?;
        let all = self.all_monitor_bounds();
        let bounds: Vec<MonitorBounds> = all.iter().map(|(_, b)| *b).collect();
        let (px, py) = platform_cursor().unwrap_or((wx + w * 0.5, wy + h * 0.5));
        let idx = monitor_for_point(&bounds, px, py)
            .or_else(|| monitor_for_point(&bounds, wx + w * 0.5, wy + h * 0.5))?;
        let (monitor, mb) = &all[idx];
        let was_vertical = self.edge.is_vertical();
        let edge = snap_edge_for_drop(*mb, px, py);
        let anchor_x = if edge.is_vertical() {
            if was_vertical {
                let span = (mb.h - h).max(1.0);
                (((wy - mb.y) / span) as f32).clamp(0.05, 0.95)
            } else {
                (((py - mb.y) / mb.h.max(1.0)) as f32).clamp(0.05, 0.95)
            }
        } else if !was_vertical {
            let span = (mb.w - w).max(1.0);
            (((wx - mb.x) / span) as f32).clamp(0.05, 0.95)
        } else {
            (((px - mb.x) / mb.w.max(1.0)) as f32).clamp(0.05, 0.95)
        };
        let monitor_name = monitor.name();
        self.edge = edge;
        self.anchor_x = anchor_x;
        self.monitor_name = monitor_name.clone();
        self.compact_size = compact_size_for(edge, snap, has_transfer);
        let Some(logical) = self.stage_size() else {
            return Some((edge, anchor_x, monitor_name));
        };
        if let Some(new_size) = self.place_anchored(logical) {
            self.gl_surface.resize(
                &self.gl_context,
                NonZeroU32::new(new_size.width).unwrap_or(NonZeroU32::MIN),
                NonZeroU32::new(new_size.height).unwrap_or(NonZeroU32::MIN),
            );
        }
        if self.stage == Stage::Compact {
            set_capsule_corner_radius_native(&self.window, self.compact_corner_radius());
        }
        self.request_frame();
        Some((edge, anchor_x, monitor_name))
    }

    fn cursor_touches_edge_peek(&self, same_edge_as_peer: bool) -> bool {
        let Some((cx, cy)) = platform_cursor() else {
            return false;
        };
        let Some(monitor) = self.dock_monitor() else {
            return false;
        };
        let scale = monitor.scale_factor().max(0.5);
        let mpos = monitor.position();
        let msize = monitor.size();
        let (mx, my, mw, mh) = if PHYSICAL_COORDS {
            (
                f64::from(mpos.x),
                f64::from(mpos.y),
                f64::from(msize.width),
                f64::from(msize.height),
            )
        } else {
            (
                f64::from(mpos.x) / scale,
                f64::from(mpos.y) / scale,
                f64::from(msize.width) / scale,
                f64::from(msize.height) / scale,
            )
        };
        let edge_tol = if PHYSICAL_COORDS { 5.0 * scale } else { 4.0 };
        let half_logical = if same_edge_as_peer { 90.0 } else { 200.0 };
        let half_band = if PHYSICAL_COORDS {
            half_logical * scale
        } else {
            half_logical
        };
        let ratio = f64::from(self.anchor_x.clamp(0.05, 0.95));
        match self.edge {
            CapsuleEdge::Top => {
                cy >= my - 1.0 && cy <= my + edge_tol && (cx - (mx + mw * ratio)).abs() <= half_band
            }
            CapsuleEdge::Bottom => {
                cy <= my + mh + 1.0
                    && cy >= my + mh - edge_tol
                    && (cx - (mx + mw * ratio)).abs() <= half_band
            }
            CapsuleEdge::Left => {
                cx >= mx - 1.0 && cx <= mx + edge_tol && (cy - (my + mh * ratio)).abs() <= half_band
            }
            CapsuleEdge::Right => {
                cx <= mx + mw + 1.0
                    && cx >= mx + mw - edge_tol
                    && (cy - (my + mh * ratio)).abs() <= half_band
            }
        }
    }

    pub(super) fn resized(&self, size: winit::dpi::PhysicalSize<u32>, make_current: bool) {
        if make_current && self.gl_context.make_current(&self.gl_surface).is_err() {
            return;
        }
        self.gl_surface.resize(
            &self.gl_context,
            NonZeroU32::new(size.width).unwrap_or(NonZeroU32::MIN),
            NonZeroU32::new(size.height).unwrap_or(NonZeroU32::MIN),
        );
    }

    pub(super) fn on_window_event(
        &mut self,
        event: &WindowEvent,
        mode: CapsuleMode,
        hover_expand: bool,
    ) {
        match event {
            WindowEvent::CursorEntered { .. } => {
                self.pointer_inside = true;
                self.hover_leave_at = None;
                self.edge_peek_grace = None;
                if hover_expand
                    && self.drag_origin.is_none()
                    && matches!(self.stage, Stage::Compact | Stage::Toast)
                {
                    let due = Instant::now() + HOVER_OPEN_DELAY;
                    self.hover_enter_at = Some(due);
                    self.schedule_wake(due);
                }
            }
            WindowEvent::CursorLeft { .. } => {
                self.pointer_inside = false;
                self.hover_enter_at = None;
                if self.drag_origin.is_some() {
                    return;
                }
                let should_auto_close = (self.stage == Stage::Expanded && !self.typing())
                    || (self.stage == Stage::Compact && mode == CapsuleMode::EdgePeek);
                if should_auto_close && !self.preview_locked {
                    let due = Instant::now() + HOVER_CLOSE_DELAY;
                    self.hover_leave_at = Some(due);
                    self.schedule_wake(due);
                }
            }
            WindowEvent::HoveredFile(_) => {
                self.file_drop_hover = true;
                if matches!(self.stage, Stage::Compact | Stage::Toast) {
                    self.enter_expanded(false);
                } else {
                    self.request_frame();
                }
            }
            WindowEvent::HoveredFileCancelled => {
                self.file_drop_hover = false;
                self.request_frame();
            }
            WindowEvent::DroppedFile(path) => {
                self.file_drop_hover = false;
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "文件".into());
                let _ = crate::shelf::add_paths([path.clone()]);
                if self.stage != Stage::Expanded {
                    self.show_toast(
                        CapsuleToast::info(
                            "待发文件",
                            "已加入待发文件",
                            format!("{name} · 已暂存"),
                            c_blue(),
                        ),
                        mode,
                    );
                } else {
                    self.request_frame();
                }
            }
            WindowEvent::Focused(false) => {
                self.focused = false;
                if self.stage == Stage::Expanded && !self.preview_locked && !self.pointer_inside {
                    self.collapse(mode, false);
                }
            }
            _ => {}
        }
        let resp = self.egui_glow.on_window_event(&self.window, event);
        if resp.repaint && self.visible {
            self.request_frame();
        }
    }

    pub(super) fn tick(
        &mut self,
        now: Instant,
        mode: CapsuleMode,
        hover_expand: bool,
        same_edge_as_peer: bool,
    ) {
        self.keep_in_place(now);
        if mode == CapsuleMode::EdgePeek && !self.preview_locked {
            if self.stage == Stage::Hidden {
                if self.cursor_touches_edge_peek(same_edge_as_peer) {
                    let ready = if same_edge_as_peer {
                        let since = *self.edge_dwell_since.get_or_insert(now);
                        now.saturating_duration_since(since) >= SAME_EDGE_DWELL
                    } else {
                        true
                    };
                    if ready {
                        self.edge_dwell_since = None;
                        self.edge_peek_grace = Some(now + EDGE_PEEK_GRACE);
                        self.enter_stage(Stage::Compact, false);
                    } else {
                        self.next_wake = Some(now + Duration::from_millis(50));
                    }
                } else {
                    self.edge_dwell_since = None;
                    self.next_wake = Some(now + EDGE_PEEK_POLL);
                }
            } else if self.stage == Stage::Compact
                && !self.pointer_inside
                && self.drag_origin.is_none()
                && self.edge_peek_grace.is_some_and(|due| now >= due)
            {
                self.edge_peek_grace = None;
                self.collapse_to_hidden(false);
            }
        }
        if let Some(due) = self.hover_enter_at
            && now >= due
        {
            self.hover_enter_at = None;
            if self.pointer_inside
                && self.drag_origin.is_none()
                && hover_expand
                && matches!(self.stage, Stage::Compact | Stage::Toast)
            {
                self.enter_expanded(false);
            }
        }
        if let Some(due) = self.hover_leave_at
            && now >= due
        {
            self.hover_leave_at = None;
            if !self.pointer_inside && self.drag_origin.is_none() && !self.preview_locked {
                if self.stage == Stage::Expanded && !self.typing() {
                    self.collapse(mode, false);
                } else if self.stage == Stage::Compact && mode == CapsuleMode::EdgePeek {
                    self.collapse_to_hidden(false);
                }
            }
        }
        if let Some(toast) = &self.toast
            && toast.expired(now)
            && !self.preview_locked
        {
            self.toast = None;
            if self.stage == Stage::Toast {
                match mode {
                    CapsuleMode::AlwaysVisible => self.enter_stage(Stage::Compact, false),
                    CapsuleMode::EdgePeek | CapsuleMode::EventOnly | CapsuleMode::Off => {
                        self.collapse_to_hidden(false);
                    }
                }
            }
        }
        if self.visible && !self.redraw_pending && self.next_wake.is_some_and(|due| now >= due) {
            self.request_frame();
            self.timed_refresh = true;
        }
    }

    pub(super) fn next_wake(&self) -> Option<Instant> {
        let mut earliest = if self.redraw_pending {
            None
        } else {
            self.next_wake
        };
        for candidate in [
            self.hover_enter_at,
            self.hover_leave_at,
            self.edge_peek_grace,
        ]
        .into_iter()
        .flatten()
        {
            earliest = Some(earliest.map_or(candidate, |cur| cur.min(candidate)));
        }
        earliest
    }

    fn schedule_wake(&mut self, at: Instant) {
        self.next_wake = Some(self.next_wake.map_or(at, |cur| cur.min(at)));
    }

    pub(super) fn request_frame(&mut self) {
        if !self.visible {
            return;
        }
        self.redraw_pending = true;
        self.timed_refresh = false;
        self.window.request_redraw();
    }

    pub(super) fn draw(&mut self, snap: &CapsuleSnapshot, make_current: bool) -> CapsuleAction {
        self.redraw_pending = false;
        let timed = std::mem::take(&mut self.timed_refresh);
        if !self.visible || self.stage == Stage::Hidden {
            self.next_wake = None;
            return CapsuleAction::None;
        }
        if make_current && self.gl_context.make_current(&self.gl_surface).is_err() {
            return CapsuleAction::None;
        }
        self.sync_anchor(snap.edge, snap.anchor_x, snap.monitor.as_deref());
        CAPSULE_DARK.store(snap.dark, std::sync::atomic::Ordering::Relaxed);
        if self.applied_dark != Some(snap.dark) {
            self.applied_dark = Some(snap.dark);
            set_capsule_appearance_dark_native(&self.window, snap.dark);
            install_capsule_style(&self.egui_glow.egui_ctx, snap.dark);
        }

        let now = Instant::now();
        let look = CompactLook::of(snap);
        if timed && !self.pointer_inside && self.resting.as_ref() == Some(&look) {
            self.next_wake = Some(now + IDLE_REFRESH);
            return CapsuleAction::None;
        }
        if let Some(start) = self.preview_morph_start {
            let t = now.saturating_duration_since(start).as_secs_f32();
            if t > 3.5 && self.stage == Stage::Expanded {
                self.collapse(CapsuleMode::AlwaysVisible, false);
                self.preview_morph_start = None;
            } else if t > 1.5 && self.stage == Stage::Compact {
                self.enter_expanded(false);
            }
        }
        let dt = now.saturating_duration_since(self.last_frame).as_secs_f32();
        self.last_frame = now;

        let target_expand = if self.stage == Stage::Expanded {
            1.0
        } else {
            0.0
        };
        let moving_expand = self.expand_spring.step(target_expand, 18.0, 0.80, dt);
        let moving_appear = self.appear_spring.step(1.0, 22.0, 0.86, dt);
        let appear = if self.preview_locked {
            1.0
        } else {
            self.appear_spring.x.clamp(0.0, 1.0)
        };
        let stage = self.stage;
        // 弹出 / 缩回：只做缩放与透明度，不动窗口尺寸。
        let (pop_scale, pop_alpha, popping) = match self.pop_anim {
            Some((start, expanding)) => {
                let dur = if expanding { POP_IN } else { POP_OUT };
                let t = now.saturating_duration_since(start).as_secs_f32() / dur.as_secs_f32();
                let (scale, alpha) = pop(t, expanding);
                if t >= 1.0 {
                    self.pop_anim = None;
                    if expanding {
                        set_capsule_alpha_native(&self.window, 1.0);
                    } else if let Some(mode) = self.pending_collapse {
                        self.finish_collapse(mode);
                        self.request_frame();
                        return CapsuleAction::None;
                    }
                } else if NATIVE_BLUR {
                    set_capsule_alpha_native(&self.window, f64::from(alpha));
                }
                (scale, alpha, t < 1.0)
            }
            None => (1.0, 1.0, false),
        };
        // macOS 用窗口透明度淡入淡出（连原生毛玻璃一起）；Windows 外壳是自己画的，用绘制透明度。
        let draw_alpha = if NATIVE_BLUR { 1.0 } else { pop_alpha };
        let edge = self.edge;
        let toast_clone = self.toast.clone();

        let mut action = CapsuleAction::None;
        let mut request_expand = false;
        let mut request_collapse = false;
        let mut request_focus = false;
        let mut animating = false;
        let mut drag_started = false;
        let mut drag_active = false;
        let mut drag_stopped = false;

        let clips = if stage == Stage::Expanded {
            cliphist::snapshot()
        } else {
            Vec::new()
        };
        let active_transfer = active_transfer_summary();
        let desired_compact = compact_size_for(self.edge, snap, active_transfer.is_some());
        if (self.compact_size.0 - desired_compact.0).abs() > 1.0
            || (self.compact_size.1 - desired_compact.1).abs() > 1.0
        {
            self.compact_size = desired_compact;
            if self.stage == Stage::Compact && self.drag_origin.is_none() {
                if let Some(new_size) = self.place_anchored(self.compact_size) {
                    self.gl_surface.resize(
                        &self.gl_context,
                        NonZeroU32::new(new_size.width).unwrap_or(NonZeroU32::MIN),
                        NonZeroU32::new(new_size.height).unwrap_or(NonZeroU32::MIN),
                    );
                }
                set_capsule_corner_radius_native(&self.window, self.compact_corner_radius());
            }
        }
        let recent_transfers = if stage == Stage::Expanded {
            transfers::center().history()
        } else {
            Vec::new()
        };

        let file_drop_hover = self.file_drop_hover;
        let egui_glow = &mut self.egui_glow;
        let window = &self.window;
        let search_open = &mut self.search_open;
        let search_query = &mut self.search_query;
        let filter = &mut self.filter;
        let selected_idx = &mut self.selected_idx;
        let focus_search_once = &mut self.focus_search_once;
        let adding_phrase = &mut self.adding_phrase;
        let phrase_draft = &mut self.phrase_draft;
        let phrase_note = &mut self.phrase_note;
        let editing_note = &mut self.editing_note;
        let thumb_cache = &mut self.thumb_cache;
        let deck_tab = &mut self.deck_tab;
        let expanded_display_id = &mut self.expanded_display_id;
        let pending_input_confirm = &mut self.pending_input_confirm;
        #[cfg(target_os = "macos")]
        let phone_picker = &mut self.phone_picker;
        if pending_input_confirm
            .as_ref()
            .is_some_and(|(_, _, due)| now >= *due)
        {
            *pending_input_confirm = None;
        }

        egui_glow.run(window, |ctx| {
            if stage == Stage::Expanded {
                let live_ids: HashSet<u64> = clips.iter().map(|e| e.id).collect();
                thumb_cache.retain(|id, _| live_ids.contains(id));
            }

            let screen = ctx.screen_rect();
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(Color32::TRANSPARENT))
                .show(ctx, |ui| {
                    // 以胶囊贴着的那条边的中点为支点缩放，像从胶囊里弹出来。
                    if popping {
                        let pivot = match edge {
                            CapsuleEdge::Top => screen.center_top(),
                            CapsuleEdge::Bottom => screen.center_bottom(),
                            CapsuleEdge::Left => screen.left_center(),
                            CapsuleEdge::Right => screen.right_center(),
                        };
                        let transform = egui::emath::TSTransform::from_translation(pivot.to_vec2())
                            * egui::emath::TSTransform::from_scaling(pop_scale)
                            * egui::emath::TSTransform::from_translation(-pivot.to_vec2());
                        ui.ctx().set_transform_layer(ui.layer_id(), transform);
                    } else {
                        ui.ctx()
                            .set_transform_layer(ui.layer_id(), egui::emath::TSTransform::IDENTITY);
                    }
                    ui.multiply_opacity(draw_alpha);
                    match stage {
                        Stage::Compact => {
                            let ev = if edge.is_vertical() {
                                draw_compact_pill_vertical(
                                    ui,
                                    screen,
                                    snap,
                                    active_transfer.as_ref(),
                                    appear,
                                )
                            } else {
                                draw_compact_pill(
                                    ui,
                                    screen,
                                    snap,
                                    active_transfer.as_ref(),
                                    appear,
                                )
                            };
                            if ev.clicked {
                                request_expand = true;
                            }
                            drag_started |= ev.drag_started;
                            drag_active |= ev.dragged;
                            drag_stopped |= ev.drag_stopped;
                        }
                        Stage::Toast => {
                            let clicked = if let Some(toast) = &toast_clone {
                                draw_toast_pill(ui, screen, toast, now, appear)
                            } else if edge.is_vertical() {
                                draw_compact_pill_vertical(
                                    ui,
                                    screen,
                                    snap,
                                    active_transfer.as_ref(),
                                    appear,
                                )
                                .clicked
                            } else {
                                draw_compact_pill(
                                    ui,
                                    screen,
                                    snap,
                                    active_transfer.as_ref(),
                                    appear,
                                )
                                .clicked
                            };
                            if clicked {
                                request_expand = true;
                            }
                        }
                        Stage::Expanded => {
                            let out = draw_expanded_deck(
                                ui,
                                screen,
                                snap,
                                &clips,
                                active_transfer.as_ref(),
                                &recent_transfers,
                                appear,
                                file_drop_hover,
                                deck_tab,
                                expanded_display_id,
                                pending_input_confirm,
                                #[cfg(target_os = "macos")]
                                phone_picker,
                                now,
                                search_open,
                                search_query,
                                filter,
                                selected_idx,
                                focus_search_once,
                                adding_phrase,
                                phrase_draft,
                                phrase_note,
                                editing_note,
                                thumb_cache,
                            );
                            action = out.action;
                            request_collapse = out.collapse;
                            request_focus = out.focus_input;
                            animating = out.animating;
                            drag_started |= out.drag_started;
                            drag_active |= out.dragged;
                            drag_stopped |= out.drag_stopped;
                        }
                        Stage::Hidden => {}
                    }
                });
        });

        // SAFETY: 当前 GL 上下文已绑定为本胶囊窗口；清屏全透明，使黑曜石胶囊与投影透出桌面。
        unsafe {
            self.gl.clear_color(0.0, 0.0, 0.0, 0.0);
            self.gl.clear(glow::COLOR_BUFFER_BIT);
        }
        self.egui_glow.paint(&self.window);
        if !self.captured_once
            && let Some(path) = std::env::var_os("FESILENT_CAPSULE_CAPTURE_PATH")
            && appear >= 0.99
        {
            capture_capsule_png(&self.gl, &self.window, PathBuf::from(path));
            self.captured_once = true;
        }
        if popping && let Some(dir) = std::env::var_os("FESILENT_CAPSULE_FRAMES_DIR") {
            let path = PathBuf::from(dir).join(format!("frame-{:03}.png", self.preview_frame));
            self.preview_frame += 1;
            capture_capsule_png(&self.gl, &self.window, path);
        }
        if let Some(report) = self
            .anim_stats
            .frame(now, now.elapsed(), popping || animating)
        {
            report.log("胶囊");
        }
        let _ = self.gl_surface.swap_buffers(&self.gl_context);

        if drag_started {
            self.begin_drag();
        }
        if drag_active {
            self.update_drag();
        }
        if drag_stopped
            && let Some((edge, anchor_x, monitor)) =
                self.finish_drag(snap, active_transfer.is_some())
            && matches!(action, CapsuleAction::None)
        {
            action = CapsuleAction::MoveAnchor {
                edge,
                anchor_x,
                monitor,
            };
        }

        if request_focus && !self.focused {
            focus_capsule_native(&self.window);
            self.focused = true;
        }
        if request_expand && self.drag_origin.is_none() {
            self.enter_expanded(true);
        } else if request_collapse && !self.preview_locked {
            self.collapse(snap.mode, true);
        }

        let needs_anim = moving_expand
            || moving_appear
            || animating
            || popping
            || self.pop_anim.is_some()
            || self.drag_origin.is_some()
            || self.stage == Stage::Toast
            || active_transfer.is_some();
        let resting = self.stage == Stage::Compact && !needs_anim && !self.preview_locked;
        self.resting = resting.then_some(look);
        self.next_wake = if !self.visible {
            None
        } else if needs_anim {
            Some(now + FRAME_INTERVAL)
        } else {
            Some(now + IDLE_REFRESH)
        };

        action
    }
}

struct ActiveTransferBrief {
    id: u64,
    name: String,
    dir: Dir,
    phase: Phase,
    progress: f32,
    rate_bps: f64,
}

fn active_transfer_summary() -> Option<ActiveTransferBrief> {
    let list = transfers::center().snapshot();
    let item = list
        .into_iter()
        .find(|v| matches!(v.phase, Phase::Active | Phase::Confirm))?;
    let progress = if item.total == 0 {
        0.0
    } else {
        (item.transferred as f64 / item.total as f64).clamp(0.0, 1.0) as f32
    };
    Some(ActiveTransferBrief {
        id: item.id,
        name: item.name,
        dir: item.dir,
        phase: item.phase,
        progress,
        rate_bps: item.rate_bps,
    })
}

/// 锁着时的短标签。原因写全了会压到旁边的电量和页签，完整的放在锁按钮的提示里。
fn lock_label(cause: Option<&Cause>) -> &'static str {
    match cause {
        Some(Cause::Phone) => "手机远程中",
        _ => "已锁在本机",
    }
}

/// 状态点的颜色、标签，以及偏高时才有的延迟。
fn status_accent(snap: &CapsuleSnapshot) -> (Color32, String, Option<String>) {
    if snap.locked {
        let label = lock_label(snap.auto_lock.as_ref());
        return (ACCENT_AMBER, label.into(), None);
    }
    if !snap.running {
        return (c_muted(), "未启用互控".into(), None);
    }
    match snap.phase {
        ConnectionPhase::Connected => {
            let name = snap.active_device_name.as_deref().unwrap_or("已连接");
            // F-1081：延迟正常时不显示数字，只在偏高（≥ 30ms）时提醒。
            let rtt = snap
                .rtt_ms
                .filter(|&ms| ms >= RTT_NOTICE_MS)
                .map(|ms| format!("{ms}ms"));
            match snap.control_state {
                ControlState::Remote => (ACCENT_PURPLE, format!("控制 {name}"), rtt),
                ControlState::Controlled => (ACCENT_SKY, format!("{name} 控制中"), rtt),
                ControlState::Local => (ACCENT_GREEN, name.to_owned(), rtt),
            }
        }
        ConnectionPhase::Pairing => (ACCENT_PURPLE, "核对配对码".into(), None),
        ConnectionPhase::Reconnecting => (ACCENT_AMBER, "重连中…".into(), None),
        ConnectionPhase::PermissionRequired => (ACCENT_RED, "需辅助权限".into(), None),
        ConnectionPhase::Failed => (ACCENT_RED, "连接异常".into(), None),
        ConnectionPhase::Discovering | ConnectionPhase::Connecting => {
            (ACCENT_AMBER, "查找设备…".into(), None)
        }
        ConnectionPhase::Listening => (ACCENT_GREEN, "等待接入".into(), None),
        ConnectionPhase::Idle => (c_muted(), "待连接".into(), None),
    }
}

/// 收起的胶囊上看得见的全部内容。没变就不用重画。
#[derive(Debug, PartialEq)]
pub(super) struct CompactLook {
    dark: bool,
    size: (f64, f64),
    status: (Color32, String, Option<String>),
    connected: bool,
    transfer: bool,
    battery: Option<(u8, bool)>,
    peripherals: Vec<(PeripheralKind, u8)>,
}

impl CompactLook {
    pub(super) fn of(snap: &CapsuleSnapshot) -> Self {
        let transfer = active_transfer_summary().is_some();
        Self {
            dark: snap.dark,
            size: compact_size_for(snap.edge, snap, transfer),
            status: status_accent(snap),
            connected: snap.phase == ConnectionPhase::Connected,
            transfer,
            battery: snap.active_device_battery,
            peripherals: compact_peripherals(&snap.peripherals),
        }
    }
}

/// 顶点色竖向渐变（零纹理、GPU 平滑插值），用于液态玻璃顶部透镜光泽与底部暖色焦散。
fn paint_vertical_gradient(painter: &egui::Painter, rect: Rect, top: Color32, bottom: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    painter.add(egui::Shape::mesh(mesh));
}

/// 液态玻璃通透外壳：
/// - 极低白雾釉面（macOS 原生模糊下仅 9–11% 透白），让背后壁纸与窗口色彩清晰透出；
/// - 顶部弧面透镜反光 + 冷青蓝折射色散 + 底部暖光焦散（与主工作台 liquid_glass.rs 同源光学语言）；
/// - 双层玻璃倒角（内纯白强镜面高光 + 外极细冷灰轮廓）。
fn paint_frosted_shell(
    painter: &egui::Painter,
    rect: Rect,
    radius: f32,
    alpha: f32,
    compact: bool,
) {
    let r = radius.min(40.0) as u8;
    if !NATIVE_BLUR {
        let shadow = egui::epaint::Shadow {
            offset: [0, 4],
            blur: 18,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(15, 23, 42, (34.0 * alpha) as u8),
        };
        painter.add(shadow.as_shape(rect, CornerRadius::same(r)));
    }

    let dark = c_dark();
    let base_col = if dark {
        let a = if NATIVE_BLUR {
            if compact { 58.0 } else { 72.0 }
        } else if compact {
            196.0
        } else {
            210.0
        };
        rgba(14, 18, 28, (a * alpha) as u8)
    } else {
        let a = if NATIVE_BLUR {
            if compact { 22.0 } else { 28.0 }
        } else if compact {
            162.0
        } else {
            176.0
        };
        rgba(255, 255, 255, (a * alpha) as u8)
    };
    painter.rect_filled(rect, CornerRadius::same(r), base_col);

    // 2. 顶部弧面玻璃折射高光渐层 + 底部微暖焦散（赋予真实光学透镜厚度感）
    let vertical_pill = compact && rect.height() > rect.width();
    let inset_x = (radius * 0.45).min(12.0);
    let top_h = if vertical_pill {
        34.0_f32.min(rect.height() * 0.34)
    } else if compact {
        rect.height() * 0.48
    } else {
        56.0_f32.min(rect.height() * 0.22)
    };
    let top_sheen = Rect::from_min_max(
        Pos2::new(rect.left() + inset_x, rect.top() + 1.0),
        Pos2::new(
            rect.right() - inset_x,
            (rect.top() + top_h).min(rect.bottom()),
        ),
    );
    paint_vertical_gradient(
        painter,
        top_sheen,
        if dark {
            rgba(180, 200, 255, (38.0 * alpha) as u8)
        } else {
            rgba(
                255,
                255,
                255,
                ((if NATIVE_BLUR { 88.0 } else { 115.0 }) * alpha) as u8,
            )
        },
        rgba(230, 240, 255, 0),
    );

    let bot_h = if vertical_pill {
        26.0_f32.min(rect.height() * 0.26)
    } else if compact {
        rect.height() * 0.34
    } else {
        34.0_f32.min(rect.height() * 0.14)
    };
    let bot_caustic = Rect::from_min_max(
        Pos2::new(
            rect.left() + inset_x,
            (rect.bottom() - bot_h).max(rect.top()),
        ),
        Pos2::new(rect.right() - inset_x, rect.bottom() - 1.0),
    );
    paint_vertical_gradient(
        painter,
        bot_caustic,
        rgba(255, 224, 206, 0),
        if dark {
            rgba(124, 152, 255, (28.0 * alpha) as u8)
        } else {
            rgba(
                255,
                228,
                212,
                ((if NATIVE_BLUR { 46.0 } else { 62.0 }) * alpha) as u8,
            )
        },
    );

    // 3. 镜面高光线与冷青色散线（横排画在上下沿，竖排画在左右沿）
    let glint_inset = (radius * 0.65).max(12.0);
    if vertical_pill {
        if rect.height() > (glint_inset + 6.0) * 2.0 {
            painter.line_segment(
                [
                    Pos2::new(rect.left() + 1.1, rect.top() + glint_inset),
                    Pos2::new(rect.left() + 1.1, rect.bottom() - glint_inset),
                ],
                Stroke::new(
                    1.2_f32,
                    rgba(
                        255,
                        255,
                        255,
                        ((if dark { 100.0 } else { 240.0 }) * alpha) as u8,
                    ),
                ),
            );
            painter.line_segment(
                [
                    Pos2::new(rect.left() + 2.3, rect.top() + glint_inset + 5.0),
                    Pos2::new(rect.left() + 2.3, rect.bottom() - glint_inset - 5.0),
                ],
                Stroke::new(0.8_f32, rgba(168, 204, 255, (105.0 * alpha) as u8)),
            );
            painter.line_segment(
                [
                    Pos2::new(rect.right() - 1.4, rect.top() + glint_inset + 6.0),
                    Pos2::new(rect.right() - 1.4, rect.bottom() - glint_inset - 6.0),
                ],
                Stroke::new(
                    0.9_f32,
                    if dark {
                        rgba(148, 176, 255, (68.0 * alpha) as u8)
                    } else {
                        rgba(255, 226, 208, (110.0 * alpha) as u8)
                    },
                ),
            );
        }
    } else if rect.width() > (glint_inset + 8.0) * 2.0 {
        painter.line_segment(
            [
                Pos2::new(rect.left() + glint_inset, rect.top() + 1.1),
                Pos2::new(rect.right() - glint_inset, rect.top() + 1.1),
            ],
            Stroke::new(
                1.2_f32,
                rgba(
                    255,
                    255,
                    255,
                    ((if dark { 110.0 } else { 250.0 }) * alpha) as u8,
                ),
            ),
        );
        painter.line_segment(
            [
                Pos2::new(rect.left() + glint_inset + 6.0, rect.top() + 2.3),
                Pos2::new(rect.right() - glint_inset - 6.0, rect.top() + 2.3),
            ],
            Stroke::new(0.8_f32, rgba(168, 204, 255, (115.0 * alpha) as u8)),
        );
        painter.line_segment(
            [
                Pos2::new(rect.left() + glint_inset + 8.0, rect.bottom() - 1.4),
                Pos2::new(rect.right() - glint_inset - 8.0, rect.bottom() - 1.4),
            ],
            Stroke::new(
                0.9_f32,
                if dark {
                    rgba(148, 176, 255, (72.0 * alpha) as u8)
                } else {
                    rgba(255, 226, 208, (120.0 * alpha) as u8)
                },
            ),
        );
    }

    // 4. 双层液态玻璃倒角
    painter.rect_stroke(
        rect.shrink(1.0),
        CornerRadius::same(r.saturating_sub(1).max(2)),
        Stroke::new(
            1.1_f32,
            rgba(
                255,
                255,
                255,
                ((if dark { 52.0 } else { 232.0 }) * alpha) as u8,
            ),
        ),
        egui::StrokeKind::Inside,
    );
    painter.rect_stroke(
        rect,
        CornerRadius::same(r),
        Stroke::new(
            1.0_f32,
            if dark {
                rgba(0, 0, 0, (110.0 * alpha) as u8)
            } else {
                rgba(15, 23, 42, (36.0 * alpha) as u8)
            },
        ),
        egui::StrokeKind::Inside,
    );
}

// ───────────────────────── 收起态极简胶囊 ─────────────────────────

struct CompactEvent {
    clicked: bool,
    drag_started: bool,
    dragged: bool,
    drag_stopped: bool,
}

/// 展开弹出 / 收起缩回的时长（仿 macOS 控制中心、聚焦搜索的弹出；用户要求，2026-12-16）。
const POP_IN: Duration = Duration::from_millis(220);
const POP_OUT: Duration = Duration::from_millis(160);

/// 弹出动画：返回（缩放, 不透明度）。展开从 92% 透明放大到 100%（ease-out 先快后慢），
/// 收起从 100% 缩到 96% 并淡出（ease-in 先慢后快）。窗口尺寸不动，只做绘制变换，开销极小。
fn pop(t: f32, expanding: bool) -> (f32, f32) {
    let t = t.clamp(0.0, 1.0);
    if expanding {
        let e = 1.0 - (1.0 - t).powi(3);
        (0.92 + 0.08 * e, e)
    } else {
        let e = t * t;
        (1.0 - 0.04 * e, 1.0 - e)
    }
}

/// 收起胶囊上直接显示的外设电量（用户要求，2026-12-16）：只取有读数的，低电量在前，最多 3 个。
fn compact_peripherals(items: &[CapsulePeripheral]) -> Vec<(PeripheralKind, u8)> {
    let mut shown: Vec<(PeripheralKind, u8, &str)> = items
        .iter()
        .filter(|p| !p.wired)
        .filter_map(|p| {
            p.percent
                .map(|pct| (kind_of(&p.name), pct, p.name.as_str()))
        })
        .collect();
    shown.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.2.cmp(b.2)));
    shown.into_iter().take(3).map(|(k, p, _)| (k, p)).collect()
}

/// 外设环形徽章占的宽度：每个环 22 + 间距 6，有环时再加一条分隔线（约 13）。
fn compact_extra_width(count: usize) -> f64 {
    if count == 0 {
        0.0
    } else {
        count as f64 * (f64::from(COMPACT_RING_SIZE) + 6.0) + 13.0
    }
}

fn compact_width_for(snap: &CapsuleSnapshot, has_transfer: bool) -> f64 {
    let base = if snap.phase == ConnectionPhase::Connected && !snap.locked {
        if snap.active_device_battery.is_some() {
            258.0
        } else if has_transfer {
            234.0
        } else {
            212.0
        }
    } else {
        186.0
    };
    let base = base + compact_extra_width(compact_peripherals(&snap.peripherals).len());
    if NATIVE_BLUR { base } else { base + 20.0 }
}

/// 竖排胶囊内容总高度（不含 Windows 20pt 外投影边距）。
fn compact_vertical_content_height(snap: &CapsuleSnapshot, has_transfer: bool) -> f64 {
    let (_, _, rtt) = status_accent(snap);
    let show_rtt = !snap.locked && snap.phase == ConnectionPhase::Connected && rtt.is_some();
    let mut h = 16.0; // 顶部状态环
    if snap.locked {
        h += 6.0 + 13.0;
    } else if show_rtt {
        h += 5.0 + 13.0;
    }
    if snap.active_device_battery.is_some() {
        h += 7.0 + 22.0;
    }
    let p_count = compact_peripherals(&snap.peripherals).len();
    if p_count > 0 {
        h += 11.0 + p_count as f64 * (f64::from(COMPACT_RING_SIZE) + 6.0) - 6.0;
    }
    if has_transfer {
        h += 11.0 + 16.0;
    }
    h
}

fn compact_height_for(snap: &CapsuleSnapshot, has_transfer: bool) -> f64 {
    let pill_h = (22.0 + compact_vertical_content_height(snap, has_transfer)).max(52.0);
    if NATIVE_BLUR { pill_h } else { pill_h + 20.0 }
}

fn compact_size_for(edge: CapsuleEdge, snap: &CapsuleSnapshot, has_transfer: bool) -> (f64, f64) {
    if edge.is_vertical() {
        (COMPACT_VERT_WIN_W, compact_height_for(snap, has_transfer))
    } else {
        (compact_width_for(snap, has_transfer), COMPACT_WIN.1)
    }
}

/// 停靠屏幕左右侧时的竖排收起胶囊：状态环 + 锁/延迟 + 当前设备电量 + 外设环形徽章 + 传输环纵向排列。
fn draw_compact_pill_vertical(
    ui: &mut egui::Ui,
    screen: Rect,
    snap: &CapsuleSnapshot,
    transfer: Option<&ActiveTransferBrief>,
    alpha: f32,
) -> CompactEvent {
    let pill = if NATIVE_BLUR {
        screen
    } else {
        screen.shrink(10.0)
    };
    paint_frosted_shell(ui.painter(), pill, 19.0, alpha, true);

    let (accent, label, rtt) = status_accent(snap);
    let painter = ui.painter();
    let cx = pill.center().x;
    let raw_h = 22.0 + compact_vertical_content_height(snap, transfer.is_some()) as f32;
    let extra_top = ((pill.height() - raw_h) * 0.5).max(0.0);
    let mut y = pill.top() + 11.0 + extra_top;

    // 1. 顶部彩色环形状态指示器
    // F-1081：静态状态点（旧的不满一圈的环像「加载中」）。
    paint_status_dot(
        painter,
        Pos2::new(cx, y + 8.0),
        accent.gamma_multiply(alpha),
        snap.phase == ConnectionPhase::Connected,
    );
    y += 16.0;

    // 2. 锁定图标或连接延迟
    if snap.locked {
        y += 6.0;
        draw_lock_icon(
            painter,
            Pos2::new(cx, y + 6.0),
            ACCENT_AMBER.gamma_multiply(alpha),
            true,
        );
        y += 13.0;
    } else if snap.phase == ConnectionPhase::Connected
        && let Some(rtt_str) = &rtt
    {
        y += 5.0;
        painter.text(
            Pos2::new(cx, y + 6.5),
            egui::Align2::CENTER_CENTER,
            truncate_chars(rtt_str, 5),
            FontId::monospace(9.5),
            c_secondary().gamma_multiply(alpha),
        );
        y += 13.0;
    }

    // 3. 当前控制设备的电池图标 + 百分比
    if let Some((pct, charging)) = snap.active_device_battery {
        y += 7.0;
        let pct = pct.min(100);
        let col = if charging {
            if c_dark() {
                Color32::from_rgb(74, 222, 128)
            } else {
                ACCENT_GREEN
            }
        } else if pct <= 15 {
            ACCENT_RED
        } else if pct <= 25 {
            ACCENT_AMBER
        } else {
            c_secondary()
        };
        super::views::paint_battery_icon(
            painter,
            Rect::from_center_size(Pos2::new(cx, y + 4.6), Vec2::new(17.5, 9.2)),
            pct,
            charging,
            c_secondary(),
            c_dark(),
            alpha,
        );
        painter.text(
            Pos2::new(cx, y + 16.5),
            egui::Align2::CENTER_CENTER,
            format!("{pct}%"),
            FontId::monospace(9.2),
            col.gamma_multiply(alpha),
        );
        y += 22.0;
    }

    // 4. 外设环形微章（低电量在最上方）
    let peripherals = compact_peripherals(&snap.peripherals);
    if !peripherals.is_empty() {
        y += 5.0;
        painter.line_segment(
            [Pos2::new(cx - 9.0, y + 0.5), Pos2::new(cx + 9.0, y + 0.5)],
            Stroke::new(1.0_f32, c_hairline().gamma_multiply(alpha)),
        );
        y += 6.0;
        for (i, (kind, pct)) in peripherals.iter().enumerate() {
            paint_compact_peripheral_at(
                painter,
                Pos2::new(cx, y + COMPACT_RING_SIZE * 0.5),
                *kind,
                *pct,
                alpha,
            );
            y += COMPACT_RING_SIZE;
            if i + 1 < peripherals.len() {
                y += 6.0;
            }
        }
    }

    // 5. 文件传输进度环
    if let Some(tr) = transfer {
        y += 5.0;
        painter.line_segment(
            [Pos2::new(cx - 9.0, y + 0.5), Pos2::new(cx + 9.0, y + 0.5)],
            Stroke::new(1.0_f32, c_hairline().gamma_multiply(alpha)),
        );
        y += 6.0;
        paint_status_ring(
            painter,
            Pos2::new(cx, y + 8.0),
            6.5,
            tr.progress.max(0.1),
            ACCENT_PURPLE.gamma_multiply(alpha),
        );
    }

    let tip = match &rtt {
        Some(extra) => format!(
            "{label} · {extra}\n点击展开（{}）· 按住拖动可吸附四边或跨屏",
            snap.shortcut_label
        ),
        None => format!(
            "{label}\n点击展开（{}）· 按住拖动可吸附四边或跨屏",
            snap.shortcut_label
        ),
    };
    let resp = ui
        .interact(
            pill,
            ui.id().with("compact_capsule_hit_v"),
            Sense::click_and_drag(),
        )
        .on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    CompactEvent {
        clicked: resp.clicked(),
        drag_started: resp.drag_started(),
        dragged: resp.dragged(),
        drag_stopped: resp.drag_stopped(),
    }
}

fn draw_compact_pill(
    ui: &mut egui::Ui,
    screen: Rect,
    snap: &CapsuleSnapshot,
    transfer: Option<&ActiveTransferBrief>,
    alpha: f32,
) -> CompactEvent {
    let pill = if NATIVE_BLUR {
        screen
    } else {
        screen.shrink(10.0)
    };
    paint_frosted_shell(ui.painter(), pill, 16.0, alpha, true);

    let (accent, label, rtt) = status_accent(snap);

    // 左侧：BrimDeck 风格的彩色环形状态指示器
    let ring_center = Pos2::new(pill.left() + 18.0, pill.center().y);
    // F-1081：静态状态点（旧的不满一圈的环像「加载中」）。
    paint_status_dot(
        ui.painter(),
        ring_center,
        accent.gamma_multiply(alpha),
        snap.phase == ConnectionPhase::Connected,
    );

    // 中部设备名 + 右侧等宽延迟或传输环
    let right_pad = if transfer.is_some() { 34.0 } else { 14.0 };
    let content = Rect::from_min_max(
        Pos2::new(pill.left() + 32.0, pill.top()),
        Pos2::new(pill.right() - right_pad, pill.bottom()),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(truncate_chars(&label, 12))
                        .font(medium_font(12.5))
                        .color(c_primary().gamma_multiply(alpha)),
                )
                .truncate(),
            );
            let peripherals = compact_peripherals(&snap.peripherals);
            if rtt.is_some() || snap.active_device_battery.is_some() || !peripherals.is_empty() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    // 外设电量：从左到右按电量由低到高（低电量最先看到）。
                    for (kind, pct) in peripherals.iter().rev() {
                        draw_compact_peripheral(ui, *kind, *pct, alpha);
                    }
                    if !peripherals.is_empty() {
                        // 状态与外设之间的细分隔线（方案 A）。
                        let (r, _) = ui.allocate_exact_size(Vec2::new(1.0, 16.0), Sense::hover());
                        ui.painter().line_segment(
                            [r.center_top(), r.center_bottom()],
                            Stroke::new(1.0_f32, c_hairline().gamma_multiply(alpha)),
                        );
                    }
                    if let Some((pct, charging)) = snap.active_device_battery {
                        draw_capsule_battery(ui, pct, charging, alpha);
                    }
                    if let Some(rtt_str) = &rtt {
                        ui.label(
                            RichText::new(rtt_str)
                                .monospace()
                                .size(11.0)
                                .color(c_secondary().gamma_multiply(alpha)),
                        );
                    }
                });
            }
        });
    });

    if let Some(tr) = transfer {
        let tr_c = Pos2::new(pill.right() - 18.0, pill.center().y);
        paint_status_ring(
            ui.painter(),
            tr_c,
            6.5,
            tr.progress.max(0.1),
            ACCENT_PURPLE.gamma_multiply(alpha),
        );
    }

    let resp = ui
        .interact(
            pill,
            ui.id().with("compact_capsule_hit"),
            Sense::click_and_drag(),
        )
        .on_hover_text(format!(
            "点击展开（{}）· 按住拖动可吸附四边或跨屏",
            snap.shortcut_label
        ))
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    CompactEvent {
        clicked: resp.clicked(),
        drag_started: resp.drag_started(),
        dragged: resp.dragged(),
        drag_stopped: resp.drag_stopped(),
    }
}

// ───────────────────────── 微提示胶囊 ─────────────────────────

fn draw_toast_pill(
    ui: &mut egui::Ui,
    screen: Rect,
    toast: &CapsuleToast,
    now: Instant,
    alpha: f32,
) -> bool {
    let pill = if NATIVE_BLUR {
        screen
    } else {
        Rect::from_center_size(screen.center(), Vec2::new(364.0, 44.0))
    };
    paint_frosted_shell(ui.painter(), pill, 22.0, alpha, true);

    let cy = pill.center().y;
    let left_x = pill.left() + 18.0;
    let text_x = if let Some([r, g, b]) = toast.color_swatch {
        let sw = Rect::from_center_size(Pos2::new(left_x + 6.0, cy), Vec2::splat(16.0));
        ui.painter()
            .rect_filled(sw, 5.0, Color32::from_rgb(r, g, b));
        ui.painter().rect_stroke(
            sw,
            5.0,
            Stroke::new(1.0_f32, rgba(18, 24, 42, 42)),
            egui::StrokeKind::Inside,
        );
        left_x + 24.0
    } else {
        paint_status_ring(
            ui.painter(),
            Pos2::new(left_x + 5.0, cy),
            6.5,
            toast.remaining_ratio(now).max(0.08),
            toast.accent.gamma_multiply(alpha),
        );
        left_x + 20.0
    };

    let text_rect = Rect::from_min_max(
        Pos2::new(text_x, pill.top() + 4.0),
        Pos2::new(pill.right() - 18.0, pill.bottom() - 5.0),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(text_rect), |ui| {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(
                RichText::new(&toast.badge)
                    .font(medium_font(11.5))
                    .color(toast.accent.gamma_multiply(alpha)),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(truncate_chars(&toast.detail, 32))
                        .size(12.8)
                        .color(c_primary().gamma_multiply(alpha)),
                )
                .truncate(),
            );
        });
    });

    // 底部极细发光倒计时线
    let ratio = toast.remaining_ratio(now);
    let max_w = pill.width() - 48.0;
    if max_w * ratio > 1.0 {
        let y = pill.bottom() - 2.5;
        ui.painter().line_segment(
            [
                Pos2::new(pill.left() + 24.0, y),
                Pos2::new(pill.left() + 24.0 + max_w * ratio, y),
            ],
            Stroke::new(1.8_f32, toast.accent.gamma_multiply(0.75 * alpha)),
        );
    }

    ui.interact(pill, ui.id().with("toast_capsule_hit"), Sense::click())
        .on_hover_text(&toast.title)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

// ───────────────────────── 展开态黑曜石双栏岛 ─────────────────────────

fn install_capsule_style(ctx: &egui::Context, dark: bool) {
    let mut style = (*ctx.style()).clone();
    style.visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    style.visuals.override_text_color = Some(c_primary());
    style.visuals.panel_fill = Color32::TRANSPARENT;
    style.visuals.window_fill = if dark {
        rgba(22, 26, 38, 242)
    } else {
        rgba(250, 251, 255, 242)
    };
    style.visuals.window_stroke = Stroke::new(1.0_f32, c_hairline());
    style.visuals.extreme_bg_color = c_glass_chip(true);
    style.visuals.selection.bg_fill = rgba(79, 70, 229, 44);
    style.visuals.selection.stroke = Stroke::new(1.0_f32, c_blue());
    style.visuals.popup_shadow = egui::epaint::Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: rgba(15, 23, 42, if dark { 110 } else { 42 }),
    };
    ctx.set_style(style);
}

/// 预览自检用：把胶囊窗口帧缓冲读回并存为透明 PNG（仅设 `FESILENT_CAPSULE_CAPTURE_PATH` 时触发）。
fn capture_capsule_png(gl: &glow::Context, window: &Window, path: PathBuf) {
    let size = window.inner_size();
    let (w, h) = (size.width as usize, size.height as usize);
    if w == 0 || h == 0 {
        return;
    }
    let mut pixels = vec![0u8; w * h * 4];
    // SAFETY: 胶囊 GL 上下文当前处于绑定态且刚完成 paint；缓冲区精确容纳 w×h RGBA8。
    unsafe {
        gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
        gl.read_pixels(
            0,
            0,
            w as i32,
            h as i32,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelPackData::Slice(Some(&mut pixels)),
        );
    }
    let mut rows = Vec::with_capacity(w * h * 4);
    for y in (0..h).rev() {
        for px in pixels[y * w * 4..(y + 1) * w * 4].as_chunks::<4>().0 {
            let a = px[3];
            let un = |c: u8| -> u8 {
                if a == 0 {
                    0
                } else {
                    ((u16::from(c) * 255 + u16::from(a) / 2) / u16::from(a)).min(255) as u8
                }
            };
            rows.extend_from_slice(&[un(px[0]), un(px[1]), un(px[2]), a]);
        }
    }
    if let Ok(file) = std::fs::File::create(&path) {
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        if let Ok(mut writer) = encoder.write_header() {
            let _ = writer.write_image_data(&rows);
            tracing::info!(target: "mouseshare::ui", path = %path.display(), w, h, "已采集胶囊预览图");
        }
    }
}

/// 显示器在胶囊坐标系下的矩形，用于多屏拖动限位与落点判定。
#[derive(Debug, Clone, Copy)]
struct MonitorBounds {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    #[allow(dead_code)]
    scale: f64,
}

/// 找出包含 `(px, py)` 的显示器；若落在异形双屏缺口外，则取距离矩形最近的一块。
fn monitor_for_point(monitors: &[MonitorBounds], px: f64, py: f64) -> Option<usize> {
    if monitors.is_empty() {
        return None;
    }
    if let Some(idx) = monitors
        .iter()
        .position(|m| px >= m.x && px < m.x + m.w && py >= m.y && py < m.y + m.h)
    {
        return Some(idx);
    }
    monitors
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            let dist_sq = |m: &MonitorBounds| {
                let dx = (m.x - px).max(0.0).max(px - (m.x + m.w));
                let dy = (m.y - py).max(0.0).max(py - (m.y + m.h));
                dx * dx + dy * dy
            };
            dist_sq(a)
                .partial_cmp(&dist_sq(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(i, _)| i)
}

/// 多屏拖动时的窗口限位：允许跨过显示器接缝自由滑向副屏，只限制在全部显示器的
/// 水平外包范围内，纵向按光标当前所在显示器的高度限位，避免被主屏边界挡住或拖丢。
fn clamp_drag_across_monitors(
    monitors: &[MonitorBounds],
    raw_x: f64,
    raw_y: f64,
    w: f64,
    h: f64,
    cursor_x: f64,
    cursor_y: f64,
) -> (f64, f64) {
    if monitors.is_empty() {
        return (raw_x, raw_y);
    }
    let all_min_x = monitors.iter().map(|m| m.x).fold(f64::INFINITY, f64::min);
    let all_max_x = monitors
        .iter()
        .map(|m| m.x + m.w)
        .fold(f64::NEG_INFINITY, f64::max);
    let min_x = all_min_x + 6.0;
    let max_x = (all_max_x - w - 6.0).max(min_x);

    let (min_y, max_y) = if let Some(idx) = monitor_for_point(monitors, cursor_x, cursor_y) {
        let cur = monitors[idx];
        let top = cur.y + 6.0;
        let bottom = (cur.y + cur.h - h - 6.0).max(top);
        (top, bottom)
    } else {
        let all_min_y = monitors.iter().map(|m| m.y).fold(f64::INFINITY, f64::min);
        let all_max_y = monitors
            .iter()
            .map(|m| m.y + m.h)
            .fold(f64::NEG_INFINITY, f64::max);
        let top = all_min_y + 6.0;
        let bottom = (all_max_y - h - 6.0).max(top);
        (top, bottom)
    };
    (raw_x.clamp(min_x, max_x), raw_y.clamp(min_y, max_y))
}

/// 纯函数：根据释放点在目标显示器内的位置，吸附到最近的屏幕四边（顶/底/左/右）。
fn snap_edge_for_drop(mb: MonitorBounds, drop_x: f64, drop_y: f64) -> CapsuleEdge {
    let d_top = (drop_y - mb.y).max(0.0);
    let d_bottom = (mb.y + mb.h - drop_y).max(0.0);
    let d_left = (drop_x - mb.x).max(0.0);
    let d_right = (mb.x + mb.w - drop_x).max(0.0);
    let min_v = d_top.min(d_bottom);
    let min_h = d_left.min(d_right);
    if min_h < min_v {
        if d_left <= d_right {
            CapsuleEdge::Left
        } else {
            CapsuleEdge::Right
        }
    } else if d_top <= d_bottom {
        CapsuleEdge::Top
    } else {
        CapsuleEdge::Bottom
    }
}

/// 窗口该在 `want`，实际在 `at`：差得多了才算离位，取整的误差不算。
fn out_of_place(want: (f64, f64), at: (f64, f64)) -> bool {
    (want.0 - at.0).abs() > 2.0 || (want.1 - at.1).abs() > 2.0
}

/// 纯函数：计算胶囊按指定停靠边与锚点比例在目标显示器上的窗口位置与尺寸。
/// 顶/底停靠时 `anchor_x` 为水平比例；左/右停靠时为垂直比例。
#[allow(clippy::too_many_arguments)]
fn place_capsule_anchored(
    monitor_pos: (f64, f64),
    monitor_size: (f64, f64),
    scale: f64,
    logical_size: (f64, f64),
    edge: CapsuleEdge,
    anchor_x: f32,
    top_margin: f64,
    bottom_margin: f64,
    physical_coords: bool,
) -> (f64, f64, f64, f64) {
    let scale = scale.max(0.5);
    let ratio = f64::from(anchor_x.clamp(0.05, 0.95));
    if physical_coords {
        let w = (logical_size.0 * scale).round();
        let h = (logical_size.1 * scale).round();
        let pad = (SIDE_MARGIN * scale).round();
        let top = (top_margin * scale).round();
        let bottom = (bottom_margin * scale).round();
        match edge {
            CapsuleEdge::Top | CapsuleEdge::Bottom => {
                let span = (monitor_size.0 - w - pad * 2.0).max(0.0);
                let x = monitor_pos.0 + pad + (span * ratio).round();
                let y = if edge == CapsuleEdge::Top {
                    monitor_pos.1 + top
                } else {
                    monitor_pos.1 + monitor_size.1 - h - bottom
                };
                (x, y, w, h)
            }
            CapsuleEdge::Left | CapsuleEdge::Right => {
                let x = if edge == CapsuleEdge::Left {
                    monitor_pos.0 + pad
                } else {
                    monitor_pos.0 + monitor_size.0 - w - pad
                };
                let span = (monitor_size.1 - h - top - bottom).max(0.0);
                let y = monitor_pos.1 + top + (span * ratio).round();
                (x, y, w, h)
            }
        }
    } else {
        let mw = monitor_size.0 / scale;
        let mh = monitor_size.1 / scale;
        let mx = monitor_pos.0 / scale;
        let my = monitor_pos.1 / scale;
        let w = logical_size.0;
        let h = logical_size.1;
        let pad = SIDE_MARGIN;
        match edge {
            CapsuleEdge::Top | CapsuleEdge::Bottom => {
                let span = (mw - w - pad * 2.0).max(0.0);
                let x = mx + pad + (span * ratio).round();
                let y = if edge == CapsuleEdge::Top {
                    my + top_margin
                } else {
                    my + mh - h - bottom_margin
                };
                (x, y, w, h)
            }
            CapsuleEdge::Left | CapsuleEdge::Right => {
                let x = if edge == CapsuleEdge::Left {
                    mx + pad
                } else {
                    mx + mw - w - pad
                };
                let span = (mh - h - top_margin - bottom_margin).max(0.0);
                let y = my + top_margin + (span * ratio).round();
                (x, y, w, h)
            }
        }
    }
}

fn set_capsule_appearance_dark_native(window: &Window, dark: bool) {
    #[cfg(target_os = "macos")]
    {
        use winit::raw_window_handle::RawWindowHandle;
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::AppKit(appkit) = handle.as_raw()
        {
            ms_platform_macos::window::set_window_appearance_dark(appkit.ns_view.as_ptr(), dark);
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, dark);
    }
}

/// 整个胶囊窗口的透明度（macOS：连原生毛玻璃与阴影一起淡入淡出，由系统合成，几乎不耗性能）。
fn set_capsule_alpha_native(window: &Window, alpha: f64) {
    #[cfg(target_os = "macos")]
    {
        use winit::raw_window_handle::RawWindowHandle;
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::AppKit(appkit) = handle.as_raw()
        {
            ms_platform_macos::window::set_window_alpha(appkit.ns_view.as_ptr(), alpha);
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, alpha);
    }
}

fn set_capsule_corner_radius_native(window: &Window, radius: f64) {
    #[cfg(target_os = "macos")]
    {
        use winit::raw_window_handle::RawWindowHandle;
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::AppKit(appkit) = handle.as_raw()
        {
            ms_platform_macos::window::set_capsule_corner_radius(appkit.ns_view.as_ptr(), radius);
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, radius);
    }
}

fn show_capsule_no_focus_native(window: &Window) {
    #[cfg(target_os = "macos")]
    {
        use winit::raw_window_handle::RawWindowHandle;
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::AppKit(appkit) = handle.as_raw()
        {
            ms_platform_macos::window::order_front_without_focus(appkit.ns_view.as_ptr());
            return;
        }
        window.set_visible(true);
    }
    #[cfg(target_os = "windows")]
    {
        use winit::raw_window_handle::RawWindowHandle;
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::Win32(win32) = handle.as_raw()
        {
            let hwnd = win32.hwnd.get();
            ms_platform_windows::window::set_capsule_activatable(hwnd, false);
            ms_platform_windows::window::show_overlay(hwnd);
            return;
        }
        window.set_visible(true);
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        window.set_visible(true);
    }
}

fn focus_capsule_native(window: &Window) {
    #[cfg(target_os = "macos")]
    {
        use winit::raw_window_handle::RawWindowHandle;
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::AppKit(appkit) = handle.as_raw()
        {
            ms_platform_macos::window::focus_capsule(appkit.ns_view.as_ptr());
            return;
        }
        window.set_visible(true);
        window.focus_window();
    }
    #[cfg(target_os = "windows")]
    {
        use winit::raw_window_handle::RawWindowHandle;
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::Win32(win32) = handle.as_raw()
        {
            ms_platform_windows::window::focus_capsule(win32.hwnd.get());
            return;
        }
        window.set_visible(true);
        window.focus_window();
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        window.set_visible(true);
        window.focus_window();
    }
}

fn capture_previous_foreground_native() {
    #[cfg(target_os = "macos")]
    {
        ms_platform_macos::window::capture_previous_app();
    }
    #[cfg(target_os = "windows")]
    {
        ms_platform_windows::window::capture_previous_foreground();
    }
}

fn restore_previous_foreground_native(window: &Window) {
    #[cfg(target_os = "macos")]
    {
        let _ = window;
        ms_platform_macos::window::restore_previous_app();
    }
    #[cfg(target_os = "windows")]
    {
        use winit::raw_window_handle::RawWindowHandle;
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::Win32(win32) = handle.as_raw()
        {
            ms_platform_windows::window::restore_previous_foreground(win32.hwnd.get());
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = window;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 弹出动画_展开放大淡入_收起缩小淡出() {
        // 展开：从 92% 透明开始，先快后慢放大到 100% 不透明。
        let (s0, a0) = pop(0.0, true);
        assert!((s0 - 0.92).abs() < 1e-4 && a0 == 0.0);
        let (s1, a1) = pop(1.0, true);
        assert!((s1 - 1.0).abs() < 1e-4 && (a1 - 1.0).abs() < 1e-4);
        let (s_mid, a_mid) = pop(0.5, true);
        assert!(s_mid > 0.98, "ease-out：过半时已接近完成，{s_mid}");
        assert!(a_mid > 0.85);
        // 收起：从 100% 缩到 96% 并淡出，先慢后快。
        let (c0, b0) = pop(0.0, false);
        assert!((c0 - 1.0).abs() < 1e-4 && (b0 - 1.0).abs() < 1e-4);
        let (c1, b1) = pop(1.0, false);
        assert!((c1 - 0.96).abs() < 1e-4 && b1 == 0.0);
        // 超出范围按两端处理。
        assert_eq!(pop(2.0, true), pop(1.0, true));
        assert_eq!(pop(-1.0, false), pop(0.0, false));
    }

    #[test]
    fn 弹出时长_展开略长于收起() {
        assert!(POP_IN > POP_OUT);
        assert!(POP_IN.as_millis() <= 260 && POP_OUT.as_millis() >= 120);
    }

    fn periph(name: &str, percent: Option<u8>, wired: bool) -> CapsulePeripheral {
        CapsulePeripheral {
            name: name.into(),
            percent,
            estimated: false,
            wired,
            from_peer: false,
            stale: false,
        }
    }

    #[test]
    fn 收起胶囊上显示外设电量_最多三个_低电量在前() {
        let items = vec![
            periph("MX Keys Keyboard", Some(64), false),
            periph("G316", None, true),
            periph("MX Master 3S Mouse", Some(15), false),
            periph("AirPods Pro", Some(80), false),
            periph("耳机", None, false),
            periph("Xbox Controller", Some(40), false),
        ];
        let shown = compact_peripherals(&items);
        // 只显示有电量读数的；按电量从低到高，最多 3 个。
        assert_eq!(
            shown,
            vec![
                (PeripheralKind::Mouse, 15),
                (PeripheralKind::Gamepad, 40),
                (PeripheralKind::Keyboard, 64),
            ]
        );
        assert!(compact_peripherals(&[]).is_empty());
        // 每个电量标记让胶囊变宽，宽度随数量增加。
        assert!(compact_extra_width(3) > compact_extra_width(1));
        assert_eq!(compact_extra_width(0), 0.0);
    }

    #[test]
    fn 锁着时胶囊只写短标签() {
        assert_eq!(lock_label(Some(&Cause::Phone)), "手机远程中");
        let rule = Cause::Rule("「Keynote」全屏中，已自动锁在本机".into());
        assert_eq!(lock_label(Some(&rule)), "已锁在本机");
        assert_eq!(lock_label(None), "已锁在本机");
    }

    #[test]
    fn 环形徽章_低电量橙色高亮_其余绿色() {
        assert_eq!(battery_ring_color(LOW_BATTERY), battery_ring_color(0));
        assert_ne!(
            battery_ring_color(LOW_BATTERY),
            battery_ring_color(LOW_BATTERY + 1)
        );
        assert_eq!(battery_ring_color(LOW_BATTERY + 1), battery_ring_color(100));
        // 一个环 22 + 间距 6，加一次分隔线 13。
        assert_eq!(compact_extra_width(1), 41.0);
        assert_eq!(compact_extra_width(3), 97.0);
    }

    #[test]
    fn 多屏拖动可自由跨入左侧负坐标竖屏副屏() {
        let monitors = [
            MonitorBounds {
                x: 0.0,
                y: 0.0,
                w: 2880.0,
                h: 1800.0,
                scale: 2.0,
            },
            MonitorBounds {
                x: -1600.0,
                y: -965.0,
                w: 1600.0,
                h: 2560.0,
                scale: 1.0,
            },
        ];
        // 光标进入左侧竖屏副屏（负坐标）
        assert_eq!(monitor_for_point(&monitors, -800.0, -200.0), Some(1));
        assert_eq!(monitor_for_point(&monitors, 1200.0, 500.0), Some(0));
        // 拖动窗口横坐标应允许进入 -1600..0，不再被钳在主屏 x>=6
        let (nx, ny) =
            clamp_drag_across_monitors(&monitors, -900.0, -500.0, 300.0, 52.0, -800.0, -500.0);
        assert!((nx - (-900.0)).abs() < 1e-6);
        assert!((ny - (-500.0)).abs() < 1e-6);
        // 超出副屏左边界时才钳在副屏左内侧
        let (clamped_x, _) =
            clamp_drag_across_monitors(&monitors, -2000.0, 100.0, 300.0, 52.0, -1590.0, 100.0);
        assert!((clamped_x - (-1594.0)).abs() < 1e-6);
    }

    #[test]
    fn 拖拽释放吸附四边与左右侧竖排定位正确() {
        let primary = MonitorBounds {
            x: 0.0,
            y: 0.0,
            w: 2880.0,
            h: 1800.0,
            scale: 2.0,
        };
        assert_eq!(snap_edge_for_drop(primary, 1440.0, 80.0), CapsuleEdge::Top);
        assert_eq!(
            snap_edge_for_drop(primary, 1440.0, 1720.0),
            CapsuleEdge::Bottom
        );
        assert_eq!(snap_edge_for_drop(primary, 100.0, 900.0), CapsuleEdge::Left);
        assert_eq!(
            snap_edge_for_drop(primary, 2780.0, 900.0),
            CapsuleEdge::Right
        );

        // 左侧停靠（物理像素 2.0x）：贴近左侧 8pt=16px，纵向按 0.5 居中
        let (lx, ly, lw, lh) = place_capsule_anchored(
            (0.0, 0.0),
            (2880.0, 1800.0),
            2.0,
            (58.0, 140.0),
            CapsuleEdge::Left,
            0.5,
            8.0,
            52.0,
            true,
        );
        assert_eq!((lx, lw, lh), (16.0, 116.0, 280.0));
        // top=16, bottom=104, span=1800-280-16-104=1400, y=16+700=716
        assert_eq!(ly, 716.0);

        // 右侧停靠（逻辑点 1.0x，负坐标左侧副屏）
        let (rx, ry, rw, rh) = place_capsule_anchored(
            (-1600.0, -965.0),
            (1600.0, 2560.0),
            1.0,
            (38.0, 120.0),
            CapsuleEdge::Right,
            0.5,
            8.0,
            52.0,
            false,
        );
        assert_eq!((rx, rw, rh), (-1600.0 + 1600.0 - 38.0 - 8.0, 38.0, 120.0));
        assert_eq!(ry, -965.0 + 8.0 + ((2560.0 - 120.0 - 60.0) * 0.5));
    }

    /// 数字是 2026-12-24 在虚拟屏上实测的（F-1099）：胶囊停在 2560×1440 的屏顶部，改成 1280×720 后被
    /// 系统挪到屏幕上沿之外，改回来又落到了主屏上。
    #[test]
    fn 屏幕改了分辨率_胶囊算离位() {
        let want = |left: f64, w: f64, h: f64| {
            let (x, y, ..) = place_capsule_anchored(
                (left, 0.0),
                (w, h),
                1.0,
                (355.0, 32.0),
                CapsuleEdge::Top,
                0.5,
                28.0,
                14.0,
                false,
            );
            (x, y)
        };
        let big = want(-2560.0, 2560.0, 1440.0);
        assert!(!out_of_place(big, (-1457.0, 28.0)), "没人动过");
        assert!(!out_of_place(big, (-1456.0, 28.0)), "取整差一点不算");
        let small = want(-1280.0, 1280.0, 720.0);
        assert!(out_of_place(small, (-1280.0, -692.0)), "改小之后");
        assert!(out_of_place(big, (960.0, 1804.0)), "改回来之后");
    }

    #[test]
    fn 顶部与底部居中摆放兼容逻辑点与物理像素() {
        let (x, y, w, h) = place_capsule_anchored(
            (0.0, 0.0),
            (2880.0, 1800.0),
            2.0,
            (248.0, 50.0),
            CapsuleEdge::Top,
            0.5,
            28.0,
            14.0,
            false,
        );
        assert_eq!((x, y, w, h), (596.0, 28.0, 248.0, 50.0));

        let (x, y, w, h) = place_capsule_anchored(
            (0.0, 0.0),
            (2560.0, 1440.0),
            1.5,
            (248.0, 50.0),
            CapsuleEdge::Bottom,
            0.5,
            8.0,
            52.0,
            true,
        );
        assert_eq!((x, y, w, h), (1094.0, 1287.0, 372.0, 75.0));
    }

    #[test]
    fn 阻尼弹簧在有限步内收敛() {
        let mut s = Spring::new(0.0);
        let mut moving = true;
        for _ in 0..120 {
            moving = s.step(1.0, 18.0, 0.80, 0.016);
            if !moving {
                break;
            }
        }
        assert!(!moving);
        assert!((s.x - 1.0).abs() < 1e-3);
    }

    #[test]
    fn 微提示倒计时与过期边界正确() {
        let start = Instant::now();
        let toast = CapsuleToast {
            badge: "来自另一台".into(),
            title: "收到".into(),
            detail: "hello".into(),
            accent: ACCENT_PURPLE,
            color_swatch: None,
            created_at: start,
            duration: Duration::from_secs(2),
        };
        assert!(!toast.expired(start + Duration::from_secs(1)));
        assert!(toast.remaining_ratio(start + Duration::from_secs(1)) > 0.4);
        assert!(toast.expired(start + Duration::from_secs(2)));
        assert_eq!(toast.remaining_ratio(start + Duration::from_secs(3)), 0.0);
    }
}
