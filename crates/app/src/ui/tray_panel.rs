//! 托盘快捷面板（F-1068）：左键托盘图标弹出，调各显示器亮度。
//!
//! 外观照搬 PaneDuo（MIT，github.com/NEXT-GA/PaneDuo）的 Monitor OSD：数值取自其
//! `src/system-ui.css`（`--sys-*` 主题变量、`.desk-widget` 外框、`.osd-level` 整条滑块、
//! `.osd-presets` 档位按钮），图标按 lucide（ISC）的 sun / refresh-cw 几何描线；
//! 「最低 5%」同其 `Math.max(5, percent)`。外设电量区照搬其 System info 的「设备电量」
//! （`system-info.css` 的 `.system-devices` / `.system-battery-ring`、`SystemInfo.tsx` 的图标规则与提示文字）。按用户需求的改动：不支持的显示器在该行下方写原因；
//! 不搬我们没有的功能（HDR、夜间护眼、灰阶、分辨率、色温等）。
//!
//! 独立的无边框置顶透明窗口，有自己的 GL 上下文与 egui 实例。按 TECH-REVIEW B-19：在主窗口
//! GL 初始化后才创建；绘制只在窗口重画事件里做，由调用方维护当前 GL 上下文。

use std::collections::HashMap;
use std::sync::Arc;

use egui::{Color32, FontId, Pos2, Rect, Stroke, Vec2};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::window::{Theme, Window, WindowId, WindowLevel};

use super::super::{GlutinWindowContext, UserEvent, install_cjk_font};
use crate::brightness::{BrightnessService, PanelState, panel_origin, work_area_from_icon};

/// 面板宽度（逻辑像素）。
const WIDTH: f32 = 300.0;
/// `.desk-widget-bar { height:47px; padding:8px 14px }`。
const BAR_HEIGHT: f32 = 47.0;
const PAD_X: f32 = 14.0;
const PAD_BOTTOM: f32 = 14.0;
/// `.osd-level { min-height:36px }`、`.osd-levels { gap:6px }`、`.monitor-osd { gap:8px }`。
const LEVEL_HEIGHT: f32 = 36.0;
const LEVEL_GAP: f32 = 6.0;
const SECTION_GAP: f32 = 8.0;
/// `.osd-presets .button { min-height:29px }`、`.osd-presets { gap:5px }`。
const PRESET_HEIGHT: f32 = 29.0;
const PRESET_GAP: f32 = 5.0;
/// 不支持原因的小字行（按用户需求加的）。
const REASON_HEIGHT: f32 = 16.0;
/// 同 PaneDuo：亮度最低 5%，避免把屏幕调黑。
const MIN_PERCENT: f64 = 5.0;
/// `.system-devices { border-top:1px; padding-top:5px }`、`.system-device-title` 行高、`ul { margin-top:4px }`。
const BATTERY_TITLE: f32 = 20.0;
/// `.system-battery-ring { width:32px; height:32px }`、`ul { gap:7px }`，环宽 3（`::before { inset:3px }`）。
const RING: f32 = 32.0;
const RING_GAP: f32 = 7.0;
/// 空状态提示的小字行。
const SMALL_LINE: f32 = 16.0;
/// `--battery-ok`（低电量 ≤20 时换成 `#e66c49`）。
const BATTERY_OK: Color32 = Color32::from_rgb(0x29, 0xa7, 0x66);
const BATTERY_LOW: Color32 = Color32::from_rgb(0xe6, 0x6c, 0x49);
/// 「全部显示器」行与档位按钮的标识。
const ALL: &str = "*";

/// `system-ui.css` 第 1–4 行的主题变量。
#[derive(Clone, Copy)]
struct Palette {
    bg: Color32,
    card: Color32,
    text: Color32,
    secondary: Color32,
    border: Color32,
    input: Color32,
    accent: Color32,
    outline: Color32,
    highlight: Color32,
    sun: Color32,
}

fn rgba(hex: u32) -> Color32 {
    let [r, g, b, a] = hex.to_be_bytes();
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            bg: rgba(0x2828_28ff),
            card: rgba(0xffff_ff09),
            text: rgba(0xf5f5_f5ff),
            secondary: rgba(0xb6b6_b6ff),
            border: rgba(0xffff_ff13),
            input: rgba(0xffff_ff0b),
            accent: rgba(0x4cc2_ffff),
            outline: rgba(0xffff_ff52),
            highlight: rgba(0xffff_ff14),
            sun: rgba(0xffc4_44ff),
        }
    } else {
        Palette {
            bg: rgba(0xf3f3_f3ff),
            card: rgba(0xffff_ffb8),
            text: rgba(0x2020_20ff),
            secondary: rgba(0x6262_62ff),
            border: rgba(0x0000_0012),
            input: rgba(0xffff_ffb8),
            accent: rgba(0x0067_c0ff),
            outline: rgba(0x0000_0042),
            highlight: rgba(0xffff_ff9c),
            sun: rgba(0xd28b_10ff),
        }
    }
}

