//! 顶部黑曜石灵动岛状态胶囊与快控面板（Phase 2：高频交互革命）。
//!
//! 借鉴 BrimDeck 灵动岛的横宽比例与极简克制美学，融合 Fesilent Mouse 的双机协同场景：
//! - **深邃黑曜石玻璃壳**：`#08090D` 高质感暗色半透底 + 1px 极细镜面内高光 + 柔光投影，
//!   在浅色与深色壁纸上均具备极佳对比度，贴合屏幕顶边与刘海区域。
//! - **收起态（Compact）**：极简全圆角胶囊，彩色双环连接指示 + 设备名/延迟 + 迷你传输环。
//! - **微提示态（Toast）**：跨机复制、传输完成、临时锁定时顺滑展开 2.8 秒，附色块或发光点与倒计时细线。
//! - **展开态（Expanded）**：`656 × 344` 横宽双栏布局（左 62% 跨机剪贴板、右 38% 设备快切与传输），
//!   零嵌套卡片边框、手绘矢量线框图标、悬停浮现行内操作、键盘全导航（↑/↓/Tab/Enter/Esc）。

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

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

use crate::cliphist::{self, Entry, Kind, SemanticKind};
use crate::config::{CapsuleEdge, CapsuleMode, ClipClickAction};
use crate::status::ConnectionPhase;
use crate::transfers::{self, Dir, Phase};

use super::crossing_overlay::{
    GlWindow, create_capsule_gl_window, hide_native, log_gl_renderer, platform_cursor,
};
use super::install_cjk_font;

/// Windows 上 `set_outer_position` / `request_inner_size` 使用物理像素；macOS 使用逻辑点。
const PHYSICAL_COORDS: bool = cfg!(target_os = "windows");

/// 窗口顶部/底部安全边距（逻辑点）：macOS 避开菜单栏/程序坞，Windows 避开任务栏。
const TOP_MARGIN: f64 = if cfg!(target_os = "macos") { 28.0 } else { 8.0 };
const BOTTOM_MARGIN: f64 = if cfg!(target_os = "macos") {
    14.0
} else {
    52.0
};
/// 触碰边界唤出轮询间隔（轻量，仅检查光标位置，零 GL 开销）。
const EDGE_PEEK_POLL: Duration = Duration::from_millis(120);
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
                "来自对端".into()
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
    #[cfg(windows)]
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
    #[cfg(windows)]
    pub stale: bool,
}

/// 供胶囊绘制的只读运行时快照。
pub(super) struct CapsuleSnapshot {
    pub dark: bool,
    pub mode: CapsuleMode,
    pub edge: CapsuleEdge,
    pub anchor_x: f32,
    pub click_action: ClipClickAction,
    pub shortcut_label: String,
    pub running: bool,
    pub phase: ConnectionPhase,
    pub control_state: ControlState,
    pub locked: bool,
    pub auto_lock_reason: Option<String>,
    pub rtt_ms: Option<u32>,
    #[cfg(windows)]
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
    #[cfg(windows)]
    pub local_read: Option<Instant>,
    pub keep_awake: bool,
    pub physical_align: bool,
}

