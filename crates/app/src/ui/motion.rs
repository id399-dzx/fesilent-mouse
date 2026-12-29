//! 界面连续性动画底座：标准缓动曲线、可打断状态机、速度继承与系统“减弱动态效果”适配。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use egui::{Color32, Pos2, Rect, Stroke, Vec2};

use super::liquid_glass::LiquidGlassEngine;
use super::workspace::Side;

/// 桌面端选中胶囊移动时长（约 280ms，约为手机端 400–450ms 的 2/3）。
pub(super) const PILL_DURATION: f64 = 0.28;
/// 桌面端主内容区同侧入场时长。
pub(super) const CONTENT_DURATION: f64 = 0.26;
/// 桌面端设备工作空间布局重排与松手归位时长。
pub(super) const WORKSPACE_DURATION: f64 = 0.28;
/// 拖拽拾起/放下缩放手感时长。
pub(super) const DRAG_SCALE_DURATION: f64 = 0.14;
/// 状态色值与激活焦点平滑过渡时长。
pub(super) const STATUS_DURATION: f64 = 0.24;
/// 状态圆点每秒呼吸几次（约 1.8 秒一次）。
const BREATH_RATE: f64 = 0.55;
/// 没人动、状态也没变，再呼吸几次就停；一直呼吸要整个窗口不停重画。
const BREATHS: f64 = 5.0;
/// 呼吸很慢，每秒二十来帧和每帧都画看不出差别。
const BREATH_FRAME: Duration = Duration::from_millis(50);
/// 折叠面板平滑展开/收起时长。
pub(super) const COLLAPSE_DURATION: f64 = 0.24;
/// 模态弹窗自锚点展开/退回时长。
pub(super) const MODAL_DURATION: f64 = 0.24;
/// 进度条两次轮询采样间的平滑追帧时长。
pub(super) const PROGRESS_DURATION: f64 = 0.24;
/// 底部跳转共享记录页时的目标卡片轻高亮时长。
pub(super) const HIGHLIGHT_DURATION: f64 = 0.85;
/// 列表重排 FLIP 补位时长（模式 h）。
pub(super) const LIST_REFLOW_DURATION: f64 = 0.24;
/// 列表项交错补位间隔（25ms，位于规范 20–50ms 区间）。
pub(super) const LIST_STAGGER_SECS: f64 = 0.025;
/// 减弱动态效果下的纯淡入淡出时长（约 150ms）。
pub(super) const REDUCED_FADE_DURATION: f64 = 0.15;
/// 拖拽期间对端设备卡片缩小比例（桌面端克制缩放）。
pub(super) const DRAG_CARD_SCALE: f32 = 0.86;
/// 选中胶囊伸展峰值时的正交轴最大压缩比例（约 15%）。
const PILL_MAX_COMPRESSION: f32 = 0.15;
/// 系统减弱动态效果轮询间隔（秒），兼顾实时响应与零开销。
const REDUCED_MOTION_REFRESH_SECS: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Axis {
    Horizontal,
    Vertical,
}

/// 统一动效状态，保存在 App 生命周期内，避免散落临时状态。
pub(in crate::ui) struct MotionState {
    reduced_motion: bool,
    last_reduced_check: Option<f64>,
    pub(super) nav_pill: SlidingPill,
    pub(super) section_content: SectionMotion,
    pub(super) side_pill: SlidingPill,
    pub(super) control_mode_pill: SlidingPill,
    pub(super) sharing_pill: SlidingPill,
    pub(super) discovery_pill: SlidingPill,
    pub(super) preset_pill: SlidingPill,
    /// Phase 2：顶部状态胶囊形态、停靠边、剪贴板点击行为、保留周期与筛选胶囊。
    pub(super) capsule_mode_pill: SlidingPill,
    pub(super) theme_mode_pill: SlidingPill,
    pub(super) clip_retention_pill: SlidingPill,
    pub(super) clip_filter_pill: SlidingPill,
    /// 「我的设备」编辑区：方位与对齐方式（同一时间只展开一台设备）。
    pub(super) device_side_pill: SlidingPill,
    pub(super) device_align_pill: SlidingPill,
    pub(super) workspace: WorkspaceMotion,
    pub(super) local_focus: AnimatedScalar,
    pub(super) peer_focus: AnimatedScalar,
    pub(super) status: StatusMotion,
    pub(super) pairing_modal: ModalMotion,
    /// 对齐调整卡片（F-1067 二期）：自两台设备中间生长弹出。
    pub(super) align_modal: ModalMotion,
    pub(super) forget_modal: ModalMotion,
    pub(super) progress: ProgressMotion,
    pub(super) device_list: ListMotion,
    pub(super) clip_list: ListMotion,
    pub(super) glass: Arc<Mutex<LiquidGlassEngine>>,
}

impl MotionState {
    pub(in crate::ui) fn new() -> Self {
        Self {
            reduced_motion: query_prefers_reduced_motion(),
            last_reduced_check: None,
            nav_pill: SlidingPill::new(),
            section_content: SectionMotion::new(),
            side_pill: SlidingPill::new(),
            control_mode_pill: SlidingPill::new(),
            sharing_pill: SlidingPill::new(),
            discovery_pill: SlidingPill::new(),
            preset_pill: SlidingPill::new(),
            capsule_mode_pill: SlidingPill::new(),
            theme_mode_pill: SlidingPill::new(),
            clip_retention_pill: SlidingPill::new(),
            clip_filter_pill: SlidingPill::new(),
            device_side_pill: SlidingPill::new(),
            device_align_pill: SlidingPill::new(),
            workspace: WorkspaceMotion::new(),
            local_focus: AnimatedScalar::new(STATUS_DURATION),
            peer_focus: AnimatedScalar::new(STATUS_DURATION),
            status: StatusMotion::new(),
            pairing_modal: ModalMotion::new(),
            align_modal: ModalMotion::new(),
            forget_modal: ModalMotion::new(),
            progress: ProgressMotion::new(),
            device_list: ListMotion::new(),
            clip_list: ListMotion::new(),
            glass: Arc::new(Mutex::new(LiquidGlassEngine::new())),
        }
    }

    /// 按需刷新系统“减弱动态效果”开关，支持运行期间切换系统偏好即时生效。
    pub(super) fn prefers_reduced_motion(&mut self, now: f64) -> bool {
        let should_refresh = self
            .last_reduced_check
            .is_none_or(|last| (now - last).abs() >= REDUCED_MOTION_REFRESH_SECS);
        if should_refresh {
            self.reduced_motion = query_prefers_reduced_motion();
            self.last_reduced_check = Some(now);
        }
        self.reduced_motion
    }
}

fn query_prefers_reduced_motion() -> bool {
    if let Ok(value) = std::env::var("FESILENT_REDUCE_MOTION") {
        let normalized = value.trim().to_ascii_lowercase();
        if matches!(normalized.as_str(), "1" | "true" | "yes" | "on") {
            return true;
        }
        if matches!(normalized.as_str(), "0" | "false" | "no" | "off") {
            return false;
        }
    }
    #[cfg(target_os = "macos")]
    {
        ms_platform_macos::window::prefers_reduced_motion()
    }
    #[cfg(target_os = "windows")]
    {
        ms_platform_windows::window::prefers_reduced_motion()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        false
    }
}

/// 快起慢收标准连续过渡曲线：`cubic-bezier(0.32, 0.72, 0.0, 1.0)`。
pub(super) fn ease_continuity(t: f32) -> f32 {
    cubic_bezier(0.32, 0.72, 0.0, 1.0, t)
}

/// 同屏内部位移标准缓动：`ease-in-out`。
pub(super) fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

/// 求解一维三次贝塞尔曲线 `cubic-bezier(p1x, p1y, p2x, p2y)` 在进度 `x` 处的输出值。
pub(super) fn cubic_bezier(p1x: f32, p1y: f32, p2x: f32, p2y: f32, x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let sample_x = |u: f32| {
        let inv = 1.0 - u;
        3.0 * inv * inv * u * p1x + 3.0 * inv * u * u * p2x + u * u * u
    };
    let sample_dx = |u: f32| {
        let inv = 1.0 - u;
        3.0 * inv * inv * p1x + 6.0 * inv * u * (p2x - p1x) + 3.0 * u * u * (1.0 - p2x)
    };
    let sample_y = |u: f32| {
        let inv = 1.0 - u;
        3.0 * inv * inv * u * p1y + 3.0 * inv * u * u * p2y + u * u * u
    };

    let mut u = x;
    let mut lo = 0.0_f32;
    let mut hi = 1.0_f32;
    for _ in 0..8 {
        let err = sample_x(u) - x;
        if err.abs() < 1e-5 {
            break;
        }
        if err < 0.0 {
            lo = u;
        } else {
            hi = u;
        }
        let dx = sample_dx(u);
        if dx.abs() > 1e-5 {
            let candidate = u - err / dx;
            if candidate > lo && candidate < hi {
                u = candidate;
                continue;
            }
        }
        u = 0.5 * (lo + hi);
    }
    sample_y(u).clamp(0.0, 1.0)
}