/// `color-mix(in srgb, color P%, transparent)`：同色、透明度乘 P。
fn mix_alpha(color: Color32, percent: f32) -> Color32 {
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, (f32::from(a) * percent / 100.0).round() as u8)
}

/// 面板高度：标题栏 + 每行（含原因小字）+ 「全部显示器」+ 档位按钮 + 底边距；读取中 / 为空时一行提示。
pub(in crate::ui) fn panel_height(state: &PanelState) -> f32 {
    brightness_height(state) + battery_height(state) + PAD_BOTTOM
}

/// 每行能放几个电量环。
fn rings_per_row() -> usize {
    let inner = WIDTH - PAD_X * 2.0;
    (((inner + RING_GAP) / (RING + RING_GAP)).floor() as usize).max(1)
}

/// 电量区高度：区间距 + 分隔线 + 上边距 + 标题行 + 4 + 环（或一行提示）。
fn battery_height(state: &PanelState) -> f32 {
    let head = SECTION_GAP + 1.0 + 5.0 + BATTERY_TITLE + 4.0;
    let n = state.peripherals.len();
    if n == 0 {
        return head + SMALL_LINE;
    }
    let rows = n.div_ceil(rings_per_row());
    head + rows as f32 * RING + (rows - 1) as f32 * RING_GAP
}

/// 电量环颜色（同 PaneDuo：≤20 为低电量）。
fn ring_color(level: Option<u8>) -> Color32 {
    if level.is_some_and(|l| l <= 20) {
        BATTERY_LOW
    } else {
        BATTERY_OK
    }
}

/// 悬停提示（同 PaneDuo `SystemInfo.tsx` 的 title）：名字 + 换行 + 读数说明。
fn battery_title(device: &ms_platform::battery::Peripheral) -> String {
    let details = if device.wired {
        "USB 有线供电".to_string()
    } else {
        match device.percent {
            None => "设备未报告电量".to_string(),
            Some(level) if device.estimated => format!("约 {level}%"),
            Some(level) => format!("{level}%"),
        }
    };
    let stale = if device.stale { "上次读数 · " } else { "" };
    format!("{}\n{stale}{details}", device.name)
}

/// 亮度区（含标题栏）的高度。
fn brightness_height(state: &PanelState) -> f32 {
    if state.displays.is_empty() {
        return BAR_HEIGHT + LEVEL_HEIGHT;
    }
    let rows = state.displays.len() + 1;
    let reasons = state
        .displays
        .iter()
        .filter(|d| d.unsupported.is_some())
        .count();
    BAR_HEIGHT
        + rows as f32 * LEVEL_HEIGHT
        + (rows - 1) as f32 * LEVEL_GAP
        + reasons as f32 * REASON_HEIGHT
        + SECTION_GAP
        + PRESET_HEIGHT
}

/// 拖动 / 点击位置 → 亮度（5–100，取整）。
fn percent_at(rect: Rect, x: f32) -> f64 {
    let t = ((x - rect.min.x) / rect.width().max(1.0)).clamp(0.0, 1.0);
    (f64::from(t) * 100.0).round().clamp(MIN_PERCENT, 100.0)
}

pub(in crate::ui) struct TrayPanel {
    gl_window: GlutinWindowContext,
    gl: Arc<egui_glow::glow::Context>,
    egui: egui_glow::EguiGlow,
    /// 拖动中的值（拖动时以它为准，不被后台快照覆盖）。
    values: HashMap<String, f64>,
    dragging: Option<String>,
    open: bool,
    height: f32,
    /// 本次打开后面板确实拿到过焦点：之后失焦才收起（没拿到焦点时不会被「失焦」误关）。
    focused: bool,
}

impl TrayPanel {
    /// # Safety
    /// 同 [`GlutinWindowContext::new_with`]：返回后当前 GL 上下文是面板的。
    pub(in crate::ui) unsafe fn new(
        event_loop: &ActiveEventLoop,
        proxy: EventLoopProxy<UserEvent>,
    ) -> Result<Self, String> {
        let height = BAR_HEIGHT + LEVEL_HEIGHT + PAD_BOTTOM;
        let attrs = Window::default_attributes()
            .with_title("Fesilent Mouse 快捷面板")
            .with_decorations(false)
            .with_resizable(false)
            .with_visible(false)
            .with_transparent(true)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_inner_size(winit::dpi::LogicalSize::new(
                f64::from(WIDTH),
                f64::from(height),
            ));
        #[cfg(target_os = "windows")]
        let attrs = {
            use winit::platform::windows::WindowAttributesExtWindows as _;
            attrs.with_skip_taskbar(true)
        };
        // 透明窗口、自己画圆角外框（PaneDuo 的 .desk-widget），两个平台外观一致，不用系统材质。
        // SAFETY: 见函数约定。
        let gl_window = unsafe { GlutinWindowContext::new_with(event_loop, attrs, true, false)? };
        // SAFETY: 用面板 GL 窗口的 proc 加载器构造 glow 上下文（当前上下文是面板的）。
        let gl = unsafe {
            egui_glow::glow::Context::from_loader_function(|s| {
                std::ffi::CString::new(s)
                    .map(|c| gl_window.get_proc_address(&c))
                    .unwrap_or(std::ptr::null())
            })
        };
        let gl = Arc::new(gl);
        let egui = egui_glow::EguiGlow::new(event_loop, gl.clone(), None, None, true);
        install_cjk_font(&egui.egui_ctx);
        // 立即或 200 ms 内的重画请求都转成面板重画（预览采集）；更长的延迟不必等。
        egui.egui_ctx.set_request_repaint_callback(move |info| {
            if info.delay <= std::time::Duration::from_millis(200) {
                let _ = proxy.send_event(UserEvent::PanelRepaint);
            }
        });
        Ok(Self {
            gl_window,
            gl,
            egui,
            values: HashMap::new(),
            dragging: None,
            open: false,
            height,
            focused: false,
        })
    }