/// 胶囊面板回传给 App 执行的动作。
#[derive(Debug, Clone, PartialEq)]
pub(super) enum CapsuleAction {
    None,
    ToggleLock,
    ToggleRunning,
    SelectDevice(String),
    OpenWorkspace,
    OpenAlignCard,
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
    #[cfg(windows)]
    SendBatch(Vec<std::path::PathBuf>),
    #[cfg(not(windows))]
    SendAllShelf,
    MoveAnchor {
        edge: CapsuleEdge,
        anchor_x: f32,
    },
    SetMode(CapsuleMode),
    RefreshDisplays,
    #[cfg(windows)]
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeckTab {
    Clipboard,
    Screen,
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
    edge: CapsuleEdge,
    anchor_x: f32,
    drag_origin: Option<(f64, f64, f64, f64)>,
    edge_peek_grace: Option<Instant>,
    edge_dwell_since: Option<Instant>,
    compact_width: f64,
    deck_tab: DeckTab,
    expanded_display_id: Option<String>,
    pending_input_confirm: Option<(String, u16, Instant)>,
    expand_spring: Spring,
    appear_spring: Spring,
    last_frame: Instant,
    next_wake: Option<Instant>,
    redraw_pending: bool,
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
            edge: CapsuleEdge::Top,
            anchor_x: 0.5,
            drag_origin: None,
            edge_peek_grace: None,
            edge_dwell_since: None,
            compact_width: COMPACT_WIN.0,
            deck_tab: DeckTab::Clipboard,
            expanded_display_id: None,
            pending_input_confirm: None,
            expand_spring: Spring::new(0.0),
            appear_spring: Spring::new(0.0),
            last_frame: now,
            next_wake: None,
            redraw_pending: false,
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

    /// 预览模式专用初始化（`FESILENT_UI_PREVIEW_CAPSULE=expanded|screen|toast|compact`）。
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
            "toast" => {
                self.preview_locked = true;
                self.show_toast(
                    CapsuleToast::info(
                        "来自对端",
                        "收到对端剪贴板",
                        "https://github.com/id399-dzx/fesilent-mouse",
                        ACCENT_PURPLE,
                    ),
                    CapsuleMode::AlwaysVisible,
                );
            }
            "compact" => {
                self.preview_locked = false;
                self.sync_mode(CapsuleMode::AlwaysVisible);
            }
            _ => {}
        }
    }

    pub(super) fn sync_anchor(&mut self, edge: CapsuleEdge, anchor_x: f32) {
        let clamped = anchor_x.clamp(0.05, 0.95);
        let changed = self.edge != edge || (self.anchor_x - clamped).abs() > 0.002;
        self.edge = edge;
        self.anchor_x = clamped;
        if changed && self.visible && self.drag_origin.is_none() {
            let size = match self.stage {
                Stage::Hidden => return,
                Stage::Compact => COMPACT_WIN,
                Stage::Toast => TOAST_WIN,
                Stage::Expanded => EXPANDED_WIN,
            };
            self.place_anchored(size);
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
    #[cfg(windows)]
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
        self.hover_enter_at = None;
        self.hover_leave_at = None;
        self.selected_idx = 0;
        self.focus_search_once = grab_focus && self.search_open;
        capture_previous_foreground_native();
        self.enter_stage(Stage::Expanded, grab_focus);
    }

    fn collapse(&mut self, mode: CapsuleMode, restore_focus: bool) {
        #[cfg(windows)]
        super::windows_ui::cancel_clear(&self.egui_glow.egui_ctx);
        self.hover_enter_at = None;
        self.hover_leave_at = None;
        self.adding_phrase = false;
        self.editing_note = None;
        self.search_open = false;
        self.search_query.clear();
        let was_focused = self.focused;
        self.focused = false;
        match mode {
            CapsuleMode::AlwaysVisible => self.enter_stage(Stage::Compact, false),
            CapsuleMode::EdgePeek | CapsuleMode::EventOnly | CapsuleMode::Off => {
                self.collapse_to_hidden(false);
            }
        }
        if restore_focus || was_focused {
            restore_previous_foreground_native(&self.window);
        }
    }

    fn collapse_to_hidden(&mut self, restore_focus: bool) {
        self.stage = Stage::Hidden;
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
            Stage::Compact => ((self.compact_width, COMPACT_WIN.1), 16.0),
            Stage::Toast => (TOAST_WIN, 22.0),
            Stage::Expanded => (EXPANDED_WIN, 22.0),
        };
        if was_hidden {
            self.appear_spring = Spring::new(0.0);
        }
        self.place_anchored(target_size);
        set_capsule_corner_radius_native(&self.window, corner_radius);
        self.visible = true;
        if focus {
            focus_capsule_native(&self.window);
            self.focused = true;
        } else {
            show_capsule_no_focus_native(&self.window);
        }
        self.request_frame();
    }

    fn place_anchored(&mut self, size: (f64, f64)) {
        let monitor = self
            .window
            .primary_monitor()
            .or_else(|| self.window.current_monitor())
            .or_else(|| self.window.available_monitors().next());
        let Some(monitor) = monitor else {
            return;
        };
        let scale = monitor.scale_factor();
        let mpos = monitor.position();
        let msize = monitor.size();
        let (x, y, w, h) = place_capsule_anchored(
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
        let monitor = self
            .window
            .primary_monitor()
            .or_else(|| self.window.current_monitor())
            .or_else(|| self.window.available_monitors().next());
        let (nx, ny) = if let Some(monitor) = monitor {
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
            let min_x = mx + 6.0;
            let max_x = (mx + mw - w - 6.0).max(min_x);
            let min_y = my + 6.0;
            let max_y = (my + mh - h - 6.0).max(min_y);
            (
                (wx + (cx - sx)).clamp(min_x, max_x),
                (wy + (cy - sy)).clamp(min_y, max_y),
            )
        } else {
            (wx + (cx - sx), wy + (cy - sy))
        };
        if PHYSICAL_COORDS {
            self.window
                .set_outer_position(winit::dpi::PhysicalPosition::new(nx, ny));
        } else {
            self.window
                .set_outer_position(winit::dpi::LogicalPosition::new(nx, ny));
        }
        self.placed_pos = Some((nx, ny));
    }

    fn finish_drag(&mut self) -> Option<(CapsuleEdge, f32)> {
        self.drag_origin.take()?;
        let (wx, wy) = self.placed_pos?;
        let (w, h) = self.placed_size?;
        let monitor = self
            .window
            .primary_monitor()
            .or_else(|| self.window.current_monitor())
            .or_else(|| self.window.available_monitors().next())?;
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
        let edge = if (wy + h * 0.5) > (my + mh * 0.5) {
            CapsuleEdge::Bottom
        } else {
            CapsuleEdge::Top
        };
        let span = (mw - w).max(1.0);
        let anchor_x = (((wx - mx) / span) as f32).clamp(0.05, 0.95);
        self.edge = edge;
        self.anchor_x = anchor_x;
        let logical = match self.stage {
            Stage::Compact => (self.compact_width, COMPACT_WIN.1),
            Stage::Toast => TOAST_WIN,
            Stage::Expanded => EXPANDED_WIN,
            Stage::Hidden => return Some((edge, anchor_x)),
        };
        self.place_anchored(logical);
        Some((edge, anchor_x))
    }

    fn cursor_touches_edge_peek(&self, same_edge_as_peer: bool) -> bool {
        let Some((cx, cy)) = platform_cursor() else {
            return false;
        };
        let monitor = self
            .window
            .primary_monitor()
            .or_else(|| self.window.current_monitor())
            .or_else(|| self.window.available_monitors().next());
        let Some(monitor) = monitor else {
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
        let on_edge = match self.edge {
            CapsuleEdge::Top => cy >= my - 1.0 && cy <= my + edge_tol,
            CapsuleEdge::Bottom => cy <= my + mh + 1.0 && cy >= my + mh - edge_tol,
        };
        if !on_edge {
            return false;
        }
        let target_cx = mx + mw * f64::from(self.anchor_x.clamp(0.05, 0.95));
        let half_logical = if same_edge_as_peer { 90.0 } else { 200.0 };
        let half_band = if PHYSICAL_COORDS {
            half_logical * scale
        } else {
            half_logical
        };
        (cx - target_cx).abs() <= half_band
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
                let should_auto_close = (self.stage == Stage::Expanded
                    && !self.adding_phrase
                    && self.editing_note.is_none()
                    && self.search_query.is_empty())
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
                            "中转架",
                            "已暂存到零拷贝文件中转架",
                            format!("{name} · 已暂存引用"),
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
                if self.stage == Stage::Expanded
                    && !self.adding_phrase
                    && self.editing_note.is_none()
                    && self.search_query.is_empty()
                {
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
        self.window.request_redraw();
    }

    pub(super) fn draw(&mut self, snap: &CapsuleSnapshot, make_current: bool) -> CapsuleAction {
        self.redraw_pending = false;
        if !self.visible || self.stage == Stage::Hidden {
            self.next_wake = None;
            return CapsuleAction::None;
        }
        if make_current && self.gl_context.make_current(&self.gl_surface).is_err() {
            return CapsuleAction::None;
        }
        self.sync_anchor(snap.edge, snap.anchor_x);
        CAPSULE_DARK.store(snap.dark, std::sync::atomic::Ordering::Relaxed);
        if self.applied_dark != Some(snap.dark) {
            self.applied_dark = Some(snap.dark);
            set_capsule_appearance_dark_native(&self.window, snap.dark);
            install_capsule_style(&self.egui_glow.egui_ctx, snap.dark);
        }

        let now = Instant::now();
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
        let toast_clone = self.toast.clone();

        let mut action = CapsuleAction::None;
        let mut request_expand = false;
        let mut request_collapse = false;
        let mut request_focus = false;
        let mut drag_started = false;
        let mut drag_active = false;
        let mut drag_stopped = false;

        let clips = if stage == Stage::Expanded {
            cliphist::snapshot()
        } else {
            Vec::new()
        };
        let active_transfer = active_transfer_summary();
        let desired_compact_w = compact_width_for(snap, active_transfer.is_some());
        if (self.compact_width - desired_compact_w).abs() > 1.0 {
            self.compact_width = desired_compact_w;
            if self.stage == Stage::Compact && self.drag_origin.is_none() {
                self.place_anchored((self.compact_width, COMPACT_WIN.1));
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
                .show(ctx, |ui| match stage {
                    Stage::Compact => {
                        let ev =
                            draw_compact_pill(ui, screen, snap, active_transfer.as_ref(), appear);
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
                        } else {
                            draw_compact_pill(ui, screen, snap, active_transfer.as_ref(), appear)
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
                        drag_started |= out.drag_started;
                        drag_active |= out.dragged;
                        drag_stopped |= out.drag_stopped;
                    }
                    Stage::Hidden => {}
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
        let _ = self.gl_surface.swap_buffers(&self.gl_context);

        if drag_started {
            self.begin_drag();
        }
        if drag_active {
            self.update_drag();
        }
        if drag_stopped
            && let Some((edge, anchor_x)) = self.finish_drag()
            && matches!(action, CapsuleAction::None)
        {
            action = CapsuleAction::MoveAnchor { edge, anchor_x };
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
            || self.drag_origin.is_some()
            || self.stage == Stage::Toast
            || active_transfer.is_some();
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

fn status_accent(snap: &CapsuleSnapshot) -> (Color32, String, Option<String>) {
    if snap.locked {
        return (
            ACCENT_AMBER,
            "已锁在本机".into(),
            snap.auto_lock_reason.clone(),
        );
    }
    if !snap.running {
        return (c_muted(), "未启用互控".into(), None);
    }
    match snap.phase {
        ConnectionPhase::Connected => {
            let name = snap.active_device_name.as_deref().unwrap_or("已连接对端");
            let rtt = snap.rtt_ms.map(|ms| format!("{ms}ms"));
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
    let inset_x = (radius * 0.45).min(12.0);
    let top_h = if compact {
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

    let bot_h = if compact {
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

    // 3. 顶部纯白高光镜面线 + 极细冷青色散线
    let glint_inset = (radius * 0.65).max(12.0);
    if rect.width() > glint_inset * 2.0 + 8.0 {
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

fn compact_width_for(snap: &CapsuleSnapshot, has_transfer: bool) -> f64 {
    let base = if snap.phase == ConnectionPhase::Connected && !snap.locked {
        if snap.active_device_battery.is_some() {
            258.0
        } else if has_transfer {
            234.0
        } else {
            212.0
        }
    } else if snap.locked && snap.auto_lock_reason.is_some() {
        232.0
    } else {
        186.0
    };
    if NATIVE_BLUR { base } else { base + 20.0 }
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
    let ring_progress = if snap.phase == ConnectionPhase::Connected {
        0.78
    } else if snap.running {
        0.42
    } else {
        0.22
    };
    paint_status_ring(
        ui.painter(),
        ring_center,
        6.5,
        ring_progress,
        accent.gamma_multiply(alpha),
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
            if rtt.is_some() || snap.active_device_battery.is_some() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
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
            "点击展开（{}）· 按住拖动可自由移动胶囊位置",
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

struct ExpandedOut {
    action: CapsuleAction,
    collapse: bool,
    focus_input: bool,
    drag_started: bool,
    dragged: bool,
    drag_stopped: bool,
}

#[allow(clippy::too_many_arguments)]
fn draw_expanded_deck(
    ui: &mut egui::Ui,
    screen: Rect,
    snap: &CapsuleSnapshot,
    clips: &[Entry],
    transfer: Option<&ActiveTransferBrief>,
    recent_transfers: &[transfers::HistoryItem],
    alpha: f32,
    file_drop_hover: bool,
    deck_tab: &mut DeckTab,
    expanded_display_id: &mut Option<String>,
    pending_input_confirm: &mut Option<(String, u16, Instant)>,
    now: Instant,
    search_open: &mut bool,
    search_query: &mut String,
    filter: &mut ClipFilter,
    selected_idx: &mut usize,
    focus_search_once: &mut bool,
    adding_phrase: &mut bool,
    phrase_draft: &mut String,
    phrase_note: &mut String,
    editing_note: &mut Option<(u64, String)>,
    thumb_cache: &mut HashMap<u64, egui::TextureHandle>,
) -> ExpandedOut {
    let mut out = ExpandedOut {
        action: CapsuleAction::None,
        collapse: false,
        focus_input: false,
        drag_started: false,
        dragged: false,
        drag_stopped: false,
    };

    let panel = if NATIVE_BLUR {
        screen
    } else {
        screen.shrink(10.0)
    };
    paint_frosted_shell(ui.painter(), panel, 22.0, alpha, false);
    if file_drop_hover {
        ui.painter().rect_stroke(
            panel.shrink(2.0),
            CornerRadius::same(20),
            Stroke::new(2.0_f32, c_blue()),
            egui::StrokeKind::Inside,
        );
    }

    let filtered: Vec<&Entry> = clips
        .iter()
        .filter(|e| filter.matches(e) && cliphist::matches_query(e, search_query))
        .collect();
    if filtered.is_empty() {
        *selected_idx = 0;
    } else if *selected_idx >= filtered.len() {
        *selected_idx = filtered.len() - 1;
    }

    // 键盘全导航（Esc 分层收起，Tab 切类，↑/↓ 选条，Enter 一键直贴）
    let typing_modal = *adding_phrase || editing_note.is_some();
    #[cfg(windows)]
    let confirming = super::windows_ui::clearing(ui.ctx());
    ui.ctx().input(|input| {
        #[cfg(windows)]
        if confirming {
            return;
        }
        if input.key_pressed(egui::Key::Escape) {
            if *adding_phrase {
                *adding_phrase = false;
            } else if editing_note.is_some() {
                *editing_note = None;
            } else if !search_query.is_empty() {
                search_query.clear();
            } else if *search_open {
                *search_open = false;
            } else {
                out.collapse = true;
            }
        }
        if !typing_modal {
            if input.key_pressed(egui::Key::Tab) {
                *filter = filter.next();
                *selected_idx = 0;
            }
            if input.key_pressed(egui::Key::ArrowDown) && !filtered.is_empty() {
                *selected_idx = (*selected_idx + 1).min(filtered.len() - 1);
            }
            if input.key_pressed(egui::Key::ArrowUp) && !filtered.is_empty() {
                *selected_idx = selected_idx.saturating_sub(1);
            }
            if input.key_pressed(egui::Key::Enter)
                && let Some(entry) = filtered.get(*selected_idx)
                && entry.refill.is_some()
            {
                out.action = match snap.click_action {
                    ClipClickAction::Paste => CapsuleAction::PasteClip {
                        id: entry.id,
                        plain_text: false,
                    },
                    ClipClickAction::CopyOnly => CapsuleAction::CopyClip {
                        id: entry.id,
                        plain_text: false,
                    },
                };
            }
        }
    });

    let inner = panel.shrink2(Vec2::new(22.0, 16.0));
    let (accent, status_label, rtt) = status_accent(snap);

    // ── 1. 顶部极简导航栏（34pt）：左状态胶囊 | 中「剪贴板 / 屏幕与外设」切换 | 右四枚矢量图标 ──
    let top_bar = Rect::from_min_size(inner.min, Vec2::new(inner.width(), 32.0));
    // 顶栏背景支持按住拖拽移动胶囊
    let drag_resp = ui
        .interact(top_bar, ui.id().with("capsule_header_drag"), Sense::drag())
        .on_hover_cursor(egui::CursorIcon::Grab);
    out.drag_started |= drag_resp.drag_started();
    out.dragged |= drag_resp.dragged();
    out.drag_stopped |= drag_resp.drag_stopped();

    ui.scope_builder(egui::UiBuilder::new().max_rect(top_bar), |ui| {
        ui.horizontal_centered(|ui| {
            // 左侧状态徽章（晶莹液态玻璃小胶囊 + 彩色圆环 + 设备名；本身也可按住拖动整个胶囊）
            let status_resp = egui::Frame::new()
                .fill(c_glass_chip(false))
                .stroke(Stroke::new(1.0_f32, c_glass_rim()))
                .corner_radius(11)
                .inner_margin(egui::Margin::symmetric(10, 5))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 7.0;
                        let (r_rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                        paint_status_ring(ui.painter(), r_rect.center(), 5.5, 0.78, accent);
                        ui.label(
                            RichText::new(truncate_chars(&status_label, 12))
                                .font(medium_font(12.5))
                                .color(c_primary()),
                        );
                        if let Some(ms) = &rtt {
                            ui.label(RichText::new(ms).monospace().size(11.0).color(c_muted()));
                        }
                        if let Some((pct, charging)) = snap.active_device_battery {
                            draw_capsule_battery(ui, pct, charging, 1.0);
                        }
                    });
                })
                .response
                .interact(Sense::drag())
                .on_hover_text("按住此处或顶栏任意空白处拖动胶囊位置")
                .on_hover_cursor(egui::CursorIcon::Grab);
            out.drag_started |= status_resp.drag_started();
            out.dragged |= status_resp.dragged();
            out.drag_stopped |= status_resp.drag_stopped();

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                // 设置齿轮（打开主工作空间）
                if icon_button(
                    ui,
                    "open_ws",
                    "打开主工作空间",
                    c_secondary(),
                    false,
                    draw_gear_icon,
                )
                .clicked()
                {
                    out.action = CapsuleAction::OpenWorkspace;
                    out.collapse = true;
                }
                // 快速隐藏 / 切换触碰边界唤出
                let edge_peek_on = snap.mode == CapsuleMode::EdgePeek;
                let hide_tip = if edge_peek_on {
                    "当前为触碰边界唤出（点击恢复常驻）"
                } else {
                    "切换为自动隐藏（鼠标触碰边界时浮现）"
                };
                if icon_button(
                    ui,
                    "toggle_edge_peek",
                    hide_tip,
                    if edge_peek_on {
                        c_blue()
                    } else {
                        c_secondary()
                    },
                    edge_peek_on,
                    |p, c, col| draw_eye_icon(p, c, col, edge_peek_on),
                )
                .clicked()
                {
                    if edge_peek_on {
                        out.action = CapsuleAction::SetMode(CapsuleMode::AlwaysVisible);
                    } else {
                        out.action = CapsuleAction::SetMode(CapsuleMode::EdgePeek);
                        out.collapse = true;
                    }
                }
                // 临时锁在本机
                let lock_col = if snap.locked {
                    ACCENT_AMBER
                } else {
                    c_secondary()
                };
                let lock_tip = if snap.locked {
                    if let Some(reason) = snap.auto_lock_reason.as_deref() {
                        format!("{reason}（点击解锁）")
                    } else {
                        "已锁在本机（点击解锁）".to_owned()
                    }
                } else {
                    "临时锁在本机".to_owned()
                };
                if icon_button(
                    ui,
                    "toggle_lock",
                    &lock_tip,
                    lock_col,
                    snap.locked,
                    |p, c, col| draw_lock_icon(p, c, col, snap.locked),
                )
                .clicked()
                {
                    out.action = CapsuleAction::ToggleLock;
                }
                if *deck_tab == DeckTab::Clipboard {
                    // 搜索切换图标
                    let search_active = *search_open || !search_query.is_empty();
                    let search_col = if search_active {
                        c_blue()
                    } else {
                        c_secondary()
                    };
                    if icon_button(
                        ui,
                        "toggle_search",
                        "搜索剪贴板（快捷键呼出自动开启）",
                        search_col,
                        search_active,
                        draw_search_icon,
                    )
                    .clicked()
                    {
                        *search_open = !*search_open;
                        if *search_open {
                            *focus_search_once = true;
                            out.focus_input = true;
                        } else {
                            search_query.clear();
                        }
                    }
                } else {
                    // 屏幕与外设页：一键刷新亮度与外设电量
                    if icon_button(
                        ui,
                        "refresh_displays",
                        "刷新显示器参数与外设电量",
                        c_secondary(),
                        false,
                        draw_refresh_icon,
                    )
                    .clicked()
                    {
                        out.action = CapsuleAction::RefreshDisplays;
                    }
                }
            });
        });
    });

    // 中部居中：液态玻璃双页签切换（剪贴板 | 屏幕与外设）
    let seg_rect = Rect::from_center_size(top_bar.center(), Vec2::new(166.0, 26.0));
    ui.painter()
        .rect_filled(seg_rect, 13.0, c_glass_chip(false));
    ui.painter().rect_stroke(
        seg_rect,
        13.0,
        Stroke::new(1.0_f32, c_hairline()),
        egui::StrokeKind::Inside,
    );
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(seg_rect.shrink(2.0)),
        |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (tab, title) in [
                    (DeckTab::Clipboard, "剪贴板"),
                    (DeckTab::Screen, "屏幕与外设"),
                ] {
                    let active = *deck_tab == tab;
                    let w = if tab == DeckTab::Clipboard {
                        68.0
                    } else {
                        90.0
                    };
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 22.0), Sense::click());
                    if active {
                        ui.painter().rect_filled(r, 11.0, c_glass_chip(true));
                        ui.painter().rect_stroke(
                            r,
                            11.0,
                            Stroke::new(1.0_f32, c_glass_rim()),
                            egui::StrokeKind::Inside,
                        );
                    } else if resp.hovered() {
                        ui.painter().rect_filled(r, 11.0, c_glass_chip(false));
                    }
                    ui.painter().text(
                        r.center(),
                        egui::Align2::CENTER_CENTER,
                        title,
                        medium_font(11.8),
                        if active { c_primary() } else { c_muted() },
                    );
                    if resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        *deck_tab = tab;
                        if tab == DeckTab::Screen
                            && (snap.displays.is_empty()
                                || cfg!(windows) && snap.peripherals.is_empty())
                            && !snap.displays_loading
                        {
                            out.action = CapsuleAction::RefreshDisplays;
                        }
                        #[cfg(windows)]
                        if tab == DeckTab::Screen
                            && out.action == CapsuleAction::None
                            && snap.local_read.is_some_and(|t| t.elapsed().as_secs() >= 60)
                        {
                            out.action = CapsuleAction::RefreshBatteries;
                        }
                    }
                }
            });
        },
    );

    // ── 2. 双栏内容区 ──
    let body = Rect::from_min_max(Pos2::new(inner.left(), top_bar.bottom() + 12.0), inner.max);
    if *deck_tab == DeckTab::Screen {
        draw_screen_deck(
            ui,
            body,
            snap,
            expanded_display_id,
            pending_input_confirm,
            now,
            &mut out,
        );
        return out;
    }
    let split_x = body.left() + (body.width() * 0.615).round();
    let left_rect = Rect::from_min_max(body.min, Pos2::new(split_x - 14.0, body.bottom()));
    let right_rect = Rect::from_min_max(Pos2::new(split_x + 14.0, body.top()), body.max);

    // 极细竖分割线
    ui.painter().line_segment(
        [
            Pos2::new(split_x, body.top() + 2.0),
            Pos2::new(split_x, body.bottom() - 4.0),
        ],
        Stroke::new(1.0_f32, c_hairline()),
    );

    // ── 左栏：跨机剪贴板 ──
    let unpinned_count = clips.iter().filter(|e| !e.pinned).count();
    #[cfg(windows)]
    super::windows_ui::confirm_clear(ui.ctx());
    ui.scope_builder(egui::UiBuilder::new().max_rect(left_rect), |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;

        // 标题 + 下划线分类栏 + 右侧 `+` 与垃圾桶矢量图标（统一 26pt 光学基线对齐）
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 26.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.label(
                    RichText::new("剪贴板")
                        .font(medium_font(14.0))
                        .color(c_primary()),
                );
                // 细竖分隔符
                let (sep, _) = ui.allocate_exact_size(Vec2::new(1.0, 13.0), Sense::hover());
                ui.painter().line_segment(
                    [sep.center_top(), sep.center_bottom()],
                    Stroke::new(1.0_f32, rgba(18, 24, 42, 34)),
                );
                for f in ClipFilter::ALL {
                    if draw_underline_tab(ui, f.label(), f.dot_color(), *filter == f).clicked() {
                        *filter = f;
                        *selected_idx = 0;
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if unpinned_count > 0
                        && icon_button(
                            ui,
                            "clear_unpinned",
                            "清空普通历史（保留收藏）",
                            c_muted(),
                            false,
                            draw_trash_icon,
                        )
                        .clicked()
                    {
                        #[cfg(windows)]
                        super::windows_ui::request_clear(ui.ctx(), clips);
                        #[cfg(not(windows))]
                        cliphist::clear();
                    }
                    let plus_col = if *adding_phrase {
                        c_blue()
                    } else {
                        c_secondary()
                    };
                    if icon_button(
                        ui,
                        "add_phrase_btn",
                        "新建常用短语",
                        plus_col,
                        *adding_phrase,
                        draw_plus_icon,
                    )
                    .clicked()
                    {
                        *adding_phrase = !*adding_phrase;
                        if *adding_phrase {
                            out.focus_input = true;
                        }
                    }
                });
            },
        );

        // 内联搜索条（通透液态玻璃内凹槽）
        if *search_open || !search_query.is_empty() {
            egui::Frame::new()
                .fill(c_glass_chip(true))
                .stroke(Stroke::new(1.0_f32, rgba(255, 255, 255, 200)))
                .corner_radius(9)
                .inner_margin(egui::Margin::symmetric(10, 4))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let resp = ui.add_sized(
                            Vec2::new((ui.available_width() - 22.0).max(120.0), 20.0),
                            egui::TextEdit::singleline(search_query)
                                .frame(false)
                                .hint_text(
                                    RichText::new("搜索正文、备注、域名或颜色…").color(c_muted()),
                                )
                                .text_color(c_primary()),
                        );
                        if *focus_search_once {
                            resp.request_focus();
                            *focus_search_once = false;
                        }
                        if resp.clicked() || resp.has_focus() {
                            out.focus_input = true;
                        }
                        if !search_query.is_empty()
                            && icon_button(
                                ui,
                                "clear_q",
                                "清空搜索",
                                c_muted(),
                                false,
                                draw_close_icon,
                            )
                            .clicked()
                        {
                            search_query.clear();
                        }
                    });
                });
        }

        // 内联新建常用短语表单
        if *adding_phrase {
            egui::Frame::new()
                .fill(rgba(255, 255, 255, 96))
                .stroke(Stroke::new(1.0_f32, rgba(79, 70, 229, 85)))
                .corner_radius(10)
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    let r1 = ui.add_sized(
                        Vec2::new(ui.available_width(), 38.0),
                        egui::TextEdit::multiline(phrase_draft)
                            .frame(false)
                            .hint_text(RichText::new("输入常用短语或命令…").color(c_muted()))
                            .text_color(c_primary()),
                    );
                    let r2 = ui.add_sized(
                        Vec2::new(ui.available_width(), 20.0),
                        egui::TextEdit::singleline(phrase_note)
                            .frame(false)
                            .hint_text(RichText::new("备注（可选，支持检索）").color(c_muted()))
                            .text_color(c_secondary()),
                    );
                    if r1.has_focus() || r2.has_focus() {
                        out.focus_input = true;
                    }
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("永久保存至收藏").size(11.0).color(c_muted()));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let can_save = !phrase_draft.trim().is_empty();
                            if dark_pill_button(ui, "保存", can_save) && can_save {
                                let _ = cliphist::add_phrase(
                                    phrase_draft,
                                    (!phrase_note.trim().is_empty()).then(|| phrase_note.clone()),
                                );
                                phrase_draft.clear();
                                phrase_note.clear();
                                *adding_phrase = false;
                            }
                        });
                    });
                });
        }

        // 极简无边框剪贴板列表
        egui::ScrollArea::vertical()
            .id_salt("obsidian_clip_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                if filtered.is_empty() {
                    ui.add_space(46.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(if search_query.trim().is_empty() {
                                "暂无跨机剪贴板记录"
                            } else {
                                "未找到匹配条目"
                            })
                            .size(13.0)
                            .color(c_secondary()),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("跨机复制文本、代码或截图会自动同步到这里")
                                .size(11.5)
                                .color(c_muted()),
                        );
                    });
                    return;
                }

                for (idx, entry) in filtered.iter().enumerate() {
                    let row_out = draw_obsidian_clip_row(
                        ui,
                        entry,
                        idx == *selected_idx,
                        snap.click_action,
                        editing_note,
                        thumb_cache,
                    );
                    if row_out.hovered {
                        *selected_idx = idx;
                    }
                    if row_out.focus_input {
                        out.focus_input = true;
                    }
                    if row_out.action != CapsuleAction::None {
                        out.action = row_out.action;
                    }
                }
            });
    });

    // ── 右栏：设备快切 + 传输动态 ──
    ui.scope_builder(egui::UiBuilder::new().max_rect(right_rect), |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;

        // 设备标题 + 连接/暂停轻按钮（与左侧 26pt 基线齐平）
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 26.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.label(
                    RichText::new("设备")
                        .font(medium_font(14.0))
                        .color(c_primary()),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    #[cfg(windows)]
                    if snap.devices.len() > 3 && dark_pill_button(ui, "全部设备", false) {
                        out.action = CapsuleAction::OpenWorkspace;
                    }
                    let label = if cfg!(windows) && snap.phase == ConnectionPhase::Reconnecting {
                        "停止重试"
                    } else if snap.running {
                        "暂停"
                    } else {
                        "连接"
                    };
                    if dark_pill_button(ui, label, !snap.running) {
                        out.action = CapsuleAction::ToggleRunning;
                    }
                });
            },
        );

        // 设备列表（无边框极简行，点击一步切换活动目标）
        if snap.devices.is_empty() {
            ui.label(
                RichText::new("尚未配对设备，点击右上齿轮打开工作空间配对。")
                    .size(12.0)
                    .color(c_muted()),
            );
        } else {
            for dev in snap.devices.iter().take(3) {
                let active = snap.active_device_id.as_deref() == Some(dev.id.as_str());
                if draw_obsidian_device_row(
                    ui,
                    &dev.name,
                    active,
                    snap.phase,
                    snap.rtt_ms,
                    dev.battery,
                    #[cfg(windows)]
                    dev.busy,
                ) && !active
                {
                    out.action = CapsuleAction::SelectDevice(dev.id.clone());
                }
            }
        }

        // 细横分割线
        ui.add_space(4.0);
        let div_y = ui.cursor().top();
        ui.painter().line_segment(
            [
                Pos2::new(right_rect.left(), div_y),
                Pos2::new(right_rect.right(), div_y),
            ],
            Stroke::new(1.0_f32, c_hairline()),
        );
        ui.add_space(4.0);

        // 文件中转架与传输标题
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 24.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.label(
                    RichText::new(if file_drop_hover {
                        "松手加入中转架"
                    } else {
                        "文件中转架"
                    })
                    .font(medium_font(14.0))
                    .color(if file_drop_hover {
                        c_blue()
                    } else {
                        c_primary()
                    }),
                );
                if transfer.is_some() {
                    ui.label(RichText::new("传输中").size(11.0).color(c_blue()));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    #[cfg(windows)]
                    if snap.phase == ConnectionPhase::Connected {
                        let count = snap
                            .shelf_items
                            .iter()
                            .filter(|i| !i.missing && !i.is_dir)
                            .count();
                        if count > 0 {
                            let target = truncate_chars(
                                snap.active_device_name.as_deref().unwrap_or("对端"),
                                6,
                            );
                            if dark_pill_button(ui, &format!("发 {count} 个至 {target}"), true) {
                                out.action = CapsuleAction::SendBatch(
                                    super::windows_ui::batch_paths(&snap.shelf_items),
                                );
                            }
                        }
                    }
                    #[cfg(not(windows))]
                    {
                        let can_send_all = snap.phase == ConnectionPhase::Connected
                            && snap.shelf_items.iter().any(|s| !s.missing && !s.is_dir);
                        if can_send_all && dark_pill_button(ui, "全部发往对端", true) {
                            out.action = CapsuleAction::SendAllShelf;
                        }
                    }
                });
            },
        );

        if let Some(tr) = transfer {
            draw_obsidian_active_transfer(ui, tr, &mut out.action);
        }
        if !snap.shelf_items.is_empty() {
            egui::ScrollArea::vertical()
                .id_salt("capsule_shelf_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for item in snap.shelf_items.iter().take(if cfg!(windows) {
                        snap.shelf_items.len()
                    } else {
                        6
                    }) {
                        if let Some(act) =
                            draw_shelf_row(ui, item, snap.phase == ConnectionPhase::Connected)
                        {
                            out.action = act;
                        }
                    }
                });
        } else if !recent_transfers.is_empty() {
            for item in recent_transfers.iter().take(3) {
                draw_obsidian_recent_transfer(ui, item);
            }
        } else {
            ui.add_space(8.0);
            ui.label(
                RichText::new("拖入文件到此胶囊即可零拷贝暂存，一键直传对端")
                    .size(11.8)
                    .color(c_muted()),
            );
        }
    });

    out
}