/// 旧内容在前 25%–35% 进度淡出，防止新旧内容重叠产生重影。
#[allow(dead_code)]
pub(super) fn outgoing_alpha(t: f32) -> f32 {
    1.0 - (t.clamp(0.0, 1.0) / 0.30).clamp(0.0, 1.0)
}

/// 新内容在位移过半（45%–55%）后淡入。
pub(super) fn incoming_alpha(t: f32) -> f32 {
    ((t.clamp(0.0, 1.0) - 0.48) / 0.52).clamp(0.0, 1.0)
}

pub(super) fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub(super) fn lerp_pos2(a: Pos2, b: Pos2, t: f32) -> Pos2 {
    Pos2::new(lerp_f32(a.x, b.x, t), lerp_f32(a.y, b.y, t))
}

pub(super) fn lerp_rect(a: Rect, b: Rect, t: f32) -> Rect {
    Rect::from_min_max(lerp_pos2(a.min, b.min, t), lerp_pos2(a.max, b.max, t))
}

pub(super) fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| -> u8 {
        (f32::from(x) + (f32::from(y) - f32::from(x)) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color32::from_rgba_unmultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

pub(super) fn scale_rect_around_center(rect: Rect, scale: f32) -> Rect {
    Rect::from_center_size(rect.center(), rect.size() * scale)
}

#[derive(Clone, Copy, Debug)]
pub(super) struct PillFrame {
    pub rect: Rect,
    pub alpha: f32,
    pub animating: bool,
}

/// 模式 g：共享选中胶囊状态机（前缘先走、后缘跟进、伸展时正交轴压约 15%、可中途打断）。
pub(super) struct SlidingPill {
    active_key: Option<usize>,
    axis: Option<Axis>,
    last_container: Rect,
    from_rect: Rect,
    current_rect: Rect,
    start_time: f64,
    duration: f64,
    animating: bool,
    visibility: AnimatedScalar,
}

impl SlidingPill {
    pub(super) fn new() -> Self {
        Self {
            active_key: None,
            axis: None,
            last_container: Rect::NOTHING,
            from_rect: Rect::NOTHING,
            current_rect: Rect::NOTHING,
            start_time: 0.0,
            duration: PILL_DURATION,
            animating: false,
            visibility: AnimatedScalar::new(REDUCED_FADE_DURATION),
        }
    }

    /// 支持无选中态（例如预设切到「自定义」）的胶囊更新：失选时原地淡出，重选时原地淡入。
    pub(super) fn update_optional(
        &mut self,
        key: Option<usize>,
        target: Option<Rect>,
        container: Rect,
        axis: Axis,
        now: f64,
        reduced_motion: bool,
    ) -> PillFrame {
        match (key, target) {
            (Some(k), Some(rect)) => {
                let (vis, vis_anim) = self.visibility.update(1.0, now, false);
                let mut frame = self.update(k, rect, container, axis, now, reduced_motion);
                frame.alpha *= vis;
                frame.animating |= vis_anim;
                frame
            }
            _ => {
                let (vis, vis_anim) = self.visibility.update(0.0, now, false);
                let rect = if self.current_rect.is_finite() {
                    self.current_rect
                } else {
                    Rect::NOTHING
                };
                PillFrame {
                    rect,
                    alpha: vis,
                    animating: vis_anim,
                }
            }
        }
    }

    /// 更新胶囊状态。
    ///
    /// - 窗口缩放或宽窄断点切换（`axis` 或 `container` 尺寸变动而 `key` 未变）直接静默落位，不触发动画。
    /// - 动画中途切换 `key` 时从 `current_rect` 直接接管，禁止锁定点击。
    pub(super) fn update(
        &mut self,
        key: usize,
        target: Rect,
        container: Rect,
        axis: Axis,
        now: f64,
        reduced_motion: bool,
    ) -> PillFrame {
        let layout_changed = self.axis.is_some_and(|prev| prev != axis)
            || (self.last_container.is_finite()
                && ((self.last_container.width() - container.width()).abs() > 1.5
                    || (self.last_container.height() - container.height()).abs() > 1.5));

        if self.active_key.is_none() || (layout_changed && self.active_key == Some(key)) {
            self.active_key = Some(key);
            self.axis = Some(axis);
            self.last_container = container;
            self.from_rect = target;
            self.current_rect = target;
            self.animating = false;
            return PillFrame {
                rect: target,
                alpha: 1.0,
                animating: false,
            };
        }

        if self.active_key != Some(key) {
            self.active_key = Some(key);
            self.axis = Some(axis);
            self.last_container = container;
            self.from_rect = if layout_changed {
                target
            } else {
                self.current_rect
            };
            self.start_time = now;
            self.duration = if reduced_motion {
                REDUCED_FADE_DURATION
            } else {
                PILL_DURATION
            };
            self.animating = true;
        } else {
            self.last_container = container;
        }

        if !self.animating {
            self.current_rect = target;
            return PillFrame {
                rect: target,
                alpha: 1.0,
                animating: false,
            };
        }

        let raw_t = ((now - self.start_time) / self.duration).clamp(0.0, 1.0) as f32;
        if raw_t >= 1.0 {
            self.current_rect = target;
            self.from_rect = target;
            self.animating = false;
            return PillFrame {
                rect: target,
                alpha: 1.0,
                animating: false,
            };
        }

        if reduced_motion {
            self.current_rect = target;
            return PillFrame {
                rect: target,
                alpha: 0.25 + 0.75 * ease_in_out(raw_t),
                animating: true,
            };
        }

        let rect = stretch_pill_rect(self.from_rect, target, axis, raw_t);
        self.current_rect = rect;
        PillFrame {
            rect,
            alpha: 1.0,
            animating: true,
        }
    }
}

/// 计算选中胶囊的弹性伸展矩形：前缘先走、后缘跟进，峰值处垂直于运动轴压缩约 15%。
pub(super) fn stretch_pill_rect(from: Rect, to: Rect, axis: Axis, raw_t: f32) -> Rect {
    let raw_t = raw_t.clamp(0.0, 1.0);
    let t_lead = ease_continuity((raw_t * 1.18).min(1.0));
    let t_trail = ease_continuity(((raw_t - 0.14) / 0.86).clamp(0.0, 1.0));
    let t_mid = ease_continuity(raw_t);

    // 伸展量在首尾严格为 0，在行程中段达到峰值（约 0.36）
    let stretch = ((t_lead - t_trail).abs() / 0.36).clamp(0.0, 1.0);
    let ortho_scale = 1.0 - PILL_MAX_COMPRESSION * stretch;

    match axis {
        Axis::Horizontal => {
            let forward = to.center().x >= from.center().x;
            let (t_min, t_max) = if forward {
                (t_trail, t_lead)
            } else {
                (t_lead, t_trail)
            };
            let min_x = lerp_f32(from.min.x, to.min.x, t_min);
            let max_x = lerp_f32(from.max.x, to.max.x, t_max);
            let center_y = lerp_f32(from.center().y, to.center().y, t_mid);
            let half_h = 0.5 * lerp_f32(from.height(), to.height(), t_mid) * ortho_scale;
            Rect::from_min_max(
                Pos2::new(min_x.min(max_x), center_y - half_h),
                Pos2::new(min_x.max(max_x), center_y + half_h),
            )
        }
        Axis::Vertical => {
            let forward = to.center().y >= from.center().y;
            let (t_min, t_max) = if forward {
                (t_trail, t_lead)
            } else {
                (t_lead, t_trail)
            };
            let min_y = lerp_f32(from.min.y, to.min.y, t_min);
            let max_y = lerp_f32(from.max.y, to.max.y, t_max);
            let center_x = lerp_f32(from.center().x, to.center().x, t_mid);
            let half_w = 0.5 * lerp_f32(from.width(), to.width(), t_mid) * ortho_scale;
            Rect::from_min_max(
                Pos2::new(center_x - half_w, min_y.min(max_y)),
                Pos2::new(center_x + half_w, min_y.max(max_y)),
            )
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ContentFrame {
    pub offset: Vec2,
    pub alpha: f32,
    pub animating: bool,
}

/// 模式 g 配套：主视图内容从所选标签同侧轻滑入场；减弱动态效果下仅做约 150ms 淡入。
pub(super) struct SectionMotion {
    active_key: Option<usize>,
    direction: f32,
    axis: Axis,
    start_time: f64,
    duration: f64,
    animating: bool,
}

impl SectionMotion {
    pub(super) fn new() -> Self {
        Self {
            active_key: None,
            direction: 1.0,
            axis: Axis::Vertical,
            start_time: 0.0,
            duration: CONTENT_DURATION,
            animating: false,
        }
    }

    pub(super) fn update(
        &mut self,
        key: usize,
        axis: Axis,
        now: f64,
        reduced_motion: bool,
    ) -> ContentFrame {
        match self.active_key {
            None => {
                self.active_key = Some(key);
                self.axis = axis;
                return ContentFrame {
                    offset: Vec2::ZERO,
                    alpha: 1.0,
                    animating: false,
                };
            }
            Some(prev) if prev != key => {
                self.direction = if key > prev { 1.0 } else { -1.0 };
                self.active_key = Some(key);
                self.axis = axis;
                self.start_time = now;
                self.duration = if reduced_motion {
                    REDUCED_FADE_DURATION
                } else {
                    CONTENT_DURATION
                };
                self.animating = true;
            }
            Some(_) => {
                // 宽窄断点切换属于静态豁免，直接落位
                if self.axis != axis {
                    self.axis = axis;
                    self.animating = false;
                }
            }
        }

        if !self.animating {
            return ContentFrame {
                offset: Vec2::ZERO,
                alpha: 1.0,
                animating: false,
            };
        }

        let raw_t = ((now - self.start_time) / self.duration).clamp(0.0, 1.0) as f32;
        if raw_t >= 1.0 {
            self.animating = false;
            return ContentFrame {
                offset: Vec2::ZERO,
                alpha: 1.0,
                animating: false,
            };
        }

        if reduced_motion {
            return ContentFrame {
                offset: Vec2::ZERO,
                alpha: 0.2 + 0.8 * ease_in_out(raw_t),
                animating: true,
            };
        }

        let travel = 12.0 * (1.0 - ease_continuity(raw_t)) * self.direction;
        let offset = match self.axis {
            Axis::Horizontal => Vec2::new(travel, 0.0),
            Axis::Vertical => Vec2::new(0.0, travel),
        };
        let alpha = (0.18 + 0.82 * ease_continuity((raw_t * 1.35).min(1.0))).clamp(0.0, 1.0);
        ContentFrame {
            offset,
            alpha,
            animating: true,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct WorkspaceFrame {
    pub windows_rect: Rect,
    pub mac_rect: Rect,
    pub preview_rect: Option<Rect>,
    pub crossing_segment: [Pos2; 2],
    pub arrow_alpha: f32,
    pub animating: bool,
}

/// 模式 h + 手势连续性：设备工作空间拖拽缩放、松手速度继承归位、四向切换平滑重排。
pub(super) struct WorkspaceMotion {
    initialized: bool,
    last_side: Side,
    last_canvas_width: f32,
    dragging: bool,
    from_height: f32,
    target_height: f32,
    current_height: f32,
    height_start: f64,
    height_animating: bool,
    from_windows: Rect,
    current_windows: Rect,
    from_mac: Rect,
    current_mac: Rect,
    from_crossing: [Pos2; 2],
    current_crossing: [Pos2; 2],
    preview_rect: Option<Rect>,
    release_impulse: Vec2,
    drag_scale_from: f32,
    drag_scale_target: f32,
    drag_scale_current: f32,
    drag_scale_start: f64,
    drag_scale_animating: bool,
    last_pointer: Option<(Pos2, f64)>,
    drag_velocity: Vec2,
    transition_start: f64,
    transition_animating: bool,
}

impl WorkspaceMotion {
    pub(super) fn new() -> Self {
        Self {
            initialized: false,
            last_side: Side::Right,
            last_canvas_width: 0.0,
            dragging: false,
            from_height: 244.0,
            target_height: 244.0,
            current_height: 244.0,
            height_start: 0.0,
            height_animating: false,
            from_windows: Rect::NOTHING,
            current_windows: Rect::NOTHING,
            from_mac: Rect::NOTHING,
            current_mac: Rect::NOTHING,
            from_crossing: [Pos2::ZERO, Pos2::ZERO],
            current_crossing: [Pos2::ZERO, Pos2::ZERO],
            preview_rect: None,
            release_impulse: Vec2::ZERO,
            drag_scale_from: 1.0,
            drag_scale_target: 1.0,
            drag_scale_current: 1.0,
            drag_scale_start: 0.0,
            drag_scale_animating: false,
            last_pointer: None,
            drag_velocity: Vec2::ZERO,
            transition_start: 0.0,
            transition_animating: false,
        }
    }

    /// 计算画布高度：横竖方位切换时平滑过渡（支持中途打断）；窗口宽度变化或减弱动态效果时直接落位。
    pub(super) fn canvas_height(
        &mut self,
        target_side: Side,
        available_width: f32,
        now: f64,
        reduced_motion: bool,
    ) -> (f32, bool) {
        let target_height = if target_side.vertical() { 360.0 } else { 176.0 };
        if !self.initialized || reduced_motion {
            self.from_height = target_height;
            self.target_height = target_height;
            self.current_height = target_height;
            self.height_animating = false;
            return (target_height, false);
        }
        let width_resized = (self.last_canvas_width - available_width).abs() > 1.5;
        if width_resized
            && !self.height_animating
            && (self.target_height - target_height).abs() < 0.5
        {
            self.from_height = target_height;
            self.target_height = target_height;
            self.current_height = target_height;
            return (target_height, false);
        }
        if (self.target_height - target_height).abs() > 0.5 {
            self.from_height = self.current_height;
            self.target_height = target_height;
            self.height_start = now;
            self.height_animating = (self.current_height - target_height).abs() > 0.5;
        }
        if !self.height_animating {
            self.current_height = target_height;
            return (target_height, false);
        }
        let raw_t = ((now - self.height_start) / WORKSPACE_DURATION).clamp(0.0, 1.0) as f32;
        if raw_t >= 1.0 {
            self.current_height = target_height;
            self.from_height = target_height;
            self.height_animating = false;
            return (target_height, false);
        }
        self.current_height = lerp_f32(self.from_height, target_height, ease_continuity(raw_t));
        (self.current_height, true)
    }

    pub(super) fn begin_drag(&mut self, pointer: Option<Pos2>, now: f64, reduced_motion: bool) {
        self.dragging = true;
        self.transition_animating = false;
        self.release_impulse = Vec2::ZERO;
        self.drag_velocity = Vec2::ZERO;
        self.last_pointer = pointer.map(|p| (p, now));
        self.start_scale(
            if reduced_motion { 1.0 } else { DRAG_CARD_SCALE },
            now,
            reduced_motion,
        );
    }

    pub(super) fn end_drag(&mut self, target_side: Side, now: f64, reduced_motion: bool) {
        self.dragging = false;
        self.last_side = target_side;
        self.preview_rect = None;
        self.last_pointer = None;
        self.start_scale(1.0, now, reduced_motion);
        if reduced_motion {
            self.transition_animating = false;
            self.release_impulse = Vec2::ZERO;
            return;
        }
        self.from_windows = self.current_windows;
        self.from_mac = self.current_mac;
        self.from_crossing = self.current_crossing;
        // 将释放速度转成受限动量偏移，既继承手势速度又避免飞出画布
        let impulse = self.drag_velocity * 0.14;
        let max_len = 56.0;
        let len = impulse.length();
        self.release_impulse = if len > max_len && len > 1e-3 {
            impulse * (max_len / len)
        } else {
            impulse
        };
        self.drag_velocity = Vec2::ZERO;
        self.transition_start = now;
        self.transition_animating = true;
    }

    fn start_scale(&mut self, target: f32, now: f64, reduced_motion: bool) {
        if reduced_motion {
            self.drag_scale_from = target;
            self.drag_scale_target = target;
            self.drag_scale_current = target;
            self.drag_scale_animating = false;
            return;
        }
        self.drag_scale_from = self.drag_scale_current;
        self.drag_scale_target = target;
        self.drag_scale_start = now;
        self.drag_scale_animating = (self.drag_scale_current - target).abs() > 1e-3;
    }

    fn step_scale(&mut self, now: f64) -> bool {
        if !self.drag_scale_animating {
            self.drag_scale_current = self.drag_scale_target;
            return false;
        }
        let raw_t = ((now - self.drag_scale_start) / DRAG_SCALE_DURATION).clamp(0.0, 1.0) as f32;
        if raw_t >= 1.0 {
            self.drag_scale_current = self.drag_scale_target;
            self.drag_scale_animating = false;
            return false;
        }
        self.drag_scale_current = lerp_f32(
            self.drag_scale_from,
            self.drag_scale_target,
            ease_continuity(raw_t),
        );
        true
    }

    pub(super) fn interact_mac_rect(&self, fallback: Rect) -> Rect {
        if self.initialized && self.current_mac.is_finite() {
            self.current_mac
        } else {
            fallback
        }
    }

    /// 逐帧推进设备工作空间几何态。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn update(
        &mut self,
        canvas: Rect,
        target_side: Side,
        target_windows: Rect,
        target_mac: Rect,
        target_crossing: [Pos2; 2],
        drag_pointer: Option<Pos2>,
        preview_target_mac: Option<Rect>,
        now: f64,
        reduced_motion: bool,
    ) -> WorkspaceFrame {
        let width_resized =
            self.initialized && (self.last_canvas_width - canvas.width()).abs() > 1.5;

        if !self.initialized || reduced_motion {
            self.initialized = true;
            self.last_side = target_side;
            self.last_canvas_width = canvas.width();
            self.from_windows = target_windows;
            self.current_windows = target_windows;
            self.from_mac = target_mac;
            self.current_mac = target_mac;
            self.from_crossing = target_crossing;
            self.current_crossing = target_crossing;
            self.transition_animating = false;
            self.drag_scale_current = 1.0;
            self.drag_scale_animating = false;
            let mac_rect = if let Some(pointer) = drag_pointer {
                Rect::from_center_size(pointer, target_mac.size())
            } else {
                target_mac
            };
            return WorkspaceFrame {
                windows_rect: target_windows,
                mac_rect,
                preview_rect: preview_target_mac,
                crossing_segment: target_crossing,
                arrow_alpha: if !target_side.vertical() && drag_pointer.is_none() {
                    1.0
                } else {
                    0.0
                },
                animating: false,
            };
        }

        // 静态豁免：窗口缩放（宽度变化）且未处于方位切换动画中，直接落位
        if width_resized && self.last_side == target_side && !self.dragging {
            self.last_canvas_width = canvas.width();
            self.from_windows = target_windows;
            self.current_windows = target_windows;
            self.from_mac = target_mac;
            self.current_mac = target_mac;
            self.from_crossing = target_crossing;
            self.current_crossing = target_crossing;
            self.transition_animating = false;
        } else {
            self.last_canvas_width = canvas.width();
        }

        let scale_animating = self.step_scale(now);

        // 正在拖拽：1:1 跟随光标，柔和缩放卡片，并平滑滑动预览吸附框
        if self.dragging
            && let Some(pointer) = drag_pointer
        {
            if let Some((prev_pos, prev_time)) = self.last_pointer {
                let dt = (now - prev_time) as f32;
                if dt > 0.001 && dt < 0.25 {
                    let instant = (pointer - prev_pos) / dt;
                    self.drag_velocity = self.drag_velocity * 0.55 + instant * 0.45;
                }
            }
            self.last_pointer = Some((pointer, now));

            let dragged = scale_rect_around_center(
                Rect::from_center_size(pointer, target_mac.size()),
                self.drag_scale_current,
            );
            self.current_mac = dragged;
            self.current_windows = target_windows;
            self.current_crossing = target_crossing;

            let mut preview_animating = false;
            if let Some(preview_target) = preview_target_mac {
                let next_preview = match self.preview_rect {
                    Some(prev) => {
                        let blended = lerp_rect(prev, preview_target, 0.28);
                        if (blended.center() - preview_target.center()).length() > 0.6 {
                            preview_animating = true;
                            blended
                        } else {
                            preview_target
                        }
                    }
                    None => preview_target,
                };
                self.preview_rect = Some(next_preview);
            } else {
                self.preview_rect = None;
            }

            return WorkspaceFrame {
                windows_rect: self.current_windows,
                mac_rect: self.current_mac,
                preview_rect: self.preview_rect,
                crossing_segment: self.current_crossing,
                arrow_alpha: 0.0,
                animating: scale_animating || preview_animating,
            };
        }

        // 点击「左/上/右/下」按钮或应用布局方案触发的方位变化
        if self.last_side != target_side {
            self.last_side = target_side;
            self.from_windows = self.current_windows;
            self.from_mac = self.current_mac;
            self.from_crossing = self.current_crossing;
            self.release_impulse = Vec2::ZERO;
            self.transition_start = now;
            self.transition_animating = true;
        }

        if !self.transition_animating {
            self.current_windows = target_windows;
            self.current_mac = target_mac;
            self.current_crossing = target_crossing;
            return WorkspaceFrame {
                windows_rect: target_windows,
                mac_rect: target_mac,
                preview_rect: None,
                crossing_segment: target_crossing,
                arrow_alpha: if target_side.vertical() { 0.0 } else { 1.0 },
                animating: scale_animating || self.height_animating,
            };
        }

        let raw_t = ((now - self.transition_start) / WORKSPACE_DURATION).clamp(0.0, 1.0) as f32;
        if raw_t >= 1.0 {
            self.transition_animating = false;
            self.release_impulse = Vec2::ZERO;
            self.current_windows = target_windows;
            self.current_mac = target_mac;
            self.current_crossing = target_crossing;
            return WorkspaceFrame {
                windows_rect: target_windows,
                mac_rect: target_mac,
                preview_rect: None,
                crossing_segment: target_crossing,
                arrow_alpha: if target_side.vertical() { 0.0 } else { 1.0 },
                animating: scale_animating || self.height_animating,
            };
        }

        let eased = ease_continuity(raw_t);
        self.current_windows = lerp_rect(self.from_windows, target_windows, eased);
        // 动量包络在 raw_t=0 和 raw_t=1 均为 0，确保首尾帧无像素跳变
        let momentum = self.release_impulse * raw_t * (1.0 - raw_t).powi(2) * 1.8;
        let base_mac = lerp_rect(self.from_mac, target_mac, eased);
        self.current_mac = base_mac.translate(momentum);
        self.current_crossing = [
            lerp_pos2(self.from_crossing[0], target_crossing[0], eased),
            lerp_pos2(self.from_crossing[1], target_crossing[1], eased),
        ];

        let arrow_alpha = if target_side.vertical() {
            0.0
        } else {
            incoming_alpha(raw_t)
        };

        WorkspaceFrame {
            windows_rect: self.current_windows,
            mac_rect: self.current_mac,
            preview_rect: None,
            crossing_segment: self.current_crossing,
            arrow_alpha,
            animating: true,
        }
    }
}

/// 通用可打断标量插值器（用于边框激活权重、透明度、进度条平滑追帧等）。
pub(super) struct AnimatedScalar {
    initialized: bool,
    from: f32,
    target: f32,
    current: f32,
    start_time: f64,
    duration: f64,
    animating: bool,
}

impl AnimatedScalar {
    pub(super) fn new(duration: f64) -> Self {
        Self {
            initialized: false,
            from: 0.0,
            target: 0.0,
            current: 0.0,
            start_time: 0.0,
            duration,
            animating: false,
        }
    }

    pub(super) fn update(&mut self, target: f32, now: f64, instant: bool) -> (f32, bool) {
        if !self.initialized || instant {
            self.initialized = true;
            self.from = target;
            self.target = target;
            self.current = target;
            self.animating = false;
            return (target, false);
        }
        if (self.target - target).abs() > 1e-4 {
            self.from = self.current;
            self.target = target;
            self.start_time = now;
            self.animating = (self.current - target).abs() > 1e-4;
        }
        if !self.animating {
            self.current = target;
            return (target, false);
        }
        let raw_t = ((now - self.start_time) / self.duration).clamp(0.0, 1.0) as f32;
        if raw_t >= 1.0 {
            self.current = target;
            self.from = target;
            self.animating = false;
            return (target, false);
        }
        self.current = lerp_f32(self.from, target, ease_in_out(raw_t));
        (self.current, true)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct StatusFrame {
    pub dot_color: Color32,
    pub pulse_radius: Option<f32>,
    pub pulse_alpha: f32,
    pub text_alpha: f32,
    /// 过多久再画下一帧；不用再画就没有。
    pub next_frame: Option<Duration>,
}

/// 条目 4：连接状态指示点色值插值、温和呼吸光环与文案柔和切换。
pub(super) struct StatusMotion {
    initialized: bool,
    from_color: Color32,
    target_color: Color32,
    current_color: Color32,
    color_start: f64,
    color_animating: bool,
    last_title: String,
    text_start: f64,
    text_animating: bool,
    /// 这一阵呼吸从什么时候开始，一共几次。
    breath_from: f64,
    breaths: f64,
    pulsing: bool,
}

impl StatusMotion {
    pub(super) fn new() -> Self {
        Self {
            initialized: false,
            from_color: Color32::TRANSPARENT,
            target_color: Color32::TRANSPARENT,
            current_color: Color32::TRANSPARENT,
            color_start: 0.0,
            color_animating: false,
            last_title: String::new(),
            text_start: 0.0,
            text_animating: false,
            breath_from: 0.0,
            breaths: 0.0,
            pulsing: false,
        }
    }

    /// `touched`：用户刚在窗口里动过鼠标或键盘。
    pub(super) fn update(
        &mut self,
        title: &str,
        target_color: Color32,
        pulsing: bool,
        touched: bool,
        now: f64,
        reduced_motion: bool,
    ) -> StatusFrame {
        let breathed = (now - self.breath_from) * BREATH_RATE;
        let resting = breathed >= self.breaths;
        // 不看标题：一直连不上时，标题会在「搜索」和「连接」之间来回换。
        let begins = pulsing && !self.pulsing;
        self.pulsing = pulsing;
        if touched || begins {
            // 停着就从最小的圈开始，正呼吸着就接着来；都在一次呼完时停，圈已经淡没了。
            if resting {
                self.breath_from = now;
                self.breaths = BREATHS;
            } else {
                self.breaths = breathed.floor() + BREATHS;
            }
        }
        let breathed = (now - self.breath_from) * BREATH_RATE;
        let breathing = pulsing && !reduced_motion && breathed < self.breaths;
        if !self.initialized {
            self.initialized = true;
            self.from_color = target_color;
            self.target_color = target_color;
            self.current_color = target_color;
            self.last_title = title.to_owned();
            return StatusFrame {
                dot_color: target_color,
                pulse_radius: None,
                pulse_alpha: 0.0,
                text_alpha: 1.0,
                next_frame: breathing.then_some(BREATH_FRAME),
            };
        }

        if self.target_color != target_color {
            self.from_color = self.current_color;
            self.target_color = target_color;
            self.color_start = now;
            self.color_animating = !reduced_motion;
            if reduced_motion {
                self.current_color = target_color;
            }
        }

        if self.last_title != title {
            self.last_title.clear();
            self.last_title.push_str(title);
            self.text_start = now;
            self.text_animating = true;
        }

        if self.color_animating {
            let raw_t = ((now - self.color_start) / STATUS_DURATION).clamp(0.0, 1.0) as f32;
            if raw_t >= 1.0 {
                self.current_color = self.target_color;
                self.color_animating = false;
            } else {
                self.current_color =
                    lerp_color(self.from_color, self.target_color, ease_in_out(raw_t));
            }
        }

        let text_alpha = if self.text_animating {
            let duration = if reduced_motion {
                REDUCED_FADE_DURATION
            } else {
                0.20
            };
            let raw_t = ((now - self.text_start) / duration).clamp(0.0, 1.0) as f32;
            if raw_t >= 1.0 {
                self.text_animating = false;
                1.0
            } else {
                0.22 + 0.78 * ease_in_out(raw_t)
            }
        } else {
            1.0
        };

        let (pulse_radius, pulse_alpha) = if breathing {
            // 温和低频呼吸，避免刺眼闪烁
            let cycle = breathed.fract() as f32;
            let eased = ease_continuity(cycle);
            (Some(4.0 + 5.5 * eased), 0.34 * (1.0 - eased))
        } else {
            (None, 0.0)
        };

        StatusFrame {
            dot_color: self.current_color,
            pulse_radius,
            pulse_alpha,
            text_alpha,
            next_frame: if self.color_animating || self.text_animating {
                Some(Duration::ZERO)
            } else {
                breathing.then_some(BREATH_FRAME)
            },
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct CollapsingMemory {
    open: bool,
    from: f32,
    progress: f32,
    start_time: f64,
    animating: bool,
    measured_height: f32,
}

/// 条目 5（模式 f）：平滑折叠面板，支持旋转箭头、高度裁剪过渡、内容轻移淡入与减弱动态效果降级。
/// 可带右侧摘要胶囊，收起态仍一眼可见当前配置。
#[allow(clippy::too_many_arguments)]
pub(super) fn animated_collapsing_with_summary(
    ui: &mut egui::Ui,
    id: egui::Id,
    title: &str,
    summary: Option<&str>,
    default_open: bool,
    force_open: Option<bool>,
    reduced_motion: bool,
    body: impl FnOnce(&mut egui::Ui),
) {
    let now = ui.ctx().input(|input| input.time);
    let mut state = ui.ctx().data_mut(|data| {
        data.get_temp::<CollapsingMemory>(id).unwrap_or_else(|| {
            let initial = if default_open { 1.0 } else { 0.0 };
            CollapsingMemory {
                open: default_open,
                from: initial,
                progress: initial,
                start_time: now,
                animating: false,
                measured_height: 0.0,
            }
        })
    });

    if let Some(target_open) = force_open
        && state.open != target_open
    {
        state.open = target_open;
        state.from = state.progress;
        state.start_time = now;
        state.animating = true;
    }

    // 绘制统一风格的可点击折叠头（热区静止，箭头、标题与右侧摘要严格垂直居中）
    let header_response = ui
        .allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 28.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (arrow_rect, arrow_resp) =
                    ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::click());
                let label_resp = ui.add(
                    egui::Label::new(super::theme::medium_text(title, 15.0))
                        .sense(egui::Sense::click()),
                );
                let combined = arrow_resp.union(label_resp);
                let hovered = combined.hovered();
                let angle = state.progress * std::f32::consts::FRAC_PI_2;
                let c = arrow_rect.center();
                let rot = |v: Vec2| {
                    let (s, cs) = angle.sin_cos();
                    c + Vec2::new(v.x * cs - v.y * s, v.x * s + v.y * cs)
                };
                let p1 = rot(Vec2::new(-2.2, -4.0));
                let p2 = rot(Vec2::new(2.4, 0.0));
                let p3 = rot(Vec2::new(-2.2, 4.0));
                let stroke_color = if hovered {
                    super::theme::PURPLE
                } else {
                    super::theme::MUTED
                };
                ui.painter()
                    .line_segment([p1, p2], Stroke::new(1.6_f32, stroke_color));
                ui.painter()
                    .line_segment([p2, p3], Stroke::new(1.6_f32, stroke_color));
                if let Some(summary_text) = summary {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        super::theme::tag_pill(
                            ui,
                            summary_text,
                            super::theme::MUTED,
                            super::theme::TRACK,
                        );
                    });
                }
                combined.on_hover_cursor(egui::CursorIcon::PointingHand)
            },
        )
        .inner;

    if header_response.clicked() {
        state.open = !state.open;
        state.from = state.progress;
        state.start_time = now;
        state.animating = true;
    }

    let target = if state.open { 1.0 } else { 0.0 };
    if state.animating {
        let duration = if reduced_motion {
            REDUCED_FADE_DURATION
        } else {
            COLLAPSE_DURATION
        };
        let raw_t = ((now - state.start_time) / duration).clamp(0.0, 1.0) as f32;
        if raw_t >= 1.0 {
            state.progress = target;
            state.from = target;
            state.animating = false;
        } else {
            let curve = if reduced_motion {
                ease_in_out(raw_t)
            } else {
                ease_continuity(raw_t)
            };
            state.progress = lerp_f32(state.from, target, curve);
        }
    } else {
        state.progress = target;
    }

    if state.progress > 0.002 {
        ui.add_space(6.0 * state.progress);
        if reduced_motion || state.progress >= 0.998 {
            let resp = ui.scope(|ui| {
                if state.progress < 0.998 {
                    ui.multiply_opacity(state.progress);
                }
                ui.indent(id.with("body_indent"), body);
            });
            let measured = resp.response.rect.height();
            if measured > 1.0 {
                state.measured_height = measured;
            }
        } else {
            let available_w = ui.available_width();
            let visible_h = if state.measured_height > 1.0 {
                (state.measured_height * state.progress).max(1.0)
            } else {
                1.0
            };
            let (slot_rect, _) =
                ui.allocate_exact_size(Vec2::new(available_w, visible_h), egui::Sense::hover());
            let content_max = Rect::from_min_size(
                slot_rect.min,
                Vec2::new(available_w, state.measured_height.max(1200.0)),
            );
            let slide_y = -8.0 * (1.0 - state.progress);
            let body_alpha = ((state.progress - 0.15) / 0.85).clamp(0.0, 1.0);
            let child_resp = ui.scope_builder(
                egui::UiBuilder::new()
                    .id_salt(id.with("body_clip"))
                    .max_rect(content_max),
                |ui| {
                    ui.set_clip_rect(ui.clip_rect().intersect(slot_rect));
                    ui.with_visual_transform(
                        egui::emath::TSTransform::from_translation(Vec2::new(0.0, slide_y)),
                        |ui| {
                            ui.multiply_opacity(body_alpha);
                            ui.indent(id.with("body_indent"), body);
                        },
                    );
                },
            );
            let measured = child_resp.response.rect.height();
            if measured > 1.0 {
                state.measured_height = measured;
            }
        }
    }

    if state.animating {
        ui.ctx().request_repaint();
    }
    ui.ctx().data_mut(|data| data.insert_temp(id, state));
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ModalFrame {
    pub visible: bool,
    pub backdrop_alpha: f32,
    pub content_alpha: f32,
    pub scale: f32,
    pub offset: Vec2,
    pub animating: bool,
}

/// 条目 7（模式 b + f）：模态弹窗自锚点平滑生长与原路退回，支持中途打断与减弱动态效果。
pub(super) struct ModalMotion {
    open: bool,
    from: f32,
    progress: f32,
    start_time: f64,
    animating: bool,
    anchor: Option<Pos2>,
}

impl ModalMotion {
    pub(super) fn new() -> Self {
        Self {
            open: false,
            from: 0.0,
            progress: 0.0,
            start_time: 0.0,
            animating: false,
            anchor: None,
        }
    }

    pub(super) fn set_anchor(&mut self, anchor: Pos2) {
        self.anchor = Some(anchor);
    }

    pub(super) fn update(
        &mut self,
        open: bool,
        screen_center: Pos2,
        now: f64,
        reduced_motion: bool,
    ) -> ModalFrame {
        if self.open != open {
            self.open = open;
            self.from = self.progress;
            self.start_time = now;
            self.animating = true;
        }

        let target = if open { 1.0 } else { 0.0 };
        if self.animating {
            let duration = if reduced_motion {
                REDUCED_FADE_DURATION
            } else {
                MODAL_DURATION
            };
            let raw_t = ((now - self.start_time) / duration).clamp(0.0, 1.0) as f32;
            if raw_t >= 1.0 {
                self.progress = target;
                self.from = target;
                self.animating = false;
            } else {
                let curve = if reduced_motion {
                    ease_in_out(raw_t)
                } else {
                    ease_continuity(raw_t)
                };
                self.progress = lerp_f32(self.from, target, curve);
            }
        } else {
            self.progress = target;
        }

        if self.progress <= 0.002 && !open {
            return ModalFrame {
                visible: false,
                backdrop_alpha: 0.0,
                content_alpha: 0.0,
                scale: 1.0,
                offset: Vec2::ZERO,
                animating: false,
            };
        }

        if reduced_motion {
            return ModalFrame {
                visible: true,
                backdrop_alpha: self.progress,
                content_alpha: self.progress,
                scale: 1.0,
                offset: Vec2::ZERO,
                animating: self.animating,
            };
        }

        let raw_anchor_delta = self
            .anchor
            .map(|anchor| anchor - screen_center)
            .unwrap_or(Vec2::new(0.0, 18.0));
        // 限制桌面端最大位移幅度，保持自锚点生长的指向感但不致晃眼
        let max_travel = 140.0;
        let len = raw_anchor_delta.length();
        let clamped_delta = if len > max_travel && len > 1e-3 {
            raw_anchor_delta * (max_travel / len)
        } else {
            raw_anchor_delta
        };

        ModalFrame {
            visible: true,
            backdrop_alpha: self.progress,
            content_alpha: ((self.progress - 0.12) / 0.88).clamp(0.0, 1.0),
            scale: lerp_f32(0.90, 1.0, self.progress),
            offset: clamped_delta * (1.0 - self.progress),
            animating: self.animating,
        }
    }
}

/// 条目 8（模式 c + e）：底部与传输中心进度平滑追帧 + 跳转轻高亮。
pub(super) struct ProgressMotion {
    footer: AnimatedScalar,
    items: HashMap<u64, AnimatedScalar>,
    transfer_highlight_start: Option<f64>,
}

impl ProgressMotion {
    pub(super) fn new() -> Self {
        Self {
            footer: AnimatedScalar::new(PROGRESS_DURATION),
            items: HashMap::new(),
            transfer_highlight_start: None,
        }
    }

    pub(super) fn update_footer(
        &mut self,
        fraction: f32,
        now: f64,
        reduced_motion: bool,
    ) -> (f32, bool) {
        self.footer
            .update(fraction.clamp(0.0, 1.0), now, reduced_motion)
    }

    pub(super) fn update_item(
        &mut self,
        id: u64,
        fraction: f32,
        now: f64,
        reduced_motion: bool,
    ) -> (f32, bool) {
        let scalar = self
            .items
            .entry(id)
            .or_insert_with(|| AnimatedScalar::new(PROGRESS_DURATION));
        scalar.update(fraction.clamp(0.0, 1.0), now, reduced_motion)
    }

    pub(super) fn retain_items(&mut self, active_ids: &[u64]) {
        self.items.retain(|id, _| active_ids.contains(id));
    }

    pub(super) fn trigger_transfer_highlight(&mut self, now: f64) {
        self.transfer_highlight_start = Some(now);
    }

    pub(super) fn transfer_highlight_alpha(
        &mut self,
        now: f64,
        reduced_motion: bool,
    ) -> (f32, bool) {
        let Some(start) = self.transfer_highlight_start else {
            return (0.0, false);
        };
        let duration = if reduced_motion {
            REDUCED_FADE_DURATION * 2.0
        } else {
            HIGHLIGHT_DURATION
        };
        let raw_t = ((now - start) / duration).clamp(0.0, 1.0) as f32;
        if raw_t >= 1.0 {
            self.transfer_highlight_start = None;
            return (0.0, false);
        }
        // 前 20% 迅速亮起，随后柔和消退，指示从底部栏承接而来的文件传输卡片
        let alpha = if raw_t < 0.2 {
            ease_in_out(raw_t / 0.2)
        } else {
            1.0 - ease_in_out((raw_t - 0.2) / 0.8)
        };
        (alpha, true)
    }
}

/// 底部提示条的柔和淡入与到期前淡出透明度（总时长 `total_secs` 秒）。
pub(super) fn notice_alpha(elapsed_secs: f32, total_secs: f32) -> (f32, bool) {
    if elapsed_secs < 0.0 || elapsed_secs >= total_secs {
        return (0.0, false);
    }
    const FADE_IN: f32 = 0.18;
    const FADE_OUT: f32 = 0.28;
    if elapsed_secs < FADE_IN {
        (ease_in_out(elapsed_secs / FADE_IN), true)
    } else if elapsed_secs > total_secs - FADE_OUT {
        let remain = ((total_secs - elapsed_secs) / FADE_OUT).clamp(0.0, 1.0);
        (ease_in_out(remain), true)
    } else {
        (1.0, false)
    }
}

#[derive(Clone, Copy, Debug)]
struct RevealMemory {
    open: bool,
    from: f32,
    progress: f32,
    start_time: f64,
    animating: bool,
    measured_height: f32,
}

/// 条目 9（模式 f）：内联面板平滑展开/收起（用于二次确认条、内联操作提示等）。
pub(super) fn animated_reveal(
    ui: &mut egui::Ui,
    id: egui::Id,
    open: bool,
    reduced_motion: bool,
    body: impl FnOnce(&mut egui::Ui),
) {
    let now = ui.ctx().input(|input| input.time);
    let mut state = ui.ctx().data_mut(|data| {
        data.get_temp::<RevealMemory>(id).unwrap_or_else(|| {
            let initial = if open { 1.0 } else { 0.0 };
            RevealMemory {
                open,
                from: initial,
                progress: initial,
                start_time: now,
                animating: false,
                measured_height: 0.0,
            }
        })
    });

    if state.open != open {
        state.open = open;
        state.from = state.progress;
        state.start_time = now;
        state.animating = true;
    }

    let target = if open { 1.0 } else { 0.0 };
    if state.animating {
        let duration = if reduced_motion {
            REDUCED_FADE_DURATION
        } else {
            0.22
        };
        let raw_t = ((now - state.start_time) / duration).clamp(0.0, 1.0) as f32;
        if raw_t >= 1.0 {
            state.progress = target;
            state.from = target;
            state.animating = false;
        } else {
            let curve = if reduced_motion {
                ease_in_out(raw_t)
            } else {
                ease_continuity(raw_t)
            };
            state.progress = lerp_f32(state.from, target, curve);
        }
    } else {
        state.progress = target;
    }

    if state.progress > 0.002 {
        if reduced_motion || state.progress >= 0.998 {
            let resp = ui.scope(|ui| {
                if state.progress < 0.998 {
                    ui.multiply_opacity(state.progress);
                }
                body(ui);
            });
            let measured = resp.response.rect.height();
            if measured > 1.0 {
                state.measured_height = measured;
            }
        } else {
            let available_w = ui.available_width();
            let visible_h = if state.measured_height > 1.0 {
                (state.measured_height * state.progress).max(1.0)
            } else {
                1.0
            };
            let (slot_rect, _) =
                ui.allocate_exact_size(Vec2::new(available_w, visible_h), egui::Sense::hover());
            let content_max = Rect::from_min_size(
                slot_rect.min,
                Vec2::new(available_w, state.measured_height.max(400.0)),
            );
            let slide_y = -6.0 * (1.0 - state.progress);
            let alpha = ((state.progress - 0.12) / 0.88).clamp(0.0, 1.0);
            let child_resp = ui.scope_builder(
                egui::UiBuilder::new()
                    .id_salt(id.with("reveal_clip"))
                    .max_rect(content_max),
                |ui| {
                    ui.set_clip_rect(ui.clip_rect().intersect(slot_rect));
                    ui.with_visual_transform(
                        egui::emath::TSTransform::from_translation(Vec2::new(0.0, slide_y)),
                        |ui| {
                            ui.multiply_opacity(alpha);
                            body(ui);
                        },
                    );
                },
            );
            let measured = child_resp.response.rect.height();
            if measured > 1.0 {
                state.measured_height = measured;
            }
        }
    }

    if state.animating {
        ui.ctx().request_repaint();
    }
    ui.ctx().data_mut(|data| data.insert_temp(id, state));
}

#[derive(Clone, Copy, Debug)]
struct ListItemState {
    last_rel_y: f32,
    offset_from: f32,
    offset_current: f32,
    offset_start: f64,
    offset_delay: f64,
    offset_animating: bool,
    entry_start: Option<f64>,
    entry_animating: bool,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ListItemFrame {
    pub offset_y: f32,
    pub alpha: f32,
}

/// 条目 9 & 10（模式 h）：基于容器相对 Y 坐标的 FLIP 列表补位与新条目入场状态机。
///
/// 使用 `item_y - list_origin_y` 天然免疫滚动条滚动，并在容器宽度变化时静态豁免。
pub(super) struct ListMotion {
    initialized: bool,
    was_empty: bool,
    empty_fade_start: Option<f64>,
    last_width: f32,
    width_resized: bool,
    frame_animating: bool,
    items: HashMap<String, ListItemState>,
}

impl ListMotion {
    pub(super) fn new() -> Self {
        Self {
            initialized: false,
            was_empty: true,
            empty_fade_start: None,
            last_width: 0.0,
            width_resized: false,
            frame_animating: false,
            items: HashMap::new(),
        }
    }

    pub(super) fn begin_frame(&mut self, list_width: f32, is_empty: bool, now: f64) {
        self.frame_animating = false;
        self.width_resized = self.initialized && (self.last_width - list_width).abs() > 1.5;
        self.last_width = list_width;
        if self.initialized && !self.was_empty && is_empty {
            self.empty_fade_start = Some(now);
        } else if !is_empty {
            self.empty_fade_start = None;
        }
        self.was_empty = is_empty;
    }

    pub(super) fn empty_alpha(&mut self, now: f64, reduced_motion: bool) -> f32 {
        let Some(start) = self.empty_fade_start else {
            return 1.0;
        };
        let duration = if reduced_motion {
            REDUCED_FADE_DURATION
        } else {
            0.20
        };
        let raw_t = ((now - start) / duration).clamp(0.0, 1.0) as f32;
        if raw_t >= 1.0 {
            self.empty_fade_start = None;
            1.0
        } else {
            self.frame_animating = true;
            ease_in_out(raw_t)
        }
    }

    pub(super) fn item_frame(
        &mut self,
        key: &str,
        rel_y: f32,
        row_index: usize,
        now: f64,
        reduced_motion: bool,
    ) -> ListItemFrame {
        if !self.initialized {
            self.items.insert(
                key.to_owned(),
                ListItemState {
                    last_rel_y: rel_y,
                    offset_from: 0.0,
                    offset_current: 0.0,
                    offset_start: now,
                    offset_delay: 0.0,
                    offset_animating: false,
                    entry_start: None,
                    entry_animating: false,
                },
            );
            return ListItemFrame {
                offset_y: 0.0,
                alpha: 1.0,
            };
        }

        let item = self
            .items
            .entry(key.to_owned())
            .or_insert_with(|| ListItemState {
                last_rel_y: rel_y,
                offset_from: if reduced_motion { 0.0 } else { -6.0 },
                offset_current: if reduced_motion { 0.0 } else { -6.0 },
                offset_start: now,
                offset_delay: 0.0,
                offset_animating: !reduced_motion,
                entry_start: Some(now),
                entry_animating: true,
            });

        if self.width_resized {
            item.last_rel_y = rel_y;
            item.offset_from = 0.0;
            item.offset_current = 0.0;
            item.offset_animating = false;
        } else if (item.last_rel_y - rel_y).abs() > 1.5 {
            if reduced_motion {
                item.last_rel_y = rel_y;
                item.offset_from = 0.0;
                item.offset_current = 0.0;
                item.offset_animating = false;
            } else {
                // FLIP：从当前视觉坐标平稳滑向新坐标（可中途打断）
                let visual_prev_y = item.last_rel_y + item.offset_current;
                let delta = (visual_prev_y - rel_y).clamp(-220.0, 220.0);
                item.last_rel_y = rel_y;
                item.offset_from = delta;
                item.offset_current = delta;
                item.offset_start = now;
                item.offset_delay = (row_index.min(4) as f64) * LIST_STAGGER_SECS;
                item.offset_animating = delta.abs() > 0.5;
            }
        } else {
            item.last_rel_y = rel_y;
        }

        if item.offset_animating {
            let elapsed = now - item.offset_start - item.offset_delay;
            if elapsed <= 0.0 {
                item.offset_current = item.offset_from;
            } else {
                let raw_t = (elapsed / LIST_REFLOW_DURATION).clamp(0.0, 1.0) as f32;
                if raw_t >= 1.0 {
                    item.offset_current = 0.0;
                    item.offset_from = 0.0;
                    item.offset_animating = false;
                } else {
                    item.offset_current = lerp_f32(item.offset_from, 0.0, ease_in_out(raw_t));
                }
            }
        }

        let alpha = if item.entry_animating
            && let Some(start) = item.entry_start
        {
            let duration = if reduced_motion {
                REDUCED_FADE_DURATION
            } else {
                0.22
            };
            let raw_t = ((now - start) / duration).clamp(0.0, 1.0) as f32;
            if raw_t >= 1.0 {
                item.entry_animating = false;
                item.entry_start = None;
                1.0
            } else {
                ease_in_out(raw_t)
            }
        } else {
            1.0
        };

        let animating = item.offset_animating || item.entry_animating;
        self.frame_animating |= animating;
        ListItemFrame {
            offset_y: item.offset_current,
            alpha,
        }
    }

    pub(super) fn end_frame(&mut self, active_keys: &[String]) -> bool {
        self.initialized = true;
        self.items
            .retain(|key, _| active_keys.iter().any(|active| active == key));
        self.frame_animating
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 每 50 毫秒看一眼，返回停下的时刻和停下前那一帧的圈有多浓。
    fn watch_pulse(status: &mut StatusMotion, title: &str, from: f64) -> Option<(f64, f32)> {
        let mut last = 0.0;
        for step in 0..600 {
            let now = from + f64::from(step) * 0.05;
            let frame = status.update(title, Color32::RED, true, false, now, false);
            if frame.next_frame.is_none() {
                assert!(frame.pulse_radius.is_none(), "停下以后不能留着半个圈");
                return Some((now - from, last));
            }
            last = frame.pulse_alpha;
        }
        None
    }

    #[test]
    fn 呼吸动画没人动就停而且不会突然消失() {
        let mut status = StatusMotion::new();
        let Some((after, last)) = watch_pulse(&mut status, "正在搜索设备", 100.0) else {
            panic!("一直没停");
        };
        assert!((5.0..=15.0).contains(&after), "{after} 秒后停下");
        assert!(last < 0.02, "停下前还有 {last}");

        // 动一下鼠标，或者状态变了，再呼吸一阵；从最小的圈开始。
        let frame = status.update("正在搜索设备", Color32::RED, true, true, 200.0, false);
        assert!(frame.pulse_radius.is_some_and(|radius| radius < 4.5));
        assert!(watch_pulse(&mut status, "正在搜索设备", 200.0).is_some());
        let _ = status.update("设备已连接", Color32::GREEN, false, false, 300.0, false);
        let frame = status.update("连接中断", Color32::RED, true, false, 400.0, false);
        assert!(frame.pulse_radius.is_some());
    }

    #[test]
    fn 一直连不上时标题来回换也会停() {
        let mut status = StatusMotion::new();
        for second in 0..60 {
            let title = ["正在搜索设备", "正在连接设备"][second / 5 % 2];
            let now = second as f64;
            let frame = status.update(title, Color32::RED, true, false, now, false);
            assert!(
                second < 15 || frame.pulse_radius.is_none(),
                "第 {second} 秒"
            );
        }
    }

    #[test]
    fn 呼吸动画每秒最多二十来帧() {
        let mut status = StatusMotion::new();
        let _ = status.update("正在搜索设备", Color32::RED, true, true, 1.0, false);
        let frame = status.update("正在搜索设备", Color32::RED, true, true, 1.5, false);
        assert!(frame.pulse_radius.is_some());
        assert!(frame.next_frame >= Some(Duration::from_millis(40)));

        // 换字、换颜色只有一瞬间，照样每帧都画。
        let frame = status.update("设备已连接", Color32::GREEN, false, false, 1.6, false);
        assert_eq!(frame.next_frame, Some(Duration::ZERO));
        let _ = status.update("设备已连接", Color32::GREEN, false, false, 9.0, false);
        let frame = status.update("设备已连接", Color32::GREEN, false, false, 9.1, false);
        assert_eq!(frame.next_frame, None);
    }

    #[test]
    fn 连续曲线首尾精确且单调递增() {
        assert_eq!(ease_continuity(0.0), 0.0);
        assert_eq!(ease_continuity(1.0), 1.0);
        let mut prev = 0.0;
        for step in 1..=20 {
            let t = step as f32 / 20.0;
            let val = ease_continuity(t);
            assert!(val >= prev, "t={t} 时曲线非单调: {val} < {prev}");
            prev = val;
        }
        // 快起慢收：中点进度应明显高于线性 0.5
        assert!(ease_continuity(0.5) > 0.7);
    }

    #[test]
    fn 胶囊伸展首尾无跳变且中段存在正交压缩() {
        let from = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(140.0, 40.0));
        let to = Rect::from_min_size(Pos2::new(10.0, 100.0), Vec2::new(140.0, 40.0));
        let start = stretch_pill_rect(from, to, Axis::Vertical, 0.0);
        let mid = stretch_pill_rect(from, to, Axis::Vertical, 0.32);
        let end = stretch_pill_rect(from, to, Axis::Vertical, 1.0);
        assert!((start.min - from.min).length() < 1e-3);
        assert!((start.max - from.max).length() < 1e-3);
        assert!((end.min - to.min).length() < 1e-3);
        assert!((end.max - to.max).length() < 1e-3);
        // 途中垂直轴伸长、正交宽轴轻微压缩但不超过 15%
        assert!(mid.height() > from.height());
        assert!(mid.width() < from.width());
        assert!(mid.width() >= from.width() * (1.0 - PILL_MAX_COMPRESSION - 0.001));
    }

    #[test]
    fn 胶囊支持中途打断且减弱动态效果下零位移() {
        let container = Rect::from_min_size(Pos2::ZERO, Vec2::new(182.0, 400.0));
        let r0 = Rect::from_min_size(Pos2::new(18.0, 60.0), Vec2::new(146.0, 40.0));
        let r1 = Rect::from_min_size(Pos2::new(18.0, 104.0), Vec2::new(146.0, 40.0));
        let r2 = Rect::from_min_size(Pos2::new(18.0, 148.0), Vec2::new(146.0, 40.0));

        let mut pill = SlidingPill::new();
        let _ = pill.update(0, r0, container, Axis::Vertical, 1.0, false);
        let _ = pill.update(2, r2, container, Axis::Vertical, 1.0, false);
        let mid = pill.update(2, r2, container, Axis::Vertical, 1.08, false);
        assert!(mid.animating);
        // 中途切回 1，应从当前位置接管而非闪回 r0
        let interrupted = pill.update(1, r1, container, Axis::Vertical, 1.08, false);
        assert!(interrupted.animating);
        assert!((interrupted.rect.center().y - mid.rect.center().y).abs() < 1.0);

        // 减弱动态效果：立即落位目标，仅做淡入
        let mut reduced_pill = SlidingPill::new();
        let _ = reduced_pill.update(0, r0, container, Axis::Vertical, 2.0, true);
        let frame = reduced_pill.update(2, r2, container, Axis::Vertical, 2.05, true);
        assert_eq!(frame.rect, r2);
        assert!(frame.alpha < 1.0 && frame.alpha > 0.2);
    }

    #[test]
    fn 窗口断点切换静态豁免不播放伪动画() {
        let wide_container = Rect::from_min_size(Pos2::ZERO, Vec2::new(182.0, 500.0));
        let compact_container = Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 88.0));
        let wide_item = Rect::from_min_size(Pos2::new(18.0, 104.0), Vec2::new(146.0, 40.0));
        let compact_item = Rect::from_min_size(Pos2::new(120.0, 44.0), Vec2::new(84.0, 34.0));

        let mut pill = SlidingPill::new();
        let _ = pill.update(1, wide_item, wide_container, Axis::Vertical, 1.0, false);
        let snapped = pill.update(
            1,
            compact_item,
            compact_container,
            Axis::Horizontal,
            1.1,
            false,
        );
        assert!(!snapped.animating);
        assert_eq!(snapped.rect, compact_item);
    }

    #[test]
    fn 淡出淡入时机互不重叠防重影() {
        assert_eq!(outgoing_alpha(0.0), 1.0);
        assert_eq!(outgoing_alpha(0.30), 0.0);
        assert_eq!(incoming_alpha(0.30), 0.0);
        assert_eq!(incoming_alpha(0.48), 0.0);
        assert!(incoming_alpha(0.75) > 0.4);
        assert_eq!(incoming_alpha(1.0), 1.0);
    }

    #[test]
    fn 弹窗支持自锚点生长与中途取消原路退回() {
        let center = Pos2::new(500.0, 320.0);
        let mut modal = ModalMotion::new();
        modal.set_anchor(Pos2::new(420.0, 480.0));
        let closed = modal.update(false, center, 0.0, false);
        assert!(!closed.visible);

        let _ = modal.update(true, center, 1.0, false);
        let mid_open = modal.update(true, center, 1.10, false);
        assert!(mid_open.visible && mid_open.animating);
        assert!(mid_open.scale > 0.90 && mid_open.scale < 1.0);
        assert!(mid_open.offset.length() > 0.0);

        // 中途取消，首帧从当前进度无缝接管，随后平滑退回而不是立刻消失
        let start_close = modal.update(false, center, 1.14, false);
        assert!(start_close.visible && start_close.animating);
        assert!((start_close.backdrop_alpha - mid_open.backdrop_alpha).abs() < 1e-4);

        let mid_close = modal.update(false, center, 1.20, false);
        assert!(mid_close.visible && mid_close.animating);
        assert!(mid_close.backdrop_alpha < mid_open.backdrop_alpha);

        let done_close = modal.update(false, center, 1.50, false);
        assert!(!done_close.visible && !done_close.animating);

        // 减弱动态效果：无位移无缩放
        let mut reduced = ModalMotion::new();
        reduced.set_anchor(Pos2::new(200.0, 500.0));
        let _ = reduced.update(true, center, 2.0, true);
        let r_mid = reduced.update(true, center, 2.05, true);
        assert_eq!(r_mid.scale, 1.0);
        assert_eq!(r_mid.offset, Vec2::ZERO);
        assert!(r_mid.content_alpha > 0.0 && r_mid.content_alpha < 1.0);
    }

    #[test]
    fn 提示条淡入稳态与淡出曲线连续() {
        let (start, anim0) = notice_alpha(0.05, 4.0);
        assert!(anim0 && start > 0.0 && start < 1.0);
        let (hold, anim1) = notice_alpha(1.5, 4.0);
        assert!(!anim1 && hold == 1.0);
        let (out, anim2) = notice_alpha(3.9, 4.0);
        assert!(anim2 && out > 0.0 && out < 1.0);
        let (end, anim3) = notice_alpha(4.0, 4.0);
        assert!(!anim3 && end == 0.0);
    }

    #[test]
    fn 列表增删触发平滑补位且窗口缩放静态豁免() {
        let mut list = ListMotion::new();
        // 首帧挂载不播放伪动画
        list.begin_frame(420.0, false, 1.0);
        let a0 = list.item_frame("a", 0.0, 0, 1.0, false);
        let b0 = list.item_frame("b", 80.0, 1, 1.0, false);
        assert_eq!(a0.offset_y, 0.0);
        assert_eq!(b0.offset_y, 0.0);
        assert_eq!(a0.alpha, 1.0);
        assert!(!list.end_frame(&["a".into(), "b".into()]));

        // 顶部插入新项 c：c 淡入，a 与 b 向下平滑补位（从旧 Y 向新 Y 过渡）
        list.begin_frame(420.0, false, 2.0);
        let c1 = list.item_frame("c", 0.0, 0, 2.0, false);
        let a1 = list.item_frame("a", 80.0, 1, 2.0, false);
        assert!(c1.alpha < 1.0);
        assert!((a1.offset_y - (-80.0)).abs() < 1e-3);
        assert!(list.end_frame(&["c".into(), "a".into(), "b".into()]));

        // 窗口宽度变化触发静态豁免：立即清零位移
        list.begin_frame(560.0, false, 2.05);
        let a2 = list.item_frame("a", 92.0, 1, 2.05, false);
        assert_eq!(a2.offset_y, 0.0);
        let _ = list.end_frame(&["c".into(), "a".into(), "b".into()]);

        // 清空列表触发空态淡入
        list.begin_frame(560.0, true, 3.0);
        let empty_mid = list.empty_alpha(3.08, false);
        assert!(empty_mid > 0.0 && empty_mid < 1.0);
        assert!(list.end_frame(&[]));
    }
}