    pub(in crate::ui) fn id(&self) -> WindowId {
        self.gl_window.window().id()
    }

    pub(in crate::ui) fn is_open(&self) -> bool {
        self.open
    }

    /// 贴着托盘图标弹出（`icon` 为物理像素矩形）。
    pub(in crate::ui) fn show_near(&mut self, event_loop: &ActiveEventLoop, icon: Rect) {
        let window = self.gl_window.window();
        let monitor = event_loop
            .available_monitors()
            .find(|m| {
                let (p, s) = (m.position(), m.size());
                Rect::from_min_size(
                    Pos2::new(p.x as f32, p.y as f32),
                    Vec2::new(s.width as f32, s.height as f32),
                )
                .contains(icon.center())
            })
            .or_else(|| event_loop.primary_monitor());
        if let Some(monitor) = monitor {
            let (p, s) = (monitor.position(), monitor.size());
            let scale = monitor.scale_factor() as f32;
            let monitor_rect = Rect::from_min_size(
                Pos2::new(p.x as f32, p.y as f32),
                Vec2::new(s.width as f32, s.height as f32),
            );
            let size = Vec2::new(WIDTH, self.height) * scale;
            let origin = panel_origin(icon, work_area_from_icon(monitor_rect, icon), size);
            window.set_outer_position(winit::dpi::PhysicalPosition::new(
                f64::from(origin.x),
                f64::from(origin.y),
            ));
        }
        window.set_visible(true);
        window.focus_window();
        window.request_redraw();
        self.open = true;
        self.focused = false;
        tracing::info!(target: "mouseshare::ui", "托盘面板：打开");
    }

    pub(in crate::ui) fn hide(&mut self) {
        if self.open {
            self.gl_window.window().set_visible(false);
            self.open = false;
            self.dragging = None;
            tracing::info!(target: "mouseshare::ui", "托盘面板：收起");
        }
    }

    /// 焦点变化：拿到过焦点之后再失焦就收起（点面板以外）。
    pub(in crate::ui) fn on_focus(&mut self, focused: bool) {
        if focused {
            self.focused = true;
        } else if self.focused {
            self.hide();
        }
    }

    pub(in crate::ui) fn request_redraw(&self) {
        if self.open {
            self.gl_window.window().request_redraw();
        }
    }

    pub(in crate::ui) fn resize(&self, size: winit::dpi::PhysicalSize<u32>) {
        self.gl_window.resize(size);
    }

    /// 交给 egui 处理窗口事件；需要重画时返回 true。
    pub(in crate::ui) fn on_window_event(&mut self, event: &winit::event::WindowEvent) -> bool {
        self.egui
            .on_window_event(self.gl_window.window(), event)
            .repaint
    }

    /// 画一帧；`make_current` 为真时先切到面板的 GL 上下文。按 Esc 时返回 true（请求收起）。
    pub(in crate::ui) fn draw(&mut self, make_current: bool, service: &BrightnessService) -> bool {
        if make_current {
            self.gl_window.make_current();
        }
        let state = service.snapshot();
        let height = panel_height(&state);
        if (height - self.height).abs() > 0.5 {
            self.height = height;
            // 有的平台当场生效并直接返回新尺寸、不再发 Resized：这时自己调整 GL 表面。
            if let Some(size) =
                self.gl_window
                    .window()
                    .request_inner_size(winit::dpi::LogicalSize::new(
                        f64::from(WIDTH),
                        f64::from(height),
                    ))
            {
                self.gl_window.resize(size);
            }
        }
        if std::env::var_os("FESILENT_UI_CAPTURE_DIR").is_some() {
            // 预览采集：保持低频重画，让截图请求能被处理。
            self.egui
                .egui_ctx
                .request_repaint_after(std::time::Duration::from_millis(150));
        }
        let dark = self.gl_window.window().theme() != Some(Theme::Light);
        let p = palette(dark);
        let mut close = false;
        let (values, dragging) = (&mut self.values, &mut self.dragging);
        self.egui.run(self.gl_window.window(), |ctx| {
            close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| {
                    panel_ui(ui, &p, &state, values, dragging, service)
                });
        });
        // SAFETY: 面板上下文为当前；透明清屏后由 egui 画圆角外框。
        unsafe {
            use egui_glow::glow::HasContext as _;
            self.gl.clear_color(0.0, 0.0, 0.0, 0.0);
            self.gl.clear(egui_glow::glow::COLOR_BUFFER_BIT);
        }
        self.egui.paint(self.gl_window.window());
        if std::env::var_os("FESILENT_UI_CAPTURE_DIR").is_some() {
            super::super::capture_frame_if_requested(Some(&self.gl), self.gl_window.window());
        }
        self.gl_window.swap_buffers();
        close
    }
}