/// 胶囊第二页签：屏幕亮度/对比度/音量/信号源控制 + 防休眠/息屏/物理对准 + 跨机外设电量。
fn draw_screen_deck(
    ui: &mut egui::Ui,
    body: Rect,
    snap: &CapsuleSnapshot,
    expanded_display_id: &mut Option<String>,
    pending_input_confirm: &mut Option<(String, u16, Instant)>,
    now: Instant,
    out: &mut ExpandedOut,
) {
    let split_x = body.left() + (body.width() * 0.585).round();
    let left_rect = Rect::from_min_max(body.min, Pos2::new(split_x - 12.0, body.bottom()));
    let right_rect = Rect::from_min_max(Pos2::new(split_x + 12.0, body.top()), body.max);

    ui.painter().line_segment(
        [
            Pos2::new(split_x, body.top() + 2.0),
            Pos2::new(split_x, body.bottom() - 4.0),
        ],
        Stroke::new(1.0_f32, c_hairline()),
    );

    // ── 左栏：显示器亮度与扩展 DDC/CI 控制 ──
    ui.scope_builder(egui::UiBuilder::new().max_rect(left_rect), |ui| {
        ui.spacing_mut().item_spacing.y = 7.0;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("显示器控制")
                    .font(medium_font(14.0))
                    .color(c_primary()),
            );
            if snap.displays_loading {
                ui.label(RichText::new("读取中…").size(11.0).color(c_muted()));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{} · {}", snap.edge.label(), snap.mode.label()))
                        .size(10.8)
                        .color(c_muted()),
                );
            });
        });

        let controllable: Vec<&ms_platform::brightness::DisplayBrightness> = snap
            .displays
            .iter()
            .filter(|d| d.unsupported.is_none())
            .collect();

        egui::ScrollArea::vertical()
            .id_salt("capsule_displays_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 7.0;
                // 多屏联动总亮度滑块
                if controllable.len() >= 2 {
                    let avg = {
                        let sum: u32 = controllable
                            .iter()
                            .map(|d| u32::from(d.percent.unwrap_or(50)))
                            .sum();
                        (sum / controllable.len() as u32) as u8
                    };
                    egui::Frame::new()
                        .fill(c_glass_chip(false))
                        .stroke(Stroke::new(1.0_f32, c_hairline()))
                        .corner_radius(10)
                        .inner_margin(egui::Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("全部显示器联动")
                                        .font(medium_font(12.2))
                                        .color(c_primary()),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(format!("{avg}%"))
                                            .monospace()
                                            .size(11.5)
                                            .color(c_blue()),
                                    );
                                });
                            });
                            if let Some((val, released)) =
                                draw_glass_slider(ui, "all_displays_bri", avg, c_blue())
                            {
                                out.action = CapsuleAction::AllDisplaysBrightness {
                                    percent: val,
                                    release: released,
                                };
                            }
                        });
                }

                if snap.displays.is_empty() {
                    ui.add_space(16.0);
                    ui.label(
                        RichText::new(if snap.displays_loading {
                            "正在扫描显示器与 DDC/CI 参数…"
                        } else {
                            "未检测到可调节的显示器，点击右上角刷新重试"
                        })
                        .size(12.0)
                        .color(c_muted()),
                    );
                }

                for disp in &snap.displays {
                    let is_open = expanded_display_id.as_deref() == Some(disp.id.as_str());
                    egui::Frame::new()
                        .fill(c_glass_chip(false))
                        .stroke(Stroke::new(1.0_f32, c_hairline()))
                        .corner_radius(11)
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 5.0;
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(truncate_chars(&disp.name, 20))
                                        .font(medium_font(12.5))
                                        .color(c_primary()),
                                );
                                if disp.is_external {
                                    ui.label(RichText::new("DDC").size(10.0).color(c_muted()));
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if disp.is_external && disp.unsupported.is_none() {
                                        let label = if is_open { "收起" } else { "高级" };
                                        if dark_pill_button(ui, label, is_open) {
                                            if is_open {
                                                *expanded_display_id = None;
                                            } else {
                                                *expanded_display_id = Some(disp.id.clone());
                                            }
                                        }
                                    }
                                    if let Some(pct) = disp.percent {
                                        let prefix = if disp.estimated { "~" } else { "" };
                                        ui.label(
                                            RichText::new(format!("{prefix}{pct}%"))
                                                .monospace()
                                                .size(11.8)
                                                .color(c_primary()),
                                        );
                                    }
                                });
                            });

                            if let Some(reason) = &disp.unsupported {
                                ui.label(RichText::new(reason).size(11.0).color(c_muted()));
                            } else {
                                let cur = disp.percent.unwrap_or(50);
                                if let Some((val, released)) =
                                    draw_glass_slider(ui, ("bri", &disp.id), cur, c_blue())
                                {
                                    out.action = if released {
                                        CapsuleAction::DisplayBrightnessRelease {
                                            id: disp.id.clone(),
                                            percent: val,
                                        }
                                    } else {
                                        CapsuleAction::DisplayBrightnessDrag {
                                            id: disp.id.clone(),
                                            percent: val,
                                        }
                                    };
                                }
                                // 快捷亮度档位
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0;
                                    for (preset, tag) in
                                        [(20u8, "暗光"), (50, "办公"), (75, "清晰"), (100, "高亮")]
                                    {
                                        let active = cur.abs_diff(preset) <= 3;
                                        if dark_pill_button(ui, tag, active) {
                                            out.action = CapsuleAction::DisplayBrightnessRelease {
                                                id: disp.id.clone(),
                                                percent: preset,
                                            };
                                        }
                                    }
                                });

                                // 外接显示器高级 DDC/CI 控制：对比度、音量、输入信号源
                                if is_open && disp.is_external {
                                    ui.add_space(2.0);
                                    let con = disp.contrast.unwrap_or(50);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new("对比度").size(11.2).color(c_secondary()),
                                        );
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(format!("{con}%"))
                                                        .monospace()
                                                        .size(11.0)
                                                        .color(c_muted()),
                                                );
                                            },
                                        );
                                    });
                                    if let Some((val, released)) =
                                        draw_glass_slider(ui, ("con", &disp.id), con, ACCENT_SKY)
                                    {
                                        out.action = if released {
                                            CapsuleAction::DisplayContrast {
                                                id: disp.id.clone(),
                                                percent: val,
                                            }
                                        } else {
                                            CapsuleAction::DisplayContrastDrag {
                                                id: disp.id.clone(),
                                                percent: val,
                                            }
                                        };
                                    }

                                    let vol = disp.volume.unwrap_or(50);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new("显示器音量")
                                                .size(11.2)
                                                .color(c_secondary()),
                                        );
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(format!("{vol}%"))
                                                        .monospace()
                                                        .size(11.0)
                                                        .color(c_muted()),
                                                );
                                            },
                                        );
                                    });
                                    if let Some((val, released)) =
                                        draw_glass_slider(ui, ("vol", &disp.id), vol, ACCENT_GREEN)
                                    {
                                        out.action = if released {
                                            CapsuleAction::DisplayVolume {
                                                id: disp.id.clone(),
                                                percent: val,
                                            }
                                        } else {
                                            CapsuleAction::DisplayVolumeDrag {
                                                id: disp.id.clone(),
                                                percent: val,
                                            }
                                        };
                                    }

                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                                        ui.label(
                                            RichText::new("信号源").size(11.2).color(c_secondary()),
                                        );
                                        for &(code, label) in ms_platform::brightness::INPUT_SOURCES
                                        {
                                            let selected = disp.input_source == Some(code);
                                            let confirming =
                                                pending_input_confirm.as_ref().is_some_and(
                                                    |(id, c, _)| id == &disp.id && *c == code,
                                                );
                                            let btn_text = if confirming {
                                                format!("确认切 {label}?")
                                            } else {
                                                label.to_owned()
                                            };
                                            if dark_pill_button(
                                                ui,
                                                &btn_text,
                                                selected || confirming,
                                            ) {
                                                if confirming {
                                                    *pending_input_confirm = None;
                                                    out.action =
                                                        CapsuleAction::DisplayInputSource {
                                                            id: disp.id.clone(),
                                                            code,
                                                        };
                                                } else {
                                                    *pending_input_confirm = Some((
                                                        disp.id.clone(),
                                                        code,
                                                        now + INPUT_CONFIRM_TTL,
                                                    ));
                                                }
                                            }
                                        }
                                    });
                                }
                            }
                        });
                }
            });
    });

    // ── 右栏：屏幕快捷功能 + 跨机外设电量 ──
    ui.scope_builder(egui::UiBuilder::new().max_rect(right_rect), |ui| {
        ui.spacing_mut().item_spacing.y = 7.0;
        ui.label(
            RichText::new("屏幕工具")
                .font(medium_font(14.0))
                .color(c_primary()),
        );
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            if dark_pill_button(
                ui,
                if snap.keep_awake {
                    "保持亮屏 · 开"
                } else {
                    "保持亮屏"
                },
                snap.keep_awake,
            ) {
                out.action = CapsuleAction::ToggleKeepAwake;
            }
            if dark_pill_button(ui, "立即息屏", false) {
                out.action = CapsuleAction::SleepDisplay;
                out.collapse = true;
            }
            if dark_pill_button(
                ui,
                if cfg!(windows) {
                    "调整对齐"
                } else if snap.physical_align {
                    "屏幕物理对准 · 开"
                } else {
                    "屏幕物理对准"
                },
                snap.physical_align,
            ) {
                out.action = CapsuleAction::OpenAlignCard;
                out.collapse = true;
            }
        });

        ui.add_space(4.0);
        let sep_y = ui.cursor().min.y;
        ui.painter().line_segment(
            [
                Pos2::new(right_rect.left(), sep_y),
                Pos2::new(right_rect.right(), sep_y),
            ],
            Stroke::new(1.0_f32, c_hairline()),
        );
        ui.add_space(4.0);

        #[cfg(windows)]
        ui.horizontal(|ui| {
            if !snap.peripherals_loading && dark_pill_button(ui, "刷新电量", false) {
                out.action = CapsuleAction::RefreshBatteries;
            }
            ui.label(
                RichText::new(if let Some(name) = &snap.active_device_name {
                    format!("本机 + {}", truncate_chars(name, 12))
                } else {
                    "本机".into()
                })
                .size(11.)
                .color(c_muted()),
            );
        });
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("外设电量")
                    .font(medium_font(14.0))
                    .color(c_primary()),
            );
            if snap.peripherals_loading {
                ui.label(RichText::new("扫描中…").size(10.8).color(c_muted()));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                #[cfg(windows)]
                {
                    if !snap.peripherals_loading
                        && let Some(read) = snap.local_read
                    {
                        let minutes = read.elapsed().as_secs() / 60;
                        ui.label(
                            RichText::new(if minutes == 0 {
                                "本机刚读取".to_string()
                            } else {
                                format!("本机 {minutes} 分钟前")
                            })
                            .size(10.5)
                            .color(c_muted()),
                        );
                    }
                }
                #[cfg(not(windows))]
                ui.label(RichText::new("本机 + 对端").size(10.5).color(c_muted()));
            });
        });

        if snap.peripherals.is_empty() {
            ui.add_space(4.0);
            ui.label(
                RichText::new(if snap.peripherals_loading {
                    "正在读取无线外设电量…"
                } else {
                    "暂未检测到无线外设；连接插有无线键鼠的对端后将自动同步"
                })
                .size(11.5)
                .color(c_muted()),
            );
        } else {
            egui::ScrollArea::vertical()
                .id_salt("capsule_periph_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    for p in &snap.peripherals {
                        egui::Frame::new()
                            .fill(c_glass_chip(false))
                            .stroke(Stroke::new(1.0_f32, c_hairline()))
                            .corner_radius(9)
                            .inner_margin(egui::Margin::symmetric(9, 6))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let name_label = ui.add(
                                        egui::Label::new(
                                            RichText::new(truncate_chars(
                                                &p.name,
                                                if cfg!(windows) { 12 } else { 15 },
                                            ))
                                            .font(medium_font(12.2))
                                            .color(c_primary()),
                                        )
                                        .truncate(),
                                    );
                                    #[cfg(windows)]
                                    name_label.on_hover_text(&p.name);
                                    #[cfg(not(windows))]
                                    let _ = name_label;
                                    #[cfg(windows)]
                                    {
                                        let source = match (p.from_peer, p.stale) {
                                            (false, false) => "本机",
                                            (true, false) => "对端",
                                            (false, true) => "本机·旧值",
                                            (true, true) => "对端·旧值",
                                        };
                                        ui.label(
                                            RichText::new(source).size(10.).color(if p.stale {
                                                c_muted()
                                            } else {
                                                c_blue()
                                            }),
                                        );
                                    }
                                    #[cfg(not(windows))]
                                    if p.from_peer {
                                        ui.label(RichText::new("对端").size(10.0).color(c_blue()));
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if let Some(pct) = p.percent {
                                            draw_capsule_battery(ui, pct, false, 1.0);
                                            if p.estimated {
                                                ui.label(
                                                    RichText::new("约").size(10.0).color(c_muted()),
                                                );
                                            }
                                        } else if p.wired {
                                            ui.label(
                                                RichText::new("有线连接")
                                                    .size(11.0)
                                                    .color(c_muted()),
                                            );
                                        } else if cfg!(windows) {
                                            ui.label(
                                                RichText::new("未知").size(11.).color(c_muted()),
                                            );
                                        }
                                    });
                                });
                            });
                    }
                });
        }
    });
}

