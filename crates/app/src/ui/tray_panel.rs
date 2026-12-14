//! 托盘快捷面板（F-1068）：左键托盘图标弹出，显示各显示器亮度滑块。
//!
//! 独立的无边框置顶窗口，有自己的 GL 上下文与 egui 实例（与主窗口互不影响）。按 TECH-REVIEW
//! B-19：在主窗口 GL 初始化后才创建；绘制只在窗口重画事件里做，由调用方维护当前 GL 上下文。

use std::collections::HashMap;
use std::sync::Arc;

use egui::{RichText, Vec2};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::window::{Window, WindowId, WindowLevel};

use super::super::{GlutinWindowContext, UserEvent, install_cjk_font};
use super::theme::{INK, MUTED, glass_slider};
use crate::brightness::{BrightnessService, PanelState, panel_origin, work_area_from_icon};

/// 面板宽度（逻辑像素）。
const WIDTH: f32 = 320.0;

/// 面板高度：标题与边距 + 每块显示器一行（读取中 / 为空时一行提示）。
pub(in crate::ui) fn panel_height(rows: usize) -> f32 {
    64.0 + rows.max(1) as f32 * 62.0
}

pub(in crate::ui) struct TrayPanel {
    gl_window: GlutinWindowContext,
    gl: Arc<egui_glow::glow::Context>,
    egui: egui_glow::EguiGlow,
    /// 滑块当前值（拖动中以它为准，不被后台快照覆盖）。
    values: HashMap<String, f64>,
    dragging: Option<String>,
    open: bool,
    rows: usize,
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
        let attrs = Window::default_attributes()
            .with_title("Fesilent Mouse 快捷面板")
            .with_decorations(false)
            .with_resizable(false)
            .with_visible(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_inner_size(winit::dpi::LogicalSize::new(
                f64::from(WIDTH),
                f64::from(panel_height(1)),
            ));
        #[cfg(target_os = "windows")]
        let attrs = {
            use winit::platform::windows::WindowAttributesExtWindows as _;
            attrs.with_skip_taskbar(true)
        };
        let want_material = cfg!(target_os = "macos");
        let attrs = if want_material {
            attrs.with_transparent(true)
        } else {
            attrs
        };
        // SAFETY: 见函数约定。
        let gl_window = unsafe { GlutinWindowContext::new_with(event_loop, attrs, want_material)? };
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
        super::install_theme(&egui.egui_ctx, gl_window.native_material);
        // 立即或 200 ms 内的重画请求都转成面板重画（滑块动画、预览采集）；更长的延迟不必等。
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
            rows: 1,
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
    pub(in crate::ui) fn show_near(&mut self, event_loop: &ActiveEventLoop, icon: egui::Rect) {
        let window = self.gl_window.window();
        let monitor = event_loop
            .available_monitors()
            .find(|m| {
                let p = m.position();
                let s = m.size();
                let r = egui::Rect::from_min_size(
                    egui::pos2(p.x as f32, p.y as f32),
                    Vec2::new(s.width as f32, s.height as f32),
                );
                r.contains(icon.center())
            })
            .or_else(|| event_loop.primary_monitor());
        if let Some(monitor) = monitor {
            let p = monitor.position();
            let s = monitor.size();
            let scale = monitor.scale_factor() as f32;
            let monitor_rect = egui::Rect::from_min_size(
                egui::pos2(p.x as f32, p.y as f32),
                Vec2::new(s.width as f32, s.height as f32),
            );
            let size = Vec2::new(WIDTH, panel_height(self.rows)) * scale;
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
        let rows = if state.loading {
            1
        } else {
            state.displays.len()
        };
        if rows.max(1) != self.rows {
            self.rows = rows.max(1);
            // 有的平台当场生效并直接返回新尺寸、不再发 Resized：这时自己调整 GL 表面。
            if let Some(size) =
                self.gl_window
                    .window()
                    .request_inner_size(winit::dpi::LogicalSize::new(
                        f64::from(WIDTH),
                        f64::from(panel_height(self.rows)),
                    ))
            {
                self.gl_window.resize(size);
            }
        }
        let mut close = false;
        if std::env::var_os("FESILENT_UI_CAPTURE_DIR").is_some() {
            // 预览采集：保持低频重画，让截图请求能被处理。
            self.egui
                .egui_ctx
                .request_repaint_after(std::time::Duration::from_millis(150));
        }
        let (values, dragging) = (&mut self.values, &mut self.dragging);
        self.egui.run(self.gl_window.window(), |ctx| {
            close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
            panel_ui(ctx, &state, values, dragging, service);
        });
        // SAFETY: 面板上下文为当前；清屏后由 egui 绘制。
        unsafe {
            use egui_glow::glow::HasContext as _;
            if self.gl_window.native_material {
                self.gl.clear_color(0.0, 0.0, 0.0, 0.0);
            } else {
                self.gl.clear_color(0.961, 0.965, 0.973, 1.0);
            }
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

fn panel_ui(
    ctx: &egui::Context,
    state: &PanelState,
    values: &mut HashMap<String, f64>,
    dragging: &mut Option<String>,
    service: &BrightnessService,
) {
    egui::CentralPanel::default()
        .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(18, 16)))
        .show(ctx, |ui| {
            ui.label(RichText::new("显示器亮度").size(15.0).strong().color(INK));
            ui.add_space(10.0);
            if state.loading && state.displays.is_empty() {
                ui.label(RichText::new("正在读取显示器亮度…").size(12.5).color(MUTED));
                return;
            }
            if state.displays.is_empty() {
                ui.label(
                    RichText::new("没有找到可调节的显示器")
                        .size(12.5)
                        .color(MUTED),
                );
                return;
            }
            for display in &state.displays {
                ui.horizontal(|ui| {
                    let color = if display.unsupported.is_some() {
                        MUTED
                    } else {
                        INK
                    };
                    ui.label(RichText::new(&display.name).size(13.0).color(color));
                    if let Some(p) = display.percent.filter(|_| display.unsupported.is_none()) {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let shown = values.get(&display.id).copied().unwrap_or(f64::from(p));
                            let suffix = if display.estimated {
                                "（估计）"
                            } else {
                                ""
                            };
                            ui.label(
                                RichText::new(format!("{shown:.0}%{suffix}"))
                                    .size(12.5)
                                    .color(MUTED),
                            );
                        });
                    }
                });
                if let Some(reason) = &display.unsupported {
                    ui.label(RichText::new(reason).size(11.5).color(MUTED));
                    ui.add_space(14.0);
                    continue;
                }
                let current = f64::from(display.percent.unwrap_or(50));
                let value = values.entry(display.id.clone()).or_insert(current);
                if dragging.as_deref() != Some(display.id.as_str()) {
                    *value = current;
                }
                let response = glass_slider(ui, &display.id, value, 0.0..=100.0, Some(1.0));
                let percent = value.round().clamp(0.0, 100.0) as u8;
                if response.drag_stopped() || (response.clicked() && !response.dragged()) {
                    service.release(&display.id, percent);
                    *dragging = None;
                } else if response.dragged() || response.changed() {
                    *dragging = Some(display.id.clone());
                    service.drag(&display.id, percent);
                }
                ui.add_space(8.0);
            }
        });
}