/// lucide「sun」：半径 4 的圆 + 8 道光芒（24 网格，描边 2），缩放到 `size`。
fn paint_sun(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    let s = size / 24.0;
    let stroke = Stroke::new(2.0_f32 * s, color);
    painter.circle_stroke(center, 4.0 * s, stroke);
    let at = |x: f32, y: f32| center + Vec2::new((x - 12.0) * s, (y - 12.0) * s);
    for (a, b) in [
        ((12.0, 2.0), (12.0, 4.0)),
        ((12.0, 20.0), (12.0, 22.0)),
        ((4.93, 4.93), (6.34, 6.34)),
        ((17.66, 17.66), (19.07, 19.07)),
        ((2.0, 12.0), (4.0, 12.0)),
        ((20.0, 12.0), (22.0, 12.0)),
        ((6.34, 17.66), (4.93, 19.07)),
        ((17.66, 6.34), (19.07, 4.93)),
    ] {
        painter.line_segment([at(a.0, a.1), at(b.0, b.1)], stroke);
    }
}

/// lucide「refresh-cw」：两段半径 9 的弧，各带一个直角箭头（24 网格，描边 2）。
fn paint_refresh(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    let s = size / 24.0;
    let stroke = Stroke::new(2.0_f32 * s, color);
    let at = |x: f32, y: f32| center + Vec2::new((x - 12.0) * s, (y - 12.0) * s);
    let arc = |from: f32, to: f32| -> Vec<Pos2> {
        (0..=16)
            .map(|i| {
                let a = (from + (to - from) * i as f32 / 16.0).to_radians();
                at(12.0 + 9.0 * a.cos(), 12.0 + 9.0 * a.sin())
            })
            .collect()
    };
    // 上弧：左（180°）经上方到右上（≈ -45°），再连到 (21, 8)。
    let mut upper = arc(180.0, 315.0);
    upper.push(at(21.0, 8.0));
    painter.add(egui::Shape::line(upper, stroke));
    painter.add(egui::Shape::line(
        vec![at(21.0, 3.0), at(21.0, 8.0), at(16.0, 8.0)],
        stroke,
    ));
    // 下弧：右（0°）经下方到左下（≈ 135°），再连到 (3, 16)。
    let mut lower = arc(0.0, 135.0);
    lower.push(at(3.0, 16.0));
    painter.add(egui::Shape::line(lower, stroke));
    painter.add(egui::Shape::line(
        vec![at(8.0, 16.0), at(3.0, 16.0), at(3.0, 21.0)],
        stroke,
    ));
}

fn panel_ui(
    ui: &mut egui::Ui,
    p: &Palette,
    state: &PanelState,
    values: &mut HashMap<String, f64>,
    dragging: &mut Option<String>,
    service: &BrightnessService,
) {
    let y = brightness_ui(ui, p, state, values, dragging, service);
    battery_ui(ui, p, state, service, y);
}