/// 液态玻璃圆角进度滑块（返回 `Some((百分比, 是否松手/点击))`）。
fn draw_glass_slider(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash,
    value: u8,
    accent: Color32,
) -> Option<(u8, bool)> {
    let desired = Vec2::new(ui.available_width().max(80.0), 18.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click_and_drag());
    let mut live_val = value.min(100);
    let mut result = None;
    if (resp.dragged() || resp.clicked())
        && let Some(pos) = resp.interact_pointer_pos()
    {
        let t = ((pos.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
        live_val = (t * 100.0).round() as u8;
        result = Some((live_val, resp.clicked()));
    }
    if resp.drag_stopped() {
        let val = resp
            .interact_pointer_pos()
            .map(|pos| {
                (((pos.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0) * 100.0).round()
                    as u8
            })
            .unwrap_or(live_val);
        live_val = val;
        result = Some((val, true));
    }

    let track = Rect::from_center_size(rect.center(), Vec2::new(rect.width(), 6.0));
    ui.painter().rect_filled(track, 3.0, c_hairline());
    let fill_w = (track.width() * (f32::from(live_val) / 100.0)).max(6.0);
    let fill = Rect::from_min_size(track.min, Vec2::new(fill_w, track.height()));
    ui.painter().rect_filled(fill, 3.0, accent);
    let knob_x = (track.left() + fill_w).clamp(track.left() + 5.0, track.right() - 5.0);
    let knob_c = Pos2::new(knob_x, track.center().y);
    ui.painter().circle_filled(knob_c, 6.5, Color32::WHITE);
    ui.painter()
        .circle_stroke(knob_c, 6.5, Stroke::new(1.1_f32, accent));
    let _ = ui.make_persistent_id(id);
    let _ = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    result
}

fn draw_eye_icon(painter: &egui::Painter, c: Pos2, col: Color32, hidden_mode: bool) {
    let s = Stroke::new(1.3_f32, col);
    painter.line_segment(
        [Pos2::new(c.x - 5.5, c.y), Pos2::new(c.x - 2.0, c.y - 3.0)],
        s,
    );
    painter.line_segment(
        [
            Pos2::new(c.x - 2.0, c.y - 3.0),
            Pos2::new(c.x + 2.0, c.y - 3.0),
        ],
        s,
    );
    painter.line_segment(
        [Pos2::new(c.x + 2.0, c.y - 3.0), Pos2::new(c.x + 5.5, c.y)],
        s,
    );
    painter.line_segment(
        [Pos2::new(c.x - 5.5, c.y), Pos2::new(c.x - 2.0, c.y + 3.0)],
        s,
    );
    painter.line_segment(
        [
            Pos2::new(c.x - 2.0, c.y + 3.0),
            Pos2::new(c.x + 2.0, c.y + 3.0),
        ],
        s,
    );
    painter.line_segment(
        [Pos2::new(c.x + 2.0, c.y + 3.0), Pos2::new(c.x + 5.5, c.y)],
        s,
    );
    painter.circle_filled(c, 1.5, col);
    if hidden_mode {
        painter.line_segment(
            [
                Pos2::new(c.x - 4.8, c.y + 4.2),
                Pos2::new(c.x + 4.8, c.y - 4.2),
            ],
            Stroke::new(1.4_f32, col),
        );
    }
}

fn draw_refresh_icon(painter: &egui::Painter, c: Pos2, col: Color32) {
    let s = Stroke::new(1.3_f32, col);
    let r = 4.6_f32;
    let segs = 14;
    let mut pts = Vec::with_capacity(segs + 1);
    for i in 0..=segs {
        let a = -0.5 + (i as f32 / segs as f32) * std::f32::consts::TAU * 0.78;
        pts.push(Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r));
    }
    for w in pts.windows(2) {
        painter.line_segment([w[0], w[1]], s);
    }
    if let Some(&end) = pts.first() {
        painter.line_segment([end, Pos2::new(end.x - 2.8, end.y - 0.5)], s);
        painter.line_segment([end, Pos2::new(end.x + 0.4, end.y - 3.0)], s);
    }
}

struct ClipRowOut {
    action: CapsuleAction,
    hovered: bool,
    focus_input: bool,
}

/// BrimDeck 风格单行极简剪贴板条目：无卡片边框、纯排版语义高亮、悬停才浮现操作图标。
fn draw_obsidian_clip_row(
    ui: &mut egui::Ui,
    entry: &Entry,
    selected: bool,
    click_action: ClipClickAction,
    editing_note: &mut Option<(u64, String)>,
    thumb_cache: &mut HashMap<u64, egui::TextureHandle>,
) -> ClipRowOut {
    let mut out = ClipRowOut {
        action: CapsuleAction::None,
        hovered: false,
        focus_input: false,
    };

    let row_h = if entry.kind == Kind::Png { 40.0 } else { 36.0 };
    let (row_rect, row_resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h), Sense::click());
    let hovered = row_resp.hovered() || ui.rect_contains_pointer(row_rect);
    out.hovered = hovered;

    // 悬停或键盘选中时的晶莹玻璃片浮起高亮（静止态完全无框）
    if hovered || selected {
        let fill = if hovered {
            c_glass_chip(true)
        } else {
            c_glass_chip(false)
        };
        ui.painter().rect_filled(row_rect, 9.0, fill);
        ui.painter().rect_stroke(
            row_rect,
            9.0,
            Stroke::new(1.0_f32, c_glass_rim()),
            egui::StrokeKind::Inside,
        );
        if selected && !hovered {
            let bar = Rect::from_min_size(
                Pos2::new(row_rect.left() + 2.0, row_rect.top() + 8.0),
                Vec2::new(2.4, row_rect.height() - 16.0),
            );
            ui.painter().rect_filled(bar, 1.5, c_blue());
        }
    }

    // 左侧内容区与右侧时间/操作区
    let right_w = if hovered { 54.0 } else { 72.0 };
    let content_rect = Rect::from_min_max(
        Pos2::new(row_rect.left() + 10.0, row_rect.top()),
        Pos2::new(
            (row_rect.right() - right_w).max(row_rect.left() + 80.0),
            row_rect.bottom(),
        ),
    );
    let meta_rect = Rect::from_min_max(
        Pos2::new(content_rect.right() + 4.0, row_rect.top()),
        Pos2::new(row_rect.right() - 8.0, row_rect.bottom()),
    );

    // 渲染主内容（语义化视觉呈现）
    ui.scope_builder(egui::UiBuilder::new().max_rect(content_rect), |ui| {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            match &entry.semantic {
                SemanticKind::Image { width, height } => {
                    if let Some(thumb) = &entry.thumbnail {
                        let tex = thumb_cache.entry(entry.id).or_insert_with(|| {
                            let rounded =
                                round_rgba_corners(&thumb.rgba, thumb.width, thumb.height, 14.0);
                            let img = egui::ColorImage::from_rgba_unmultiplied(
                                [thumb.width as usize, thumb.height as usize],
                                &rounded,
                            );
                            ui.ctx().load_texture(
                                format!("obsidian_thumb_{}", entry.id),
                                img,
                                egui::TextureOptions::LINEAR,
                            )
                        });
                        let (img_r, _) =
                            ui.allocate_exact_size(Vec2::new(40.0, 24.0), Sense::hover());
                        ui.painter().image(
                            tex.id(),
                            img_r,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                        ui.painter().rect_stroke(
                            img_r,
                            5.0,
                            Stroke::new(1.0_f32, rgba(18, 24, 42, 32)),
                            egui::StrokeKind::Inside,
                        );
                    }
                    ui.label(RichText::new("图片").size(13.0).color(c_primary()));
                    let dim = if *width > 0 && *height > 0 {
                        format!("{width}×{height}")
                    } else {
                        super::human_size(entry.bytes as u64)
                    };
                    ui.label(RichText::new(dim).size(12.0).color(c_secondary()));
                }
                SemanticKind::Color { rgb, label } => {
                    let (sw, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                    ui.painter()
                        .rect_filled(sw, 4.0, Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
                    ui.painter().rect_stroke(
                        sw,
                        4.0,
                        Stroke::new(1.0_f32, rgba(18, 24, 42, 38)),
                        egui::StrokeKind::Inside,
                    );
                    ui.label(
                        RichText::new(label)
                            .font(medium_font(13.0))
                            .color(c_primary()),
                    );
                }
                SemanticKind::Link { domain } => {
                    let path_part = extract_url_path(&entry.preview, domain);
                    let mut job = egui::text::LayoutJob::default();
                    job.append(
                        domain,
                        0.0,
                        egui::TextFormat {
                            font_id: medium_font(13.0),
                            color: c_primary(),
                            ..Default::default()
                        },
                    );
                    if !path_part.is_empty() {
                        job.append(
                            &truncate_chars(path_part, 28),
                            0.0,
                            egui::TextFormat {
                                font_id: FontId::proportional(12.8),
                                color: c_secondary(),
                                ..Default::default()
                            },
                        );
                    }
                    ui.add(egui::Label::new(job).truncate());
                }
                SemanticKind::Code => {
                    ui.add(
                        egui::Label::new(
                            RichText::new(truncate_chars(&entry.preview, 40))
                                .monospace()
                                .size(12.4)
                                .color(c_primary()),
                        )
                        .truncate(),
                    );
                }
                SemanticKind::PlainText => {
                    let extra_lines = entry.excerpt.lines().count().saturating_sub(1);
                    let mut job = egui::text::LayoutJob::default();
                    job.append(
                        &truncate_chars(&entry.preview, 32),
                        0.0,
                        egui::TextFormat {
                            font_id: FontId::proportional(13.2),
                            color: c_primary(),
                            ..Default::default()
                        },
                    );
                    if let Some(note) = &entry.note {
                        job.append(
                            &format!("  {note}"),
                            0.0,
                            egui::TextFormat {
                                font_id: FontId::proportional(11.5),
                                color: c_muted(),
                                ..Default::default()
                            },
                        );
                    } else if extra_lines > 0 {
                        job.append(
                            &format!("  +{extra_lines} 行"),
                            0.0,
                            egui::TextFormat {
                                font_id: FontId::proportional(11.5),
                                color: c_muted(),
                                ..Default::default()
                            },
                        );
                    }
                    ui.add(egui::Label::new(job).truncate());
                }
            }
        });
    });

    // 右侧：静止显示语义小圆点 + 相对时间；悬停切换为极简星标 + 删除矢量图标
    let mut icon_clicked = false;
    ui.scope_builder(egui::UiBuilder::new().max_rect(meta_rect), |ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if hovered {
                if tiny_vector_action(
                    ui,
                    ("del", entry.id),
                    "删除",
                    c_muted(),
                    ACCENT_RED,
                    draw_close_icon,
                ) {
                    cliphist::remove(entry.id);
                    icon_clicked = true;
                }
                let star_col = if entry.pinned {
                    ACCENT_AMBER
                } else {
                    c_muted()
                };
                if tiny_vector_action(
                    ui,
                    ("pin", entry.id),
                    if entry.pinned {
                        "取消收藏"
                    } else {
                        "收藏置顶"
                    },
                    star_col,
                    ACCENT_AMBER,
                    |p, c, col| draw_star_icon(p, c, col, entry.pinned),
                ) {
                    cliphist::toggle_pin(entry.id);
                    icon_clicked = true;
                }
            } else {
                ui.label(
                    RichText::new(short_relative_time(entry.created_unix_ms))
                        .size(11.5)
                        .color(c_muted()),
                );
                let dot_color = if entry.pinned {
                    ACCENT_AMBER
                } else if entry.from_peer {
                    ACCENT_PURPLE
                } else {
                    ACCENT_GREEN
                };
                let (d_rect, _) = ui.allocate_exact_size(Vec2::splat(6.0), Sense::hover());
                ui.painter().circle_filled(d_rect.center(), 2.8, dot_color);
            }
        });
    });

    let row_resp = row_resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if row_resp.clicked() && !icon_clicked && entry.refill.is_some() {
        out.action = match click_action {
            ClipClickAction::Paste => CapsuleAction::PasteClip {
                id: entry.id,
                plain_text: false,
            },
            ClipClickAction::CopyOnly => CapsuleAction::CopyClip {
                id: entry.id,
                plain_text: false,
            },
        };
    }

    row_resp.context_menu(|ui| {
        if entry.refill.is_some() {
            if ui.button("一键直贴到原窗口").clicked() {
                out.action = CapsuleAction::PasteClip {
                    id: entry.id,
                    plain_text: false,
                };
                ui.close();
            }
            if ui.button("粘贴为纯文本").clicked() {
                out.action = CapsuleAction::PasteClip {
                    id: entry.id,
                    plain_text: true,
                };
                ui.close();
            }
            if ui.button("仅复制到本机剪贴板").clicked() {
                out.action = CapsuleAction::CopyClip {
                    id: entry.id,
                    plain_text: false,
                };
                ui.close();
            }
            ui.separator();
        }
        if ui
            .button(if entry.pinned {
                "取消收藏"
            } else {
                "收藏置顶"
            })
            .clicked()
        {
            cliphist::toggle_pin(entry.id);
            ui.close();
        }
        if ui.button("编辑备注…").clicked() {
            *editing_note = Some((entry.id, entry.note.clone().unwrap_or_default()));
            out.focus_input = true;
            ui.close();
        }
        if ui.button("删除").clicked() {
            cliphist::remove(entry.id);
            ui.close();
        }
    });

    // 内联备注编辑条
    if let Some((edit_id, draft)) = editing_note
        && *edit_id == entry.id
    {
        let mut close_edit = false;
        egui::Frame::new()
            .fill(rgba(255, 255, 255, 150))
            .stroke(Stroke::new(1.0_f32, c_hairline()))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let r = ui.add_sized(
                        Vec2::new((ui.available_width() - 88.0).max(100.0), 20.0),
                        egui::TextEdit::singleline(draft)
                            .frame(false)
                            .hint_text(RichText::new("输入备注…").color(c_muted()))
                            .text_color(c_primary()),
                    );
                    if r.has_focus() {
                        out.focus_input = true;
                    }
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if dark_pill_button(ui, "保存", true) || enter {
                        cliphist::set_note(entry.id, Some(draft.clone()));
                        close_edit = true;
                    }
                    if dark_pill_button(ui, "取消", false) {
                        close_edit = true;
                    }
                });
            });
        if close_edit {
            *editing_note = None;
        }
    }

    out
}