/// 标题栏 + 亮度区；返回亮度区底边的 y。
fn brightness_ui(
    ui: &mut egui::Ui,
    p: &Palette,
    state: &PanelState,
    values: &mut HashMap<String, f64>,
    dragging: &mut Option<String>,
    service: &BrightnessService,
) -> f32 {
    let full = ui.max_rect();
    let painter = ui.painter().clone();
    // .desk-widget：底色、1px 外描边、圆角 16、顶部内高光。
    let card = full.shrink(0.5);
    painter.rect(
        card,
        16.0,
        p.bg,
        Stroke::new(1.0_f32, p.outline),
        egui::StrokeKind::Inside,
    );
    painter.line_segment(
        [
            Pos2::new(card.min.x + 16.0, card.min.y + 1.5),
            Pos2::new(card.max.x - 16.0, card.min.y + 1.5),
        ],
        Stroke::new(1.0_f32, p.highlight),
    );

    // 标题栏（.desk-widget-bar）：标题 + 刷新按钮（.osd-toolbar .button）。
    painter.text(
        Pos2::new(full.min.x + PAD_X, full.min.y + BAR_HEIGHT / 2.0),
        egui::Align2::LEFT_CENTER,
        "显示器亮度",
        FontId::proportional(13.0),
        p.text,
    );
    let refresh = Rect::from_center_size(
        Pos2::new(full.max.x - PAD_X - 15.0, full.min.y + BAR_HEIGHT / 2.0),
        Vec2::new(30.0, 29.0),
    );
    let refresh_response = ui.interact(refresh, ui.id().with("refresh"), egui::Sense::click());
    painter.rect(
        refresh,
        4.0,
        p.input,
        Stroke::new(1.0_f32, p.border),
        egui::StrokeKind::Inside,
    );
    paint_refresh(&painter, refresh.center(), 15.0, p.text);
    if refresh_response.clicked() {
        service.refresh();
    }

    let body_x = (full.min.x + PAD_X, full.max.x - PAD_X);
    let mut y = full.min.y + BAR_HEIGHT;
    if state.displays.is_empty() {
        let text = if state.loading {
            "读取中…"
        } else {
            "无可控显示器"
        };
        painter.text(
            Pos2::new(body_x.0, y + LEVEL_HEIGHT / 2.0),
            egui::Align2::LEFT_CENTER,
            text,
            FontId::proportional(12.0),
            p.secondary,
        );
        return y + LEVEL_HEIGHT;
    }

    let supported: Vec<&str> = state
        .displays
        .iter()
        .filter(|d| d.unsupported.is_none() && d.percent.is_some())
        .map(|d| d.id.as_str())
        .collect();
    let levels: Vec<u8> = state
        .displays
        .iter()
        .filter(|d| d.unsupported.is_none())
        .filter_map(|d| d.percent)
        .collect();
    let common = (!levels.is_empty() && levels.iter().all(|v| *v == levels[0])).then(|| levels[0]);

    let mut level_row =
        |ui: &mut egui::Ui, y: f32, id: &str, label: &str, value: Option<u8>, enabled: bool| {
            let rect = Rect::from_min_max(
                Pos2::new(body_x.0, y),
                Pos2::new(body_x.1, y + LEVEL_HEIGHT),
            );
            let response = ui.interact(
                rect,
                ui.id().with(("level", id)),
                if enabled {
                    egui::Sense::click_and_drag()
                } else {
                    egui::Sense::hover()
                },
            );
            if enabled && let Some(pointer) = response.interact_pointer_pos() {
                let percent = percent_at(rect, pointer.x);
                if response.drag_stopped() || (response.clicked() && !response.dragged()) {
                    values.remove(id);
                    *dragging = None;
                    release(service, &supported, id, percent as u8);
                } else if response.dragged() || response.is_pointer_button_down_on() {
                    values.insert(id.to_string(), percent);
                    *dragging = Some(id.to_string());
                    drag(service, &supported, id, percent as u8);
                }
            }
            if enabled {
                response.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
            }
            let shown = if dragging.as_deref() == Some(id)
                || (id != ALL && dragging.as_deref() == Some(ALL))
            {
                values
                    .get(dragging.as_deref().unwrap_or(id))
                    .copied()
                    .map(|v| v as u8)
                    .or(value)
            } else {
                value
            };
            // .osd-level：卡片底 + 边框 + 圆角 6；::before 按亮度宽度填 accent 11%、右边一道 accent 45%。
            painter.rect(
                rect,
                6.0,
                p.card,
                Stroke::new(1.0_f32, p.border),
                egui::StrokeKind::Inside,
            );
            if let Some(level) = shown {
                let w = rect.width() * f32::from(level) / 100.0;
                let fill = Rect::from_min_size(rect.min, Vec2::new(w, rect.height()))
                    .shrink2(Vec2::new(0.0, 1.0));
                let fill = Rect::from_min_max(Pos2::new(rect.min.x + 1.0, fill.min.y), fill.max);
                painter.rect_filled(
                    fill,
                    egui::CornerRadius {
                        nw: 5,
                        sw: 5,
                        ne: 0,
                        se: 0,
                    },
                    mix_alpha(p.accent, 11.0),
                );
                painter.line_segment(
                    [
                        Pos2::new(fill.max.x, fill.min.y),
                        Pos2::new(fill.max.x, fill.max.y),
                    ],
                    Stroke::new(1.0_f32, mix_alpha(p.accent, 45.0)),
                );
            }
            // .osd-level-label：太阳图标（17px）+ 名字，间距 7；.osd-level-value：右侧数字。
            let text_color = if enabled { p.text } else { p.secondary };
            paint_sun(
                &painter,
                Pos2::new(rect.min.x + 9.0 + 8.5, rect.center().y),
                17.0,
                p.sun,
            );
            let value_text = shown.map_or("—".to_string(), |v| format!("{v}%"));
            let value_galley =
                painter.layout_no_wrap(value_text, FontId::proportional(12.0), text_color);
            let label_max = rect.width() - 9.0 - 17.0 - 7.0 - value_galley.size().x - 5.0 - 9.0;
            let label_galley = painter.layout(
                label.to_string(),
                FontId::proportional(12.0),
                text_color,
                label_max.max(10.0),
            );
            painter.galley(
                Pos2::new(
                    rect.min.x + 9.0 + 17.0 + 7.0,
                    rect.center().y - label_galley.size().y.min(16.0) / 2.0,
                ),
                label_galley,
                text_color,
            );
            painter.galley(
                Pos2::new(
                    rect.max.x - 9.0 - value_galley.size().x,
                    rect.center().y - value_galley.size().y / 2.0,
                ),
                value_galley,
                text_color,
            );
        };

    for (index, display) in state.displays.iter().enumerate() {
        if index > 0 {
            y += LEVEL_GAP;
        }
        let enabled = display.unsupported.is_none();
        let value = display.percent.filter(|_| enabled);
        level_row(ui, y, &display.id, &display.name, value, enabled);
        y += LEVEL_HEIGHT;
        if let Some(reason) = &display.unsupported {
            painter.text(
                Pos2::new(body_x.0 + 2.0, y + REASON_HEIGHT / 2.0),
                egui::Align2::LEFT_CENTER,
                reason,
                FontId::proportional(11.0),
                p.secondary,
            );
            y += REASON_HEIGHT;
        }
    }
    y += LEVEL_GAP;
    level_row(ui, y, ALL, "全部显示器", common, !supported.is_empty());
    y += LEVEL_HEIGHT + SECTION_GAP;

    // .osd-presets：50 / 75 / 100 三个按钮，选中时 accent 描边。
    let width = (body_x.1 - body_x.0 - PRESET_GAP * 2.0) / 3.0;
    for (i, preset) in [50u8, 75, 100].into_iter().enumerate() {
        let x = body_x.0 + i as f32 * (width + PRESET_GAP);
        let rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(width, PRESET_HEIGHT));
        let response = ui.interact(rect, ui.id().with(("preset", preset)), egui::Sense::click());
        let pressed = common == Some(preset);
        let (fill, border) = if pressed {
            (mix_alpha(p.accent, 16.0), p.accent)
        } else {
            (p.input, p.border)
        };
        painter.rect(
            rect,
            4.0,
            fill,
            Stroke::new(1.0_f32, border),
            egui::StrokeKind::Inside,
        );
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            format!("{preset}%"),
            FontId::proportional(12.0),
            if supported.is_empty() {
                p.secondary
            } else {
                p.text
            },
        );
        if !supported.is_empty() && response.clicked() {
            release(service, &supported, ALL, preset);
        }
    }
    y + PRESET_HEIGHT
}

/// lucide 图标按设备类别描线（24 网格，描边 2；同 PaneDuo `batteryIcon`）。
fn paint_device_icon(
    painter: &egui::Painter,
    center: Pos2,
    size: f32,
    color: Color32,
    kind: ms_platform::battery::PeripheralKind,
) {
    use ms_platform::battery::PeripheralKind as K;
    let s = size / 24.0;
    let stroke = Stroke::new(2.0_f32 * s, color);
    let at = |x: f32, y: f32| center + Vec2::new((x - 12.0) * s, (y - 12.0) * s);
    let rect = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_max(at(x, y), at(x + w, y + h));
    let radius = |r: f32| egui::CornerRadius::same((r * s).round() as u8);
    let dot = |x: f32, y: f32| painter.circle_filled(at(x, y), s, color);
    match kind {
        K::Mouse => {
            // rect x5 y2 w14 h20 rx7；滚轮 12,6 → 12,10
            painter.rect_stroke(
                rect(5.0, 2.0, 14.0, 20.0),
                radius(7.0),
                stroke,
                egui::StrokeKind::Middle,
            );
            painter.line_segment([at(12.0, 6.0), at(12.0, 10.0)], stroke);
        }
        K::Keyboard => {
            // rect x2 y4 w20 h16 rx2；按键点与空格键
            painter.rect_stroke(
                rect(2.0, 4.0, 20.0, 16.0),
                radius(2.0),
                stroke,
                egui::StrokeKind::Middle,
            );
            for (x, y) in [
                (6.0, 8.0),
                (10.0, 8.0),
                (14.0, 8.0),
                (18.0, 8.0),
                (8.0, 12.0),
                (12.0, 12.0),
                (16.0, 12.0),
            ] {
                dot(x, y);
            }
            painter.line_segment([at(7.0, 16.0), at(17.0, 16.0)], stroke);
        }
        K::Headphones => {
            // 头梁：圆心 (12,12) 半径 9 的上半圆，两侧到 y=14；左右耳罩
            let mut band: Vec<Pos2> = (0..=16)
                .map(|i| {
                    let a = (180.0 + 180.0 * i as f32 / 16.0_f32).to_radians();
                    at(12.0 + 9.0 * a.cos(), 12.0 + 9.0 * a.sin())
                })
                .collect();
            band.insert(0, at(3.0, 19.0));
            band.push(at(21.0, 19.0));
            painter.add(egui::Shape::line(band, stroke));
            painter.rect_stroke(
                rect(2.0, 14.0, 6.0, 7.0),
                radius(2.0),
                stroke,
                egui::StrokeKind::Middle,
            );
            painter.rect_stroke(
                rect(16.0, 14.0, 6.0, 7.0),
                radius(2.0),
                stroke,
                egui::StrokeKind::Middle,
            );
        }
        K::Gamepad => {
            // 手柄轮廓（近似 lucide gamepad-2）+ 十字键 + 两个按键
            let body = vec![
                at(6.7, 5.0),
                at(17.3, 5.0),
                at(20.3, 6.6),
                at(21.3, 8.6),
                at(22.0, 16.0),
                at(21.1, 18.1),
                at(19.0, 19.0),
                at(17.0, 18.0),
                at(15.6, 16.6),
                at(14.2, 16.0),
                at(9.8, 16.0),
                at(8.4, 16.6),
                at(7.0, 18.0),
                at(5.0, 19.0),
                at(2.9, 18.1),
                at(2.0, 16.0),
                at(2.7, 8.6),
                at(3.7, 6.6),
            ];
            painter.add(egui::Shape::closed_line(body, stroke));
            painter.line_segment([at(6.0, 11.0), at(10.0, 11.0)], stroke);
            painter.line_segment([at(8.0, 9.0), at(8.0, 13.0)], stroke);
            dot(15.0, 12.0);
            dot(18.0, 10.0);
        }
        K::Other => {
            // battery：rect x2 y6 w16 h12 rx2；正极 22,11 → 22,13
            painter.rect_stroke(
                rect(2.0, 6.0, 16.0, 12.0),
                radius(2.0),
                stroke,
                egui::StrokeKind::Middle,
            );
            painter.line_segment([at(22.0, 11.0), at(22.0, 13.0)], stroke);
        }
    }
}