fn draw_capsule_battery(ui: &mut egui::Ui, percent: u8, charging: bool, alpha: f32) {
    let pct = percent.min(100);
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
    let tip = if charging {
        format!("充电中 · {pct}%")
    } else {
        format!("剩余电量 {pct}%")
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.5;
        let (icon_rect, r1) = ui.allocate_exact_size(Vec2::new(17.5, 9.2), Sense::hover());
        super::views::paint_battery_icon(
            ui.painter(),
            icon_rect,
            pct,
            charging,
            c_secondary(),
            alpha,
        );
        let r2 = ui.label(
            RichText::new(format!("{pct}%"))
                .monospace()
                .size(10.8)
                .color(col.gamma_multiply(alpha)),
        );
        let _ = r1.on_hover_text(&tip);
        let _ = r2.on_hover_text(tip);
    });
}

fn draw_obsidian_device_row(
    ui: &mut egui::Ui,
    name: &str,
    active: bool,
    phase: ConnectionPhase,
    rtt_ms: Option<u32>,
    battery: Option<(u8, bool)>,
    #[cfg(windows)] busy: bool,
) -> bool {
    #[cfg(not(windows))]
    let busy = false;
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 42.0), Sense::click());
    let hovered = resp.hovered();
    if active || hovered {
        let fill = if active {
            c_glass_chip(true)
        } else {
            c_glass_chip(false)
        };
        ui.painter().rect_filled(rect, 10.0, fill);
        if active {
            ui.painter().rect_stroke(
                rect,
                10.0,
                Stroke::new(1.0_f32, c_glass_rim()),
                egui::StrokeKind::Inside,
            );
        }
    }

    let icon_c = Pos2::new(rect.left() + 18.0, rect.center().y);
    draw_device_icon(
        ui.painter(),
        icon_c,
        if active { c_primary() } else { c_secondary() },
    );

    let right_reserved = match (active, battery.is_some()) {
        (true, true) => 70.0,
        (false, true) => 56.0,
        (true, false) => 22.0,
        (false, false) => 12.0,
    };
    let text_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 36.0, rect.top() + 5.0),
        Pos2::new(
            (rect.right() - right_reserved).max(rect.left() + 80.0),
            rect.bottom() - 5.0,
        ),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(text_rect), |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.add(
            egui::Label::new(
                RichText::new(truncate_chars(name, 14))
                    .font(medium_font(13.0))
                    .color(if active { c_primary() } else { c_secondary() }),
            )
            .truncate(),
        );
        let sub = if active {
            if phase == ConnectionPhase::Connected {
                match rtt_ms {
                    Some(ms) => format!("已连接 · {ms}ms"),
                    None => "已连接".into(),
                }
            } else {
                "当前目标".into()
            }
        } else if cfg!(windows) && transfers::center().has_active() {
            "传输中，暂不可切换".into()
        } else if busy {
            "使用中，暂不可切换".into()
        } else {
            "点击切换目标".into()
        };
        ui.label(RichText::new(sub).size(11.0).color(c_muted()));
    });

    if let Some((pct, charging)) = battery {
        let bat_right = if active {
            rect.right() - 22.0
        } else {
            rect.right() - 10.0
        };
        let bat_rect = Rect::from_min_max(
            Pos2::new(bat_right - 48.0, rect.top()),
            Pos2::new(bat_right, rect.bottom()),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(bat_rect), |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                draw_capsule_battery(ui, pct, charging, 1.0);
            });
        });
    }

    if active {
        let dot_col = if phase == ConnectionPhase::Connected {
            ACCENT_GREEN
        } else {
            c_blue()
        };
        ui.painter().circle_filled(
            Pos2::new(rect.right() - 12.0, rect.center().y),
            3.2,
            dot_col,
        );
    }

    if cfg!(windows) && !active && (busy || transfers::center().has_active()) {
        return false;
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

fn draw_obsidian_active_transfer(
    ui: &mut egui::Ui,
    tr: &ActiveTransferBrief,
    action: &mut CapsuleAction,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 54.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, 10.0, rgba(255, 255, 255, 145));
    ui.painter().rect_stroke(
        rect,
        10.0,
        Stroke::new(1.0_f32, c_glass_rim()),
        egui::StrokeKind::Inside,
    );
    let inner = rect.shrink2(Vec2::new(10.0, 7.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        ui.spacing_mut().item_spacing.y = 5.0;
        ui.horizontal(|ui| {
            let dir = if tr.dir == Dir::Send { "↑" } else { "↓" };
            ui.label(RichText::new(dir).color(c_blue()).size(12.0));
            ui.add(
                egui::Label::new(
                    RichText::new(truncate_chars(&tr.name, 15))
                        .font(medium_font(12.2))
                        .color(c_primary()),
                )
                .truncate(),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if tr.phase == Phase::Confirm {
                    if dark_pill_button(ui, "发送", true) {
                        *action = CapsuleAction::DecideTransfer(tr.id, true);
                    }
                    if dark_pill_button(ui, "取消", false) {
                        *action = CapsuleAction::DecideTransfer(tr.id, false);
                    }
                } else if tiny_vector_action(
                    ui,
                    ("cancel_tr", tr.id),
                    "取消传输",
                    c_muted(),
                    ACCENT_RED,
                    draw_close_icon,
                ) {
                    *action = CapsuleAction::CancelTransfer(tr.id);
                }
            });
        });
        // 纤细进度条
        let (bar_r, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 3.0), Sense::hover());
        ui.painter().rect_filled(bar_r, 1.5, c_hairline());
        let fill_w = bar_r.width() * tr.progress.clamp(0.0, 1.0);
        if fill_w > 1.0 {
            ui.painter().rect_filled(
                Rect::from_min_size(bar_r.min, Vec2::new(fill_w, 3.0)),
                1.5,
                c_blue(),
            );
        }
        let pct = (tr.progress * 100.0).round() as u32;
        let speed = if tr.rate_bps > 0.0 {
            format!(" · {}/s", super::human_size(tr.rate_bps as u64))
        } else {
            String::new()
        };
        ui.label(
            RichText::new(format!("{pct}%{speed}"))
                .monospace()
                .size(10.8)
                .color(c_muted()),
        );
    });
}