/// 外设电量区（PaneDuo `.system-devices`）：分隔线、标题 + 刷新、电量环（悬停看名字与读数）。
fn battery_ui(
    ui: &mut egui::Ui,
    p: &Palette,
    state: &PanelState,
    service: &BrightnessService,
    top: f32,
) {
    let full = ui.max_rect();
    let painter = ui.painter().clone();
    let (left, right) = (full.min.x + PAD_X, full.max.x - PAD_X);
    let mut y = top + SECTION_GAP;
    painter.line_segment(
        [Pos2::new(left, y + 0.5), Pos2::new(right, y + 0.5)],
        Stroke::new(1.0_f32, p.border),
    );
    y += 1.0 + 5.0;
    // .system-device-title：12px 600；右侧 .icon-button 23×20，refresh-cw 12px
    painter.text(
        Pos2::new(left, y + BATTERY_TITLE / 2.0),
        egui::Align2::LEFT_CENTER,
        "设备电量",
        FontId::new(12.0, egui::FontFamily::Proportional),
        p.text,
    );
    let button = Rect::from_center_size(
        Pos2::new(right - 11.5, y + BATTERY_TITLE / 2.0),
        Vec2::new(23.0, 20.0),
    );
    let response = ui.interact(
        button,
        ui.id().with("battery-refresh"),
        egui::Sense::click(),
    );
    let icon_color = if state.batteries_loading {
        mix_alpha(p.text, 35.0)
    } else {
        p.text
    };
    if response.hovered() && !state.batteries_loading {
        painter.rect_filled(button, 4.0, p.input);
    }
    paint_refresh(&painter, button.center(), 12.0, icon_color);
    if response.clicked() && !state.batteries_loading {
        service.refresh();
    }
    response.on_hover_text("刷新设备电量");
    y += BATTERY_TITLE + 4.0;

    if state.peripherals.is_empty() {
        let text = if state.batteries_loading {
            "正在读取设备电量…"
        } else if state.batteries_read {
            "暂无设备报告电量"
        } else {
            "设备电量暂不可用"
        };
        painter.text(
            Pos2::new(left, y + SMALL_LINE / 2.0),
            egui::Align2::LEFT_CENTER,
            text,
            FontId::proportional(11.0),
            p.secondary,
        );
        return;
    }
    let per_row = rings_per_row();
    for (index, device) in state.peripherals.iter().enumerate() {
        let (row, col) = (index / per_row, index % per_row);
        let rect = Rect::from_min_size(
            Pos2::new(
                left + col as f32 * (RING + RING_GAP),
                y + row as f32 * (RING + RING_GAP),
            ),
            Vec2::splat(RING),
        );
        let level = device.percent;
        // [data-stale=true] { opacity:.72 }
        let fade = |c: Color32| if device.stale { mix_alpha(c, 72.0) } else { c };
        let center = rect.center();
        let ring_radius = RING / 2.0 - 1.5;
        // conic-gradient：先画整圈底色（--sys-border），再按电量从 12 点钟方向顺时针画绿色
        painter.circle_stroke(center, ring_radius, Stroke::new(3.0_f32, fade(p.border)));
        if let Some(level) = level.filter(|l| *l > 0) {
            let sweep = 360.0 * f32::from(level) / 100.0;
            let steps = ((sweep / 6.0).ceil() as usize).max(2);
            let points: Vec<Pos2> = (0..=steps)
                .map(|i| {
                    let a = (-90.0 + sweep * i as f32 / steps as f32).to_radians();
                    center + Vec2::new(a.cos(), a.sin()) * ring_radius
                })
                .collect();
            painter.add(egui::Shape::line(
                points,
                Stroke::new(3.0_f32, fade(ring_color(Some(level)))),
            ));
        }
        // 图标 15px；[data-unknown=true] 用次要文字色
        let icon_color = if level.is_none() { p.secondary } else { p.text };
        paint_device_icon(
            &painter,
            center,
            15.0,
            fade(icon_color),
            ms_platform::battery::kind_of(&device.name),
        );
        ui.interact(
            rect,
            ui.id().with(("battery", &device.id)),
            egui::Sense::hover(),
        )
        .on_hover_text(battery_title(device));
    }
}