fn draw_obsidian_recent_transfer(ui: &mut egui::Ui, item: &transfers::HistoryItem) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 38.0), Sense::hover());
    draw_file_icon(
        ui.painter(),
        Pos2::new(rect.left() + 14.0, rect.center().y),
        match item.outcome {
            Phase::Done => c_primary(),
            Phase::Failed => ACCENT_RED,
            _ => c_muted(),
        },
    );
    let text_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 30.0, rect.top() + 3.0),
        Pos2::new(rect.right(), rect.bottom() - 3.0),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(text_rect), |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.add(
            egui::Label::new(
                RichText::new(truncate_chars(&item.name, 18))
                    .font(medium_font(12.2))
                    .color(c_primary()),
            )
            .truncate(),
        );
        let dir = if item.dir == Dir::Send {
            "已发送"
        } else {
            "已接收"
        };
        ui.label(
            RichText::new(format!("{} · {dir}", super::human_size(item.bytes)))
                .size(11.0)
                .color(c_muted()),
        );
    });
}

// ───────────────────────── 极简控件与手绘矢量图标 ─────────────────────────

fn draw_underline_tab(
    ui: &mut egui::Ui,
    label: &str,
    dot: Option<Color32>,
    active: bool,
) -> egui::Response {
    let text_col = if active { c_primary() } else { c_secondary() };
    let galley =
        ui.painter()
            .layout_no_wrap(label.to_owned(), FontId::proportional(13.0), text_col);
    let dot_w = if dot.is_some() { 11.0 } else { 0.0 };
    let size = Vec2::new(galley.size().x + dot_w + 4.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered();
    let mut x = rect.left() + 2.0;
    if let Some(col) = dot {
        ui.painter()
            .circle_filled(Pos2::new(x + 3.0, rect.center().y), 2.8, col);
        x += 10.0;
    }
    let col = if active || hovered {
        c_primary()
    } else {
        c_secondary()
    };
    ui.painter().text(
        Pos2::new(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        if active {
            medium_font(13.0)
        } else {
            FontId::proportional(13.0)
        },
        col,
    );
    if active {
        let line_y = rect.bottom() - 1.5;
        ui.painter().line_segment(
            [
                Pos2::new(rect.left() + 2.0, line_y),
                Pos2::new(rect.right() - 2.0, line_y),
            ],
            Stroke::new(2.0_f32, c_blue()),
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn dark_pill_button(ui: &mut egui::Ui, label: &str, primary: bool) -> bool {
    let (bg, fg, stroke) = if primary {
        (
            rgba(79, 70, 229, 32),
            c_blue(),
            Stroke::new(1.0_f32, rgba(79, 70, 229, 68)),
        )
    } else {
        (
            c_glass_chip(false),
            c_secondary(),
            Stroke::new(1.0_f32, c_glass_rim()),
        )
    };
    ui.add(
        egui::Button::new(RichText::new(label).font(medium_font(11.5)).color(fg))
            .fill(bg)
            .stroke(stroke)
            .corner_radius(8)
            .min_size(Vec2::new(0.0, 22.0)),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
    .clicked()
}

fn icon_button(
    ui: &mut egui::Ui,
    id: &str,
    tip: &str,
    color: Color32,
    active: bool,
    draw_icon: impl FnOnce(&egui::Painter, Pos2, Color32),
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
    if active || resp.hovered() {
        let bg = if active {
            rgba(79, 70, 229, 28)
        } else {
            c_glass_chip(true)
        };
        ui.painter().rect_filled(rect, 8.0, bg);
    }
    let col = if resp.hovered() && !active {
        c_primary()
    } else {
        color
    };
    draw_icon(ui.painter(), rect.center(), col);
    let _ = id;
    resp.on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn tiny_vector_action(
    ui: &mut egui::Ui,
    id: (&str, u64),
    tip: &str,
    color: Color32,
    hover_color: Color32,
    draw_icon: impl FnOnce(&egui::Painter, Pos2, Color32),
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 6.0, rgba(18, 24, 42, 16));
    }
    let _ = id;
    draw_icon(
        ui.painter(),
        rect.center(),
        if resp.hovered() { hover_color } else { color },
    );
    resp.on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

fn paint_status_ring(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    progress: f32,
    color: Color32,
) {
    painter.circle_stroke(center, radius, Stroke::new(2.0_f32, c_hairline()));
    let steps = 20usize;
    let end = ((progress.clamp(0.0, 1.0) * steps as f32).round() as usize).max(1);
    let mut pts = Vec::with_capacity(end + 1);
    for i in 0..=end {
        let frac = i as f32 / steps as f32;
        let angle = -std::f32::consts::FRAC_PI_2 + frac * std::f32::consts::TAU;
        pts.push(Pos2::new(
            center.x + radius * angle.cos(),
            center.y + radius * angle.sin(),
        ));
    }
    if pts.len() >= 2 {
        painter.add(egui::Shape::line(pts, Stroke::new(2.2_f32, color)));
    }
}

fn draw_search_icon(p: &egui::Painter, c: Pos2, col: Color32) {
    let lens = Pos2::new(c.x - 1.5, c.y - 1.5);
    p.circle_stroke(lens, 4.5, Stroke::new(1.5_f32, col));
    p.line_segment(
        [
            Pos2::new(lens.x + 3.2, lens.y + 3.2),
            Pos2::new(c.x + 5.2, c.y + 5.2),
        ],
        Stroke::new(1.6_f32, col),
    );
}

fn draw_lock_icon(p: &egui::Painter, c: Pos2, col: Color32, locked: bool) {
    let body = Rect::from_center_size(Pos2::new(c.x, c.y + 2.2), Vec2::new(9.5, 7.2));
    p.rect_stroke(
        body,
        2.0,
        Stroke::new(1.4_f32, col),
        egui::StrokeKind::Middle,
    );
    let mut arc = Vec::with_capacity(9);
    let start_angle = if locked {
        std::f32::consts::PI
    } else {
        std::f32::consts::PI * 1.18
    };
    for i in 0..=8 {
        let t = i as f32 / 8.0;
        let a = start_angle + t * (std::f32::consts::TAU - start_angle);
        arc.push(Pos2::new(c.x + 2.9 * a.cos(), c.y - 1.6 + 3.2 * a.sin()));
    }
    p.add(egui::Shape::line(arc, Stroke::new(1.4_f32, col)));
}

fn draw_gear_icon(p: &egui::Painter, c: Pos2, col: Color32) {
    p.circle_stroke(c, 3.0, Stroke::new(1.4_f32, col));
    for i in 0..6 {
        let a = i as f32 * std::f32::consts::TAU / 6.0;
        let p0 = Pos2::new(c.x + 4.4 * a.cos(), c.y + 4.4 * a.sin());
        let p1 = Pos2::new(c.x + 6.2 * a.cos(), c.y + 6.2 * a.sin());
        p.line_segment([p0, p1], Stroke::new(1.5_f32, col));
    }
}

fn draw_plus_icon(p: &egui::Painter, c: Pos2, col: Color32) {
    p.line_segment(
        [Pos2::new(c.x - 4.5, c.y), Pos2::new(c.x + 4.5, c.y)],
        Stroke::new(1.5_f32, col),
    );
    p.line_segment(
        [Pos2::new(c.x, c.y - 4.5), Pos2::new(c.x, c.y + 4.5)],
        Stroke::new(1.5_f32, col),
    );
}

fn draw_close_icon(p: &egui::Painter, c: Pos2, col: Color32) {
    p.line_segment(
        [
            Pos2::new(c.x - 3.6, c.y - 3.6),
            Pos2::new(c.x + 3.6, c.y + 3.6),
        ],
        Stroke::new(1.5_f32, col),
    );
    p.line_segment(
        [
            Pos2::new(c.x + 3.6, c.y - 3.6),
            Pos2::new(c.x - 3.6, c.y + 3.6),
        ],
        Stroke::new(1.5_f32, col),
    );
}

fn draw_trash_icon(p: &egui::Painter, c: Pos2, col: Color32) {
    p.line_segment(
        [
            Pos2::new(c.x - 5.0, c.y - 3.5),
            Pos2::new(c.x + 5.0, c.y - 3.5),
        ],
        Stroke::new(1.3_f32, col),
    );
    p.line_segment(
        [
            Pos2::new(c.x - 2.0, c.y - 5.2),
            Pos2::new(c.x + 2.0, c.y - 5.2),
        ],
        Stroke::new(1.3_f32, col),
    );
    let can = Rect::from_min_max(
        Pos2::new(c.x - 3.8, c.y - 3.0),
        Pos2::new(c.x + 3.8, c.y + 5.0),
    );
    p.rect_stroke(
        can,
        1.5,
        Stroke::new(1.3_f32, col),
        egui::StrokeKind::Middle,
    );
}

fn draw_star_icon(p: &egui::Painter, c: Pos2, col: Color32, filled: bool) {
    let mut pts = Vec::with_capacity(10);
    for i in 0..10 {
        let r = if i % 2 == 0 { 5.4 } else { 2.3 };
        let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::TAU / 10.0;
        pts.push(Pos2::new(c.x + r * a.cos(), c.y + r * a.sin()));
    }
    if filled {
        p.add(egui::Shape::convex_polygon(pts.clone(), col, Stroke::NONE));
    } else {
        pts.push(pts[0]);
        p.add(egui::Shape::line(pts, Stroke::new(1.25_f32, col)));
    }
}

fn draw_device_icon(p: &egui::Painter, c: Pos2, col: Color32) {
    let screen = Rect::from_center_size(Pos2::new(c.x, c.y - 1.5), Vec2::new(13.0, 9.0));
    p.rect_stroke(
        screen,
        2.0,
        Stroke::new(1.35_f32, col),
        egui::StrokeKind::Middle,
    );
    p.line_segment(
        [
            Pos2::new(c.x - 4.5, c.y + 5.2),
            Pos2::new(c.x + 4.5, c.y + 5.2),
        ],
        Stroke::new(1.5_f32, col),
    );
}

fn draw_file_icon(p: &egui::Painter, c: Pos2, col: Color32) {
    let doc = Rect::from_center_size(c, Vec2::new(10.5, 13.0));
    p.rect_stroke(
        doc,
        2.0,
        Stroke::new(1.3_f32, col),
        egui::StrokeKind::Middle,
    );
    p.line_segment(
        [
            Pos2::new(c.x - 2.6, c.y - 1.2),
            Pos2::new(c.x + 2.6, c.y - 1.2),
        ],
        Stroke::new(1.1_f32, col),
    );
    p.line_segment(
        [
            Pos2::new(c.x - 2.6, c.y + 2.0),
            Pos2::new(c.x + 1.6, c.y + 2.0),
        ],
        Stroke::new(1.1_f32, col),
    );
}

fn extract_url_path<'a>(url: &'a str, domain: &str) -> &'a str {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    rest.strip_prefix(domain).unwrap_or("")
}

fn short_relative_time(created_unix_ms: u64) -> String {
    cliphist::relative_time(created_unix_ms)
        .replace(" 分钟前", " 分钟")
        .replace(" 小时前", " 小时")
        .replace(" 天前", " 天")
}

pub(super) fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut out: String = text.chars().take(max_chars).collect();
    if text.chars().count() > max_chars {
        out.push('…');
    }
    out
}

/// 为 RGBA8 缩略图叠加抗锯齿圆角遮罩（仅上传纹理时执行一次）。
fn round_rgba_corners(src: &[u8], w: u32, h: u32, radius: f32) -> Vec<u8> {
    let mut out = src.to_vec();
    let wf = w as f32;
    let hf = h as f32;
    let r = radius.min(wf * 0.5).min(hf * 0.5);
    let hx = wf * 0.5 - r;
    let hy = hf * 0.5 - r;
    for y in 0..h {
        let py = (y as f32 + 0.5 - hf * 0.5).abs() - hy;
        for x in 0..w {
            let px = (x as f32 + 0.5 - wf * 0.5).abs() - hx;
            if px <= 0.0 && py <= 0.0 {
                continue;
            }
            let dist = px.max(0.0).hypot(py.max(0.0)) - r;
            if dist > -0.75 {
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                let idx = ((y as usize) * (w as usize) + (x as usize)) * 4 + 3;
                if let Some(a) = out.get_mut(idx) {
                    *a = (f32::from(*a) * cov).round() as u8;
                }
            }
        }
    }
    out
}

fn draw_shelf_row(
    ui: &mut egui::Ui,
    item: &crate::shelf::ShelfItem,
    connected: bool,
) -> Option<CapsuleAction> {
    let mut action = None;
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::hover());
    let hovered = resp.hovered() || ui.rect_contains_pointer(rect);
    if hovered {
        ui.painter().rect_filled(rect, 9.0, c_glass_chip(true));
        ui.painter().rect_stroke(
            rect,
            9.0,
            Stroke::new(1.0_f32, c_glass_rim()),
            egui::StrokeKind::Inside,
        );
    }
    draw_file_icon(
        ui.painter(),
        Pos2::new(rect.left() + 14.0, rect.center().y),
        if item.missing {
            ACCENT_RED
        } else {
            c_primary()
        },
    );
    let right_w = if hovered { 72.0 } else { 12.0 };
    let text_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 28.0, rect.top() + 3.0),
        Pos2::new(
            (rect.right() - right_w).max(rect.left() + 60.0),
            rect.bottom() - 3.0,
        ),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(text_rect), |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add(
            egui::Label::new(
                RichText::new(truncate_chars(&item.name, 16))
                    .font(medium_font(12.0))
                    .color(if item.missing {
                        ACCENT_RED
                    } else {
                        c_primary()
                    }),
            )
            .truncate(),
        );
        let sub = if item.missing {
            "原文件已移动".into()
        } else if item.is_dir {
            "文件夹（暂存引用）".into()
        } else {
            super::human_size(item.size)
        };
        ui.label(RichText::new(sub).size(10.5).color(c_muted()));
    });
    if hovered {
        let act_rect = Rect::from_min_max(
            Pos2::new(rect.right() - 70.0, rect.top()),
            Pos2::new(rect.right() - 4.0, rect.bottom()),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(act_rect), |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                if tiny_vector_action(
                    ui,
                    ("rm_shelf", item.id),
                    "移出中转架（不删原文件）",
                    c_muted(),
                    ACCENT_RED,
                    draw_close_icon,
                ) {
                    crate::shelf::remove(item.id);
                }
                if connected && !item.missing && !item.is_dir && dark_pill_button(ui, "发送", true)
                {
                    action = Some(CapsuleAction::SendShelfFile(item.id));
                }
            });
        });
    }
    action
}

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

/// 纯函数：计算胶囊按指定停靠边与水平锚点比例在主显示器上的窗口位置与尺寸。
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
        let pad = (8.0 * scale).round();
        let span = (monitor_size.0 - w - pad * 2.0).max(0.0);
        let x = monitor_pos.0 + pad + (span * ratio).round();
        let y = match edge {
            CapsuleEdge::Top => monitor_pos.1 + (top_margin * scale).round(),
            CapsuleEdge::Bottom => {
                monitor_pos.1 + monitor_size.1 - h - (bottom_margin * scale).round()
            }
        };
        (x, y, w, h)
    } else {
        let mw = monitor_size.0 / scale;
        let mh = monitor_size.1 / scale;
        let mx = monitor_pos.0 / scale;
        let my = monitor_pos.1 / scale;
        let w = logical_size.0;
        let h = logical_size.1;
        let pad = 8.0;
        let span = (mw - w - pad * 2.0).max(0.0);
        let x = mx + pad + (span * ratio).round();
        let y = match edge {
            CapsuleEdge::Top => my + top_margin,
            CapsuleEdge::Bottom => my + mh - h - bottom_margin,
        };
        (x, y, w, h)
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
            badge: "来自对端".into(),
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