/// 拖动：单块显示器，或「全部显示器」时逐块发。
fn drag(service: &BrightnessService, supported: &[&str], id: &str, percent: u8) {
    if id == ALL {
        for each in supported {
            service.drag(each, percent);
        }
    } else {
        service.drag(id, percent);
    }
}

fn release(service: &BrightnessService, supported: &[&str], id: &str, percent: u8) {
    if id == ALL {
        for each in supported {
            service.release(each, percent);
        }
    } else {
        service.release(id, percent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ms_platform::brightness::DisplayBrightness;

    fn display(id: &str, unsupported: bool) -> DisplayBrightness {
        DisplayBrightness {
            id: id.into(),
            name: id.into(),
            percent: (!unsupported).then_some(60),
            estimated: false,
            unsupported: unsupported.then(|| "原因".to_string()),
            is_external: true,
            contrast: (!unsupported).then_some(50),
            volume: (!unsupported).then_some(40),
            input_source: (!unsupported).then_some(0x11),
        }
    }

    #[test]
    fn 面板高度按行数与原因行计算() {
        let empty = PanelState::default();
        let battery = battery_height(&empty);
        assert_eq!(panel_height(&empty), 47.0 + 36.0 + battery + 14.0);
        let state = PanelState {
            displays: vec![display("a", false), display("b", false), display("c", true)],
            ..PanelState::default()
        };
        // 4 行（含全部显示器）、3 个行间距、1 行原因、区间距、档位、底边距。
        assert_eq!(
            panel_height(&state),
            47.0 + 4.0 * 36.0 + 3.0 * 6.0 + 16.0 + 8.0 + 29.0 + battery + 14.0
        );
    }

    fn peripheral(name: &str, percent: Option<u8>) -> ms_platform::battery::Peripheral {
        ms_platform::battery::Peripheral {
            id: name.into(),
            name: name.into(),
            percent,
            estimated: false,
            wired: false,
            stale: false,
        }
    }

    #[test]
    fn 电量区高度_每行7个环_空时一行提示() {
        // 区间距 8 + 分隔线 1 + 上边距 5 + 标题行 20 + 4，再加内容。
        let head = 8.0 + 1.0 + 5.0 + 20.0 + 4.0;
        let mut state = PanelState::default();
        assert_eq!(battery_height(&state), head + 16.0, "没有设备时一行提示");
        state.peripherals = (0..7)
            .map(|i| peripheral(&i.to_string(), Some(50)))
            .collect();
        assert_eq!(battery_height(&state), head + 32.0);
        state.peripherals.push(peripheral("8", Some(50)));
        assert_eq!(battery_height(&state), head + 32.0 * 2.0 + 7.0);
        // 总高度 = 亮度区 + 电量区 + 底边距
        assert_eq!(
            panel_height(&state),
            47.0 + 36.0 + battery_height(&state) + 14.0
        );
    }

    #[test]
    fn 电量提示文字同paneduo() {
        let mut p = peripheral("MX Master 3S", Some(82));
        assert_eq!(battery_title(&p), "MX Master 3S\n82%");
        p.estimated = true;
        assert_eq!(battery_title(&p), "MX Master 3S\n约 82%");
        p.stale = true;
        assert_eq!(battery_title(&p), "MX Master 3S\n上次读数 · 约 82%");
        let mut wired = peripheral("G316", None);
        wired.wired = true;
        assert_eq!(battery_title(&wired), "G316\nUSB 有线供电");
        assert_eq!(
            battery_title(&peripheral("耳机", None)),
            "耳机\n设备未报告电量"
        );
    }

    #[test]
    fn 电量低于等于20为橙色() {
        assert_eq!(ring_color(Some(20)), Color32::from_rgb(0xe6, 0x6c, 0x49));
        assert_eq!(ring_color(Some(21)), Color32::from_rgb(0x29, 0xa7, 0x66));
    }

    #[test]
    fn 点击位置换算亮度且最低5() {
        let rect = Rect::from_min_size(Pos2::new(10.0, 0.0), Vec2::new(200.0, 36.0));
        assert_eq!(percent_at(rect, 110.0), 50.0);
        assert_eq!(percent_at(rect, 210.0), 100.0);
        assert_eq!(percent_at(rect, 0.0), 5.0, "最低 5%（同 PaneDuo）");
        assert_eq!(percent_at(rect, 14.0), 5.0);
    }

    #[test]
    fn 主题变量取自paneduo() {
        let dark = palette(true);
        assert_eq!(dark.bg, Color32::from_rgb(0x28, 0x28, 0x28));
        assert_eq!(dark.accent, Color32::from_rgb(0x4c, 0xc2, 0xff));
        assert_eq!(mix_alpha(dark.accent, 11.0).a(), 28);
        let light = palette(false);
        assert_eq!(light.accent, Color32::from_rgb(0x00, 0x67, 0xc0));
    }
}
