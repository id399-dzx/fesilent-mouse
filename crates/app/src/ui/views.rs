//! 设备工作台：布局与连接围绕两台电脑组织，设置草稿只在明确操作后应用。

use super::*;
use crate::status::ConnectionPhase;
use egui::{Align, Color32, FontId, Layout, RichText, Stroke, Vec2};
use ms_core::control::ControlState;

#[path = "device_catalog.rs"]
mod device_catalog;
#[path = "liquid_glass.rs"]
mod liquid_glass;
#[path = "local_network.rs"]
mod local_network;
#[path = "motion.rs"]
mod motion;
#[path = "theme.rs"]
mod theme;
#[path = "tray_panel.rs"]
pub(super) mod tray_panel;
#[path = "workspace.rs"]
mod workspace;
pub(super) use motion::MotionState;
use theme::*;
use workspace::Side;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    Connection,
    Controls,
    Sharing,
    About,
}

impl Section {
    /// 预览模式下按 FESILENT_UI_PREVIEW_SECTION 选择首屏（connection/sharing/controls/about）。
    pub(super) fn from_preview_env() -> Self {
        match std::env::var("FESILENT_UI_PREVIEW_SECTION").ok().as_deref() {
            Some("files") if cfg!(windows) => Self::Sharing,
            Some("sharing") => Self::Sharing,
            Some("controls") => Self::Controls,
            Some("about") => Self::About,
            _ => Self::Connection,
        }
    }

    const NAV_ITEMS: [(Self, &'static str); 4] = [
        (Self::Connection, "工作空间"),
        (Self::Sharing, "共享记录"),
        (Self::Controls, "使用偏好"),
        (Self::About, "关于与诊断"),
    ];

    fn nav_index(self) -> usize {
        match self {
            Self::Connection => 0,
            Self::Sharing => 1,
            Self::Controls => 2,
            Self::About => 3,
        }
    }
}

pub(super) fn install_theme(ctx: &egui::Context, native_material: bool, dark: bool) {
    crate::device_model::spawn_detect_local();
    crate::battery::spawn_local_monitor();
    theme::set_native_material(native_material);
    theme::set_dark_mode(dark);
    theme::install(ctx);
}

pub(super) fn is_dark_theme() -> bool {
    theme::is_dark()
}

pub(super) fn paint_battery_icon(
    painter: &egui::Painter,
    rect: egui::Rect,
    percent: u8,
    charging: bool,
    outline: Color32,
    alpha: f32,
) {
    theme::paint_battery_icon(painter, rect, percent, charging, outline, alpha);
}

/// 模式 g × Liquid Glass (`GlassTabs` / `GlassLens`)：
/// 静止时为深色宝石玻璃胶囊，点击切换或按住期间膨胀为清澈高折射放大镜，弯曲并放大下方文字与轨道。
fn draw_segmented_pill(
    ui: &mut egui::Ui,
    pill: &mut motion::SlidingPill,
    labels: &[&str],
    selected: Option<usize>,
    min_size: Vec2,
    now: f64,
    reduced_motion: bool,
) -> Option<usize> {
    draw_segmented_pill_with(
        ui,
        pill,
        labels,
        selected,
        &[],
        min_size,
        now,
        reduced_motion,
    )
}

/// `marked` 中为 true 的选项文字淡化（如已被其他设备占用），仍可点击，由调用方决定含义。
#[allow(clippy::too_many_arguments)]
fn draw_segmented_pill_with(
    ui: &mut egui::Ui,
    pill: &mut motion::SlidingPill,
    labels: &[&str],
    selected: Option<usize>,
    marked: &[bool],
    min_size: Vec2,
    now: f64,
    reduced_motion: bool,
) -> Option<usize> {
    let mut clicked = None;
    let bar_id = ui.make_persistent_id((
        "glass_segmented_pill",
        labels.first().copied().unwrap_or(""),
    ));
    egui::Frame::new()
        .fill(track())
        .stroke(Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(255, 255, 255, 185),
        ))
        .corner_radius(20)
        .inner_margin(egui::Margin::same(3))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            // 先量出总宽，再在固定尺寸里从左到右排：父布局为从右到左时，
            // horizontal 会继承方向把选项倒序（曾显示成「下 右 上 左」）。
            let measure_font = medium_font(13.5);
            let measure_pad = Vec2::new(11.0, 5.0);
            let mut total = Vec2::ZERO;
            for label in labels {
                let size = ui
                    .painter()
                    .layout_no_wrap((*label).to_owned(), measure_font.clone(), Color32::WHITE)
                    .size();
                total.x += (size.x + measure_pad.x * 2.0).max(min_size.x);
                total.y = total.y.max((size.y + measure_pad.y * 2.0).max(min_size.y));
            }
            total.x += 2.0 * labels.len().saturating_sub(1) as f32;
            ui.allocate_ui_with_layout(total, Layout::left_to_right(Align::Center), |ui| {
                let container = ui.max_rect();
                let hover_idx = ui.painter().add(egui::Shape::Noop);
                let font = FontId::proportional(13.5);
                let active_font = medium_font(13.5);
                let padding = Vec2::new(11.0, 5.0);

                let mut items = Vec::with_capacity(labels.len());
                let mut next_selected = selected;
                let mut selected_rect = None;
                let mut hovered_rect = None;
                let mut pointer_held = false;

                for (idx, label) in labels.iter().enumerate() {
                    let galley = ui.painter().layout_no_wrap(
                        (*label).to_owned(),
                        active_font.clone(),
                        Color32::WHITE,
                    );
                    let desired = Vec2::new(
                        (galley.size().x + padding.x * 2.0).max(min_size.x),
                        (galley.size().y + padding.y * 2.0).max(min_size.y),
                    );
                    let (rect, response) = ui.allocate_exact_size(desired, egui::Sense::click());
                    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                    let is_selected = selected == Some(idx);
                    if !is_selected && (response.hovered() || response.has_focus()) {
                        hovered_rect = Some(rect);
                    }
                    if response.is_pointer_button_down_on() {
                        pointer_held = true;
                    }
                    if response.clicked() {
                        clicked = Some(idx);
                        next_selected = Some(idx);
                    }
                    if next_selected == Some(idx) {
                        selected_rect = Some(rect);
                    }
                    items.push((idx, *label, rect, response.hovered()));
                }

                if let Some(rect) = hovered_rect {
                    ui.painter().set(
                        hover_idx,
                        egui::Shape::rect_filled(
                            rect,
                            18.0,
                            Color32::from_rgba_unmultiplied(20, 21, 25, 11),
                        ),
                    );
                }

                let frame = pill.update_optional(
                    next_selected,
                    selected_rect,
                    container,
                    motion::Axis::Horizontal,
                    now,
                    reduced_motion,
                );

                // 第 1 层：先绘制全部选项的轨道底层文字，供滑动中的清澈凸透镜实时采样放大与折射
                for (idx, label, rect, hovered) in &items {
                    let base_col = if *hovered { ink() } else { muted() };
                    let base_col = if marked.get(*idx).copied().unwrap_or(false) {
                        base_col.gamma_multiply(0.45)
                    } else {
                        base_col
                    };
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        *label,
                        font.clone(),
                        base_col,
                    );
                }

                // 第 2 层：GPU 液态玻璃透镜（静止为深色宝石玻璃胶囊，滑动/长按时膨胀为清澈放大镜）
                let mut travel = 0.0_f32;
                if frame.alpha > 0.01 && frame.rect.is_finite() {
                    let glass = liquid_glass::context_glass(ui.ctx());
                    if let Ok(mut engine) = glass.lock() {
                        let (lens_shape, t) = engine.update_tab_lens(
                            bar_id,
                            frame.rect,
                            frame.animating,
                            pointer_held,
                            true,
                            frame.alpha,
                        );
                        travel = t;
                        ui.painter().add(lens_shape);
                    } else {
                        ui.painter().rect_filled(
                            frame.rect,
                            18.0,
                            PRIMARY.gamma_multiply(frame.alpha),
                        );
                    }
                }

                // 第 3 层：静止落稳后的高对比度表层选中文字（透镜滑行期间平滑退隐以露出折射放大文字）
                let resting_alpha = ((1.0 - travel).powi(2) * frame.alpha).clamp(0.0, 1.0);
                if resting_alpha > 0.01 {
                    for (idx, label, rect, _) in &items {
                        let overlap = if frame.rect.is_finite() && rect.area() > 0.0 {
                            (frame.rect.intersect(*rect).area() / rect.area()).clamp(0.0, 1.0)
                        } else if next_selected == Some(*idx) {
                            1.0
                        } else {
                            0.0
                        };
                        if overlap > 0.55 {
                            ui.painter().text(
                                rect.center(),
                                egui::Align2::CENTER_CENTER,
                                *label,
                                active_font.clone(),
                                Color32::WHITE.gamma_multiply(resting_alpha * overlap),
                            );
                        }
                    }
                }

                if frame.animating {
                    ui.ctx().request_repaint();
                }
            });
        });
    clicked
}

/// 内容列最大宽度：宽窗口下内容随窗口变宽，超过后两侧留白。
const CONTENT_MAX: f32 = 1120.0;

/// 页面左右边距：窄窗口收窄。
fn page_margin(window_width: f32) -> f32 {
    if window_width < 760.0 { 14.0 } else { 22.0 }
}

/// 顶栏/底栏与正文对齐用：（左侧缩进，内容宽）。与中央面板的边距和最大宽度一致。
fn content_span(window_width: f32) -> (f32, f32) {
    let margin = page_margin(window_width);
    let inner = (window_width - margin * 2.0).max(0.0);
    let span = inner.min(CONTENT_MAX);
    (margin + (inner - span) * 0.5, span)
}

/// 品牌标志的 X/Z 组合笔画：以底板中心为原点、底板边长为 1 的凸四边形，
/// 取自用户上传的图标原图（icons/source/fesilent-user-icon.png）逐行测量。
const LOGO_STROKES: [[(f32, f32); 4]; 5] = [
    [
        (-0.3319, -0.3308),
        (0.1803, -0.3308),
        (0.1137, -0.2573),
        (-0.2707, -0.2573),
    ],
    [
        (0.2431, -0.3308),
        (0.3526, -0.3308),
        (-0.2408, 0.3308),
        (-0.3526, 0.3308),
    ],
    [
        (-0.2293, -0.2021),
        (-0.1313, -0.2021),
        (-0.0387, -0.0873),
        (-0.0886, -0.0312),
    ],
    [
        (0.0725, 0.0371),
        (0.3204, 0.3308),
        (0.2178, 0.3308),
        (0.0209, 0.0926),
    ],
    [
        (-0.1172, 0.2665),
        (0.1123, 0.2665),
        (0.1641, 0.3308),
        (-0.1745, 0.3308),
    ],
];

/// 在 `plate` 底板上画 X/Z 标志笔画。
fn paint_logo_glyph(painter: &egui::Painter, plate: egui::Rect, color: Color32) {
    let c = plate.center();
    let side = plate.width().min(plate.height());
    for stroke in &LOGO_STROKES {
        let points = stroke
            .iter()
            .map(|&(x, y)| c + Vec2::new(x * side, y * side))
            .collect();
        painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
    }
}

fn brand(ui: &mut egui::Ui, with_name: bool) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 9.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(26.0), egui::Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(rect, 6.5, PRIMARY);
        paint_logo_glyph(painter, rect, Color32::WHITE);
        if with_name {
            ui.label(medium_text("Fesilent Mouse", 15.0));
        }
    });
}

impl App {
    pub(super) fn draw(&mut self, ctx: &egui::Context) {
        // 预览素材采集模式下保持低频重绘，让采集请求能在下一帧被处理。
        if self.ui_preview && std::env::var_os("FESILENT_UI_CAPTURE_DIR").is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }
        if self.quitting || self.pending_forget_device.is_some() || self.forget_all_pending {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.spinner();
                ui.label(if self.quitting {
                    "正在释放输入并退出…"
                } else {
                    "正在撤销本机配对，请稍候…"
                });
            });
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }
        self.set_toggle_text(self.handle.is_running());
        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::W)) {
            self.hide_requested = true;
        }
        // 绘制期间只用配置快照，不持有跨线程锁。
        let mut cfg = self.config.lock().map(|c| c.clone()).unwrap_or_default();
        let previous_clipboard = cfg.clipboard;
        // 只有真实完成TLS/SAS的连接才能进入已保存清单；发现广播不授予身份。
        let mut registered = false;
        if self.handle.status.connected()
            && let Some(fp) = self.handle.status.peer_fingerprint()
        {
            let hex = ms_core::topology::DeviceId::from_fingerprint(fp).to_string();
            if cfg.devices.record(&hex).is_none() {
                // 名称优先用对端广播的电脑名，其次是它报告的机型，最后才是编号。
                let nearby_name = self
                    .handle
                    .status
                    .nearby()
                    .into_iter()
                    .find(|peer| hex.starts_with(&peer.device_id))
                    .map(|peer| peer.name)
                    .filter(|name| !name.is_empty() && name != "Fesilent Mouse");
                let name = nearby_name
                    .or_else(|| self.handle.status.peer_model(fp).map(|model| model.name))
                    .unwrap_or_else(|| format!("设备 {}", cfg.devices.records.len() + 1));
                let legacy_side = match cfg.side.as_str() {
                    "left" => ms_proto::Edge::Left,
                    "top" => ms_proto::Edge::Top,
                    "bottom" => ms_proto::Edge::Bottom,
                    _ => ms_proto::Edge::Right,
                };
                match cfg.devices.upsert_authenticated(
                    fp,
                    &name,
                    cfg.connect.as_deref(),
                    legacy_side,
                ) {
                    Ok(()) => {
                        if cfg.devices.active_target.is_none() {
                            let _ = cfg.devices.select(&hex);
                        }
                        if cfg.devices.active_target.is_none() {
                            self.connection_notice = Some(
                                "新设备已保存，请在我的设备中设置空闲方位并选择连接目标。".into(),
                            );
                        }
                        registered = true;
                    }
                    Err(error) => self.form_error = Some(error),
                }
            }
        }
        let mut dirty = registered;
        let now = ctx.input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        liquid_glass::bind_context_glass(ctx, &self.motion.glass);
        if let Ok(mut glass) = self.motion.glass.lock() {
            glass.begin_frame(ctx, now, reduced_motion);
        }
        paint_window_backdrop(ctx);
        let nav_axis = motion::Axis::Horizontal;
        let mut animating = false;

        self.draw_footer(ctx, &cfg);
        egui::TopBottomPanel::top("workspace_header")
            .frame(
                egui::Frame::new()
                    .fill(bar_fill())
                    .stroke(Stroke::new(
                        1.0_f32,
                        if cfg!(windows) && is_dark() {
                            border_subtle()
                        } else {
                            Color32::from_rgba_unmultiplied(226, 231, 242, 235)
                        },
                    ))
                    .inner_margin(egui::Margin::symmetric(0, 10)),
            )
            .show(ctx, |ui| {
                let (pad, span) = content_span(ui.available_width());
                ui.horizontal(|ui| {
                    ui.add_space(pad);
                    ui.allocate_ui_with_layout(
                        Vec2::new(span, 38.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 16.0;
                            // 窄窗口只留品牌图标，给导航标签让出空间。
                            brand(ui, span >= 720.0);
                            ui.add_space(4.0);
                            animating |= self.draw_navigation(ui, now, reduced_motion);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                self.draw_header_status_pill(ui);
                            });
                        },
                    );
                });
            });

        let section_frame = self.motion.section_content.update(
            self.section.nav_index(),
            nav_axis,
            now,
            reduced_motion,
        );
        animating |= section_frame.animating;

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(Color32::TRANSPARENT)
                    .inner_margin(egui::Margin::symmetric(
                        page_margin(ctx.screen_rect().width()) as i8,
                        18,
                    )),
            )
            .show(ctx, |ui| {
                page_background(ui);
                egui::ScrollArea::vertical()
                    .id_salt(("workspace_scroll", self.section as u8))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let available = ui.available_width();
                        let max_content_width = CONTENT_MAX.min(available);
                        let side_pad = ((available - max_content_width) * 0.5).max(0.0);
                        ui.horizontal(|ui| {
                            if side_pad > 0.5 {
                                ui.add_space(side_pad);
                            }
                            ui.vertical(|ui| {
                                ui.set_width(max_content_width);
                                let transform = egui::emath::TSTransform::from_translation(
                                    section_frame.offset,
                                );
                                ui.with_visual_transform(transform, |ui| {
                                    if section_frame.alpha < 0.999 {
                                        ui.multiply_opacity(section_frame.alpha);
                                    }
if self.section!=Section::Connection && (!cfg!(windows)||self.section!=Section::Sharing){
                                        let (title, subtitle) = match self.section {
                                            Section::Sharing => (
                                                "共享记录",
                                                "跨机文件传输进度与本次运行的剪贴板同步记录。",
                                            ),
                                            Section::Controls => (
                                                "使用偏好",
                                                "控制模式、跨屏手感、快捷键与自启设置，更改自动保存。",
                                            ),
                                            Section::About => (
                                                "关于与诊断",
                                                "运行状态概览、日志诊断导出与应用版本信息。",
                                            ),
                                            Section::Connection => ("", ""),
                                        };
                                        ui.allocate_ui_with_layout(
                                            Vec2::new(ui.available_width(), 28.0),
                                            Layout::left_to_right(Align::Center),
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = 12.0;
                                                ui.label(medium_text(title, 18.0));
                                                ui.label(
                                                    RichText::new(subtitle)
                                                        .size(12.5)
                                                        .color(muted()),
                                                );
                                            },
                                        );
                                        ui.add_space(10.0);
                                    }
                                    if let Some(error) = self.form_error.clone() {
                                        notice(ui, &error, ERROR);
                                        ui.add_space(10.0);
                                    }
                                    if self.section != Section::Connection
                                        && self.handle.status.last_error().is_some()
                                        && let Some(error) = self.handle.status.last_error()
                                    {
                                        notice(ui, &error, ERROR);
                                        if ui.link("查看连接与设备").clicked() {
                                            self.section = Section::Connection;
                                        }
                                        ui.add_space(10.0);
                                    }
                                    match self.section {
                                        Section::Connection => {
                                            self.draw_connection(ui, &mut cfg, &mut dirty)
                                        }
                                        Section::Controls => {
                                            self.draw_controls(ui, &mut cfg, &mut dirty)
                                        }
                                        Section::Sharing => {
                                            self.draw_sharing(ui, &mut cfg, &mut dirty)
                                        }
                                        Section::About => {
                                            self.draw_about(ui, &mut cfg, &mut dirty)
                                        }
                                    }
                                    ui.add_space(10.0);
                                });
                            });
                        });
                    });
            });

        self.draw_align_card(ctx, &mut cfg, &mut dirty);

        if dirty
            && self.store_config(&cfg)
            && previous_clipboard != cfg.clipboard
            && self.handle.is_running()
        {
            // 剪贴板工作任务按会话建立，开关变化需要安全重连。
            self.handle.stop();
            self.handle.start();
            self.settings_notice = Some((
                "共享设置已保存，正在重新连接".into(),
                std::time::Instant::now(),
            ));
        }
        self.draw_pairing_dialog(ctx);
        self.draw_forget_confirmation(ctx);
        if let Ok(mut glass) = self.motion.glass.lock() {
            animating |= glass.end_frame();
        }
        if animating {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn draw_header_status_pill(&mut self, ui: &mut egui::Ui) {
        let running = self.handle.is_running();
        let connected = self.handle.status.connected() && running;
        let locked = connected && self.handle.status.local_locked();
        let phase = self.handle.status.phase();
        let (dot_color, text) = if locked {
            (PURPLE, "已锁定".to_owned())
        } else if connected {
            let suffix = self
                .handle
                .status
                .rtt_ms()
                .map(|rtt| format!(" · {rtt} ms"))
                .unwrap_or_default();
            (GREEN, format!("已连接{suffix}"))
        } else if running {
            match phase {
                ConnectionPhase::Reconnecting => (AMBER, "重连中".to_owned()),
                ConnectionPhase::Pairing => (AMBER, "待配对".to_owned()),
                _ => (PURPLE, "等待连接".to_owned()),
            }
        } else if phase == ConnectionPhase::PermissionRequired {
            (AMBER, "需授权".to_owned())
        } else {
            (muted(), "未连接".to_owned())
        };

        let pill_bg_idx = ui.painter().add(egui::Shape::Noop);
        let resp = egui::Frame::new()
            .fill(Color32::TRANSPARENT)
            .corner_radius(20)
            .inner_margin(egui::Margin::symmetric(13, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    let (dot, _) = ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot.center(), 3.8, dot_color);
                    ui.label(medium_text(text, 12.5));
                });
            })
            .response
            .interact(egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if let Ok(engine) = self.motion.glass.lock() {
            let pad = Vec2::new(14.0, 14.0);
            let pr = resp.rect;
            let canvas_rect = egui::Rect::from_min_max(pr.min - pad, pr.max + pad);
            let hover_clear = if resp.hovered() { 0.36 } else { 0.68 };
            let params = liquid_glass::LensDrawParams {
                center_pt: pr.center() - canvas_rect.min,
                half_pt: pr.size() * 0.5,
                radius_pt: pr.height() * 0.5,
                bevel_pt: pr.height() * 0.46,
                refract_pt: 16.0,
                mag: 0.0,
                disp: 0.14,
                blur_c: 0.4,
                blur_e: 2.2,
                blur_sigma_pt: 0.0,
                frost: hover_clear,
                frost_center: if cfg!(windows) && is_dark() {
                    [0.16, 0.19, 0.27]
                } else {
                    [1.0; 3]
                },
                frost_edge: if cfg!(windows) && is_dark() {
                    [0.19, 0.23, 0.32]
                } else {
                    [0.955, 0.97, 0.996]
                },
                surface_rgb: [0.96, 0.97, 0.99],
                rim: if cfg!(windows) && is_dark() {
                    0.22
                } else {
                    0.60
                },
                caustic: 0.07,
                inner: 0.05,
                top_refl: 0.11,
                shadow_opacity: 0.07,
                shadow_soft_pt: 8.0,
                shadow_off_pt: 2.5,
                stretch: Vec2::splat(1.0),
                shift_pt: Vec2::ZERO,
                light_dir: Vec2::new(0.4, -0.9),
                light_mix: 0.5,
                press_light: [0.0; 4],
                body_x_pt: 0.0,
                droplet_pt: [0.0; 3],
                near_count: 0,
                near_boxes_pt: [[0.0; 4]; 2],
                near_shapes_pt: [[0.0; 2]; 2],
                alpha: 1.0,
            };
            ui.painter()
                .set(pill_bg_idx, engine.make_lens_shape(canvas_rect, params));
        }
        if resp.clicked() {
            self.section = Section::Connection;
        }
    }

    fn draw_navigation(&mut self, ui: &mut egui::Ui, now: f64, reduced_motion: bool) -> bool {
        let mut animating = false;
        let nav_id = ui.make_persistent_id("glass_top_navigation_lens");
        egui::Frame::new()
            .fill(track())
            .stroke(Stroke::new(
                1.0_f32,
                Color32::from_rgba_unmultiplied(255, 255, 255, 190),
            ))
            .corner_radius(20)
            .inner_margin(egui::Margin::same(3))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.horizontal(|ui| {
                    let container = ui.max_rect();
                    let hover_idx = ui.painter().add(egui::Shape::Noop);
                    let idle_font = FontId::proportional(13.5);
                    let active_font = medium_font(13.5);

                    let mut items = Vec::with_capacity(Section::NAV_ITEMS.len());
                    let mut selected_rect = egui::Rect::NOTHING;
                    let mut hovered_rect = None;
                    let mut pointer_held = false;

                    for (index, (section, label)) in Section::NAV_ITEMS.iter().enumerate() {
                        let galley = ui.painter().layout_no_wrap(
                            (*label).to_owned(),
                            active_font.clone(),
                            ink(),
                        );
                        let desired = Vec2::new(galley.size().x + 26.0, 30.0);
                        let (rect, response) =
                            ui.allocate_exact_size(desired, egui::Sense::click());
                        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                        if response.is_pointer_button_down_on() {
                            pointer_held = true;
                        }
                        if response.clicked() {
                            self.section = *section;
                        }
                        if self.section != *section && (response.hovered() || response.has_focus())
                        {
                            hovered_rect = Some(rect);
                        }
                        if self.section == *section {
                            selected_rect = rect;
                        }
                        items.push((index, *section, *label, rect, response.hovered()));
                    }

                    if let Some(rect) = hovered_rect {
                        ui.painter().set(
                            hover_idx,
                            egui::Shape::rect_filled(
                                rect,
                                18.0,
                                Color32::from_rgba_unmultiplied(20, 21, 25, 11),
                            ),
                        );
                    }

                    let pill = self.motion.nav_pill.update(
                        self.section.nav_index(),
                        selected_rect,
                        container,
                        motion::Axis::Horizontal,
                        now,
                        reduced_motion,
                    );

                    // 第 1 层：绘制轨道底层全部导航标签，供滑行中的清澈凸透镜实时放大折射
                    for (_, _, label, rect, hovered) in &items {
                        let idle_color = if *hovered { ink() } else { muted() };
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            *label,
                            idle_font.clone(),
                            idle_color,
                        );
                    }

                    // 第 2 层：GPU 液态玻璃滑动凸透镜（静止为高透白瓷胶囊，切换/按住时膨胀为清澈放大镜）
                    let mut travel = 0.0_f32;
                    if pill.rect.is_finite() {
                        if let Ok(mut engine) = self.motion.glass.lock() {
                            let (lens_shape, t) = engine.update_tab_lens(
                                nav_id,
                                pill.rect,
                                pill.animating,
                                pointer_held,
                                cfg!(windows) && is_dark(),
                                pill.alpha,
                            );
                            travel = t;
                            ui.painter().add(lens_shape);
                        } else {
                            ui.painter().rect_filled(
                                pill.rect,
                                18.0,
                                (if cfg!(windows) && is_dark() {
                                    track()
                                } else {
                                    Color32::WHITE
                                })
                                .gamma_multiply(pill.alpha),
                            );
                        }
                    }

                    // 第 3 层：静止落稳后的锐利表层中粗体导航文字
                    let resting_alpha = ((1.0 - travel).powi(2) * pill.alpha).clamp(0.0, 1.0);
                    if resting_alpha > 0.01 {
                        for (_, section, label, rect, _) in &items {
                            let overlap = if pill.rect.is_finite() && rect.area() > 0.0 {
                                (pill.rect.intersect(*rect).area() / rect.area()).clamp(0.0, 1.0)
                            } else if self.section == *section {
                                1.0
                            } else {
                                0.0
                            };
                            if overlap > 0.55 {
                                ui.painter().text(
                                    rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    *label,
                                    active_font.clone(),
                                    ink().gamma_multiply(resting_alpha * overlap),
                                );
                            }
                        }
                    }

                    animating = pill.animating;
                });
            });
        animating
    }

    fn draw_footer(&mut self, ctx: &egui::Context, cfg: &Config) {
        let now = ctx.input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        let mut footer_animating = false;
        egui::TopBottomPanel::bottom("workspace_footer")
            .frame(
                egui::Frame::new()
                    .fill(bar_fill())
                    .stroke(Stroke::new(
                        1.0_f32,
                        if cfg!(windows) && is_dark() {
                            border_subtle()
                        } else {
                            Color32::from_rgba_unmultiplied(226, 231, 242, 235)
                        },
                    ))
                    .inner_margin(egui::Margin::symmetric(0, 8)),
            )
            .show(ctx, |ui| {
                let items = transfers::center().snapshot();
                let active: Vec<_> = items
                    .iter()
                    .filter(|item| matches!(item.phase, Phase::Active | Phase::Confirm))
                    .collect();
                let pending = active
                    .iter()
                    .filter(|item| item.phase == Phase::Confirm)
                    .count();
                let (pad, span) = content_span(ui.available_width());
                ui.horizontal(|ui| {
                    ui.add_space(pad);
                    ui.allocate_ui_with_layout(
                        Vec2::new(span, 28.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            if pending > 0 {
                                ui.label(
                                    RichText::new(format!("{pending} 项文件等待发送确认"))
                                        .size(12.5)
                                        .color(AMBER),
                                );
                            } else if !active.is_empty() {
                                let total = active
                                    .iter()
                                    .fold(0_u64, |sum, item| sum.saturating_add(item.total));
                                let done = active
                                    .iter()
                                    .fold(0_u64, |sum, item| sum.saturating_add(item.transferred));
                                ui.label(
                                    RichText::new(format!("{} 个文件传输中", active.len()))
                                        .size(12.5)
                                        .color(PURPLE),
                                );
                                if total > 0 {
                                    let target_fraction =
                                        (done as f32 / total as f32).clamp(0.0, 1.0);
                                    let (smooth_fraction, anim) = self
                                        .motion
                                        .progress
                                        .update_footer(target_fraction, now, reduced_motion);
                                    footer_animating |= anim;
                                    ui.add(
                                        egui::ProgressBar::new(smooth_fraction)
                                            .desired_width(115.0)
                                            .fill(PURPLE),
                                    );
                                }
                            } else {
                                let (dot, _) =
                                    ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                                ui.painter().circle_filled(
                                    dot.center(),
                                    3.2,
                                    if cfg.clipboard
                                        && (!cfg!(windows) || self.handle.status.connected())
                                    {
                                        GREEN
                                    } else {
                                        muted()
                                    },
                                );
                                let sharing = if cfg!(windows)
                                    && cfg.clipboard
                                    && !self.handle.status.connected()
                                {
                                    "剪贴板已开启 · 等待连接"
                                } else if cfg.clipboard {
                                    "剪贴板同步已开启"
                                } else {
                                    "剪贴板同步已关闭"
                                };
                                ui.label(RichText::new(sharing).size(12.5).color(muted()));
                                if !cfg!(windows) {
                                    ui.label(
                                        RichText::new("· 暂无文件传输").size(12.5).color(muted()),
                                    );
                                }
                            }
                            if (!cfg!(windows) || self.section != Section::Sharing || pending > 0)
                                && compact_button(
                                    ui,
                                    if pending > 0 {
                                        "查看并确认"
                                    } else {
                                        "共享记录"
                                    },
                                )
                                .clicked()
                            {
                                self.section = Section::Sharing;
                                #[cfg(windows)]
                                if pending > 0 {
                                    self.sharing_files = true;
                                }
                                self.motion.progress.trigger_transfer_highlight(now);
                            }
                            if let Some((message, when)) = &self.settings_notice {
                                let (alpha, anim) =
                                    motion::notice_alpha(when.elapsed().as_secs_f32(), 4.0);
                                footer_animating |= anim;
                                if alpha > 0.01 {
                                    ui.label(
                                        RichText::new(message)
                                            .size(12.5)
                                            .color(GREEN.gamma_multiply(alpha)),
                                    );
                                }
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "{} 切换 · {} 锁定",
                                        cfg.switch_shortcut.label(),
                                        cfg.lock_shortcut.label()
                                    ))
                                    .monospace()
                                    .size(12.0)
                                    .color(muted()),
                                );
                            });
                        },
                    );
                });
            });
        if footer_animating {
            ctx.request_repaint();
        }
    }

    pub(super) fn store_config(&mut self, cfg: &Config) -> bool {
        let mut normalized = cfg.clone();
        normalized.normalize();
        if let Some(active) = normalized.devices.active_target.clone() {
            let side = match normalized.side.as_str() {
                "left" => ms_proto::Edge::Left,
                "top" => ms_proto::Edge::Top,
                "bottom" => ms_proto::Edge::Bottom,
                _ => ms_proto::Edge::Right,
            };
            if let Err(error) = normalized.devices.set_placement(
                &active,
                Some(crate::devices::DevicePlacement {
                    side,
                    offset_px: normalized.display_offset,
                }),
            ) {
                self.form_error = Some(error);
                return false;
            }
        }
        if let Err(error) = normalized.devices.validate() {
            self.form_error = Some(error);
            return false;
        }
        let cfg = &normalized;
        if !self.ui_preview
            && let Err(error) = config::save(cfg)
        {
            self.form_error = Some(format!("设置保存失败：{error}"));
            return false;
        }
        let updated = match self.config.lock() {
            Ok(mut shared) => {
                *shared = cfg.clone();
                true
            }
            Err(_) => false,
        };
        if updated {
            cliphist::set_cap(cfg.clip_history);
            cliphist::set_retention(cfg.clip_retention);
            self.sync_capsule_mode_from_config();
            self.sync_theme_from_config();
            self.settings_notice = Some(("设置已保存".into(), std::time::Instant::now()));
            true
        } else {
            self.form_error = Some("暂时无法更新设置，请重试。".to_owned());
            false
        }
    }

    fn apply_connection(&mut self, cfg: &mut Config, restart: bool) -> bool {
        if transfers::center().has_active() {
            self.form_error = Some("请先完成或取消文件传输，再更改连接。".into());
            return false;
        }
        let address = if !self.can_initiate_here(cfg) {
            // Mac 固定等待接入，不再暴露容易造成两端主动拨号的地址表单。
            None
        } else if self.manual_connection {
            match config::normalize_peer_address(&self.peer_ip) {
                Ok(Some(address)) => Some(address),
                Ok(None) => {
                    self.form_error = Some("请输入对端的 IP，或选择自动发现。".into());
                    return false;
                }
                Err(error) => {
                    self.form_error = Some(error);
                    return false;
                }
            }
        } else {
            None
        };
        cfg.connect = address;
        if let Some(target) = &cfg.devices.active_target
            && let Some(record) = cfg
                .devices
                .records
                .iter_mut()
                .find(|record| &record.fingerprint == target)
        {
            record.address = cfg.connect.clone();
        }
        if !self.store_config(cfg) {
            return false;
        }
        if let Some(address) = &cfg.connect {
            self.peer_ip = address.clone();
        }
        self.form_error = None;
        self.handle.status.clear_error();
        if restart && self.handle.is_running() {
            self.handle.stop();
        }
        self.handle.start();
        self.connection_notice = Some(
            if !self.can_initiate_here(cfg) {
                "正在等待已配对的电脑连接。"
            } else {
                "连接设置已应用。"
            }
            .into(),
        );
        true
    }

    fn draw_connection_status(&mut self, ui: &mut egui::Ui, cfg: &mut Config) {
        let running = self.handle.is_running();
        let phase = self.handle.status.phase();
        let permission = daemon::input_permission_granted();
        let needs_permission = self.is_mac_ui() && !permission && !self.ui_preview;
        let ready_to_retry =
            permission_ready_to_retry(self.is_mac_ui(), permission, running, phase);
        let (title, detail, color) = if needs_permission {
            (
                "需要辅助功能权限".to_owned(),
                "在这台 Mac 上允许 Fesilent Mouse 控制键盘与鼠标。".to_owned(),
                AMBER,
            )
        } else if ready_to_retry {
            (
                "辅助功能授权已就绪".to_owned(),
                "点击重新连接，恢复键鼠共享。".to_owned(),
                GREEN,
            )
        } else if self.handle.status.connected() && running {
            let control = if self.handle.status.local_locked() {
                "已临时锁在本机"
            } else {
                match self.handle.status.control_state() {
                    ControlState::Remote => "当前控制对端设备",
                    ControlState::Controlled => "正在接收对端的键鼠输入",
                    ControlState::Local => "当前使用本机键鼠",
                }
            };
            let quality = self
                .handle
                .status
                .rtt_ms()
                .filter(|_| !cfg!(windows))
                .map(|rtt| format!(" · 延迟 {rtt} ms"))
                .unwrap_or_default();
            (
                "设备已连接".to_owned(),
                format!(
                    "{}{control}{quality}",
                    cfg.devices
                        .active()
                        .map(|d| format!("{} · ", d.name))
                        .unwrap_or_default()
                ),
                GREEN,
            )
        } else {
            let (title, detail, color) = match phase {
                ConnectionPhase::Discovering => (
                    "正在搜索设备",
                    "请确认两台电脑连接同一局域网，且另一台已打开 Fesilent Mouse 并启用互控。",
                    PURPLE,
                ),
                ConnectionPhase::Listening => (
                    "等待对端接入",
                    "在另一台电脑上打开 Fesilent Mouse 并启用互控，会自动连接这台电脑。",
                    PURPLE,
                ),
                ConnectionPhase::Connecting => ("正在连接设备", "正在与对端建立加密连接。", PURPLE),
                ConnectionPhase::Pairing => (
                    "请确认配对码",
                    "核对两台电脑上的六位配对码，确认是你要连接的设备。",
                    AMBER,
                ),
                ConnectionPhase::Reconnecting => (
                    "连接中断，正在重连",
                    "确认对端仍在运行，或展开连接管理检查地址。",
                    AMBER,
                ),
                ConnectionPhase::PermissionRequired => (
                    "需要辅助功能权限",
                    "请在 Mac 的系统设置中完成授权后重试。",
                    AMBER,
                ),
                ConnectionPhase::Failed => (
                    "暂时无法连接",
                    "检查下面的提示，处理后点击重新连接。",
                    ERROR,
                ),
                _ if running => ("正在准备连接", "正在准备设备与网络服务。", PURPLE),
                _ => (
                    if cfg!(windows) {
                        "连接已暂停"
                    } else {
                        "尚未连接设备"
                    },
                    "准备好后连接设备，即可开始共享键鼠与剪贴板。",
                    muted(),
                ),
            };
            (title.to_owned(), detail.to_owned(), color)
        };
        let detail = if phase == ConnectionPhase::Reconnecting {
            self.handle
                .status
                .retry_seconds()
                .map(|seconds| format!("{detail} · {seconds} 秒后重试"))
                .unwrap_or(detail)
        } else {
            detail
        };
        let now = ui.ctx().input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        let pulsing = running
            && !self.handle.status.connected()
            && matches!(
                phase,
                ConnectionPhase::Discovering
                    | ConnectionPhase::Listening
                    | ConnectionPhase::Connecting
                    | ConnectionPhase::Reconnecting
            );
        let status_frame = self
            .motion
            .status
            .update(&title, color, pulsing, now, reduced_motion);
        if status_frame.animating {
            ui.ctx().request_repaint();
        }
        let card_top = ui.cursor().min;
        card(ui, "", "", |ui| {
            let summary = |ui: &mut egui::Ui| {
                ui.scope(|ui| {
                    if status_frame.text_alpha < 0.999 {
                        ui.multiply_opacity(status_frame.text_alpha);
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let (dot, _) =
                            ui.allocate_exact_size(Vec2::splat(14.0), egui::Sense::hover());
                        if let Some(radius) = status_frame.pulse_radius {
                            ui.painter().circle_filled(
                                dot.center(),
                                radius,
                                status_frame
                                    .dot_color
                                    .gamma_multiply(status_frame.pulse_alpha),
                            );
                        }
                        ui.painter()
                            .circle_filled(dot.center(), 4.2, status_frame.dot_color);
                        ui.label(medium_text(&title, 16.0));
                    });
                    ui.add_space(2.0);
                    if cfg!(windows) {
                        ui.add(
                            egui::Label::new(RichText::new(&detail).size(12.5).color(muted()))
                                .truncate(),
                        )
                        .on_hover_text(&detail);
                    } else {
                        ui.label(RichText::new(&detail).size(12.5).color(muted()));
                    }
                });
            };
            let compact = cfg!(windows)
                && running
                && self.handle.status.connected()
                && ui.available_width() >= 522.;
            if !compact {
                summary(ui);
            }
            if self.handle.status.pending_pairing().is_none() {
                self.motion
                    .pairing_modal
                    .set_anchor(card_top + Vec2::new(ui.available_width() * 0.5, 48.0));
            }
            if !cfg!(windows) {
                self.draw_local_addresses(ui, cfg);
            }
            if let Some(message) = &self.connection_notice {
                ui.add_space(4.0);
                ui.label(RichText::new(message).small().color(GREEN));
            }
            let mut actions = |ui: &mut egui::Ui| {
                ui.horizontal_wrapped(|ui| {
                    if cfg!(windows)
                        && phase == ConnectionPhase::Reconnecting
                        && !transfers::center().has_active()
                        && secondary_button(ui, "立即重试").clicked()
                    {
                        self.apply_connection(cfg, true);
                    }
                    if needs_permission {
                        if primary_button(ui, "打开系统设置并授权").clicked() {
                            daemon::open_input_permission_settings();
                        }
                    } else {
                        let label = if running {
                            if self.handle.status.connected() {
                                "暂停连接"
                            } else {
                                if cfg!(windows) && phase == ConnectionPhase::Reconnecting {
                                    "停止重试"
                                } else {
                                    "取消连接"
                                }
                            }
                        } else if ready_to_retry || self.handle.status.last_error().is_some() {
                            "重新连接"
                        } else if self.is_mac_ui() {
                            "等待对端接入"
                        } else {
                            "连接设备"
                        };
                        let enabled = running || !transfers::center().has_active();
                        if ui
                            .add_enabled_ui(enabled, |ui| {
                                if cfg!(windows) && running {
                                    secondary_button(ui, label)
                                } else if running {
                                    danger_solid_button(ui, label)
                                } else {
                                    success_button(ui, label)
                                }
                            })
                            .inner
                            .clicked()
                        {
                            if running {
                                self.handle.stop();
                            } else {
                                self.apply_connection(cfg, false);
                            }
                        }
                    }
                    if self.handle.status.connected()
                        && secondary_button(
                            ui,
                            if self.handle.status.local_locked() {
                                "解除临时锁定"
                            } else {
                                "暂时锁在本机"
                            },
                        )
                        .clicked()
                    {
                        self.handle
                            .status
                            .request_local_lock(!self.handle.status.local_locked());
                        if self.ui_preview {
                            self.handle
                                .status
                                .set_local_locked(!self.handle.status.local_locked());
                        }
                    }
                    if cfg!(windows)
                        && secondary_button(ui, "外设电量")
                            .on_hover_text("打开屏幕与外设，查看本机和对端电量")
                            .clicked()
                    {
                        let _ = self.proxy.send_event(UserEvent::OpenCapsuleScreen);
                    }
                    if let Some(address) = self.handle.status.peer_address() {
                        if !compact {
                            ui.label(RichText::new(address).small().monospace().color(muted()));
                        }
                    } else if running
                        && !self.handle.status.connected()
                        && !self.is_mac_ui()
                        && ui.link("找不到设备？检查连接方式").clicked()
                    {
                        ui.ctx().data_mut(|data| {
                            data.insert_temp(egui::Id::new("show_connection_details"), true)
                        });
                    }
                });
            };
            if compact {
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 337.).max(162.);
                    ui.allocate_ui_with_layout(
                        Vec2::new(w, 48.),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(w);
                            summary(ui);
                        },
                    );
                    ui.vertical(|ui| {
                        ui.add_space(5.);
                        actions(ui);
                    });
                });
            } else {
                ui.add_space(10.);
                actions(ui);
            }

            if needs_permission {
                ui.add_space(7.0);
                ui.label(RichText::new("开关已开启但仍提示？先完整退出软件，在辅助功能列表中移除旧条目，再添加“应用程序”中的 Fesilent Mouse 并开启权限，随后重新打开软件。").small().color(muted()));
            }
            if !ready_to_retry && let Some(error) = self.handle.status.last_error() {
                ui.add_space(7.0);
                ui.label(RichText::new(error).small().color(ERROR));
            }
        });
    }

    fn draw_local_addresses(&mut self, ui: &mut egui::Ui, cfg: &Config) {
        ui.add_space(10.0);
        // 方案 A：将本机连接地址整合进连接控制卡，消除冗余大卡片
        if cfg!(windows)
            && let Some(peer) = self.handle.status.peer_address()
        {
            ui.label(
                RichText::new(format!("对端地址  {peer}"))
                    .monospace()
                    .color(muted()),
            );
        }
        let port = cfg.port.unwrap_or(config::DEFAULT_PEER_PORT);
        let addresses = local_network::connection_addresses(&self.local_ips, port);
        surface_well(ui, |ui| {
            if addresses.is_empty() {
                ui.label(
                    RichText::new("暂未识别到局域网 IPv4，连接网络后自动更新。")
                        .size(12.5)
                        .color(muted()),
                );
            } else {
                for address in &addresses {
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), 26.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.label(RichText::new(address).monospace().size(13.5).color(ink()));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("复制地址")
                                                .font(medium_font(12.5))
                                                .color(PURPLE),
                                        )
                                        .fill(Color32::TRANSPARENT)
                                        .stroke(Stroke::NONE)
                                        .min_size(Vec2::new(56.0, 24.0)),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text("复制本机 IPv4 和监听端口")
                                    .clicked()
                                {
                                    ui.ctx().copy_text(address.clone());
                                    self.connection_notice = Some(format!("已复制 {address}"));
                                }
                            });
                        },
                    );
                }
            }
        });
    }

    fn first_pairing(&self, cfg: &Config) -> bool {
        cfg!(windows)
            && cfg.devices.records.is_empty()
            && !self.handle.status.connected()
            && !self.handle.is_running()
            && !self.manual_connection
            && self.handle.status.last_error().is_none()
    }
    fn draw_connection(&mut self, ui: &mut egui::Ui, cfg: &mut Config, dirty: &mut bool) {
        let editable = self.can_initiate_here(cfg);
        let side = Side::from_config(&cfg.side);
        let now = ui.ctx().input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);

        let setup = self.first_pairing(cfg);
        if cfg!(windows) && !setup {
            self.draw_connection_status(ui, cfg);
            ui.add_space(CARD_GAP);
        }
        if !setup {
            card_flush(ui, |ui| {
                // 标题栏不再自填白底：直接透出卡片的玻璃底色，避免直角白块盖住卡片上方圆角。
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(18, 12))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), 36.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 12.0;
                                ui.label(medium_text("空间排列", 16.0));
                                let hint = if !editable {
                                    if cfg!(windows) {
                                        "仅接收控制".to_owned()
                                    } else {
                                        "接收模式 · 可在使用偏好中开启 Mac 主控".to_owned()
                                    }
                                } else {
                                    format!(
                                        "向{}缘推入对端 · 向{}侧返回",
                                        side.label(),
                                        side.opposite().label()
                                    )
                                };
                                if !cfg!(windows) || ui.available_width() > 420.0 {
                                    ui.label(RichText::new(hint).size(12.5).color(muted()));
                                }
                                if cfg!(windows)
                                    && side.vertical()
                                    && compact_button(ui, "调整对齐").clicked()
                                {
                                    self.align_card_open = true;
                                }
                                if editable {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let selected = match side {
                                            Side::Left => 0,
                                            Side::Top => 1,
                                            Side::Right => 2,
                                            Side::Bottom => 3,
                                        };
                                        if let Some(clicked) = draw_segmented_pill(
                                            ui,
                                            &mut self.motion.side_pill,
                                            &["左", "上", "右", "下"],
                                            Some(selected),
                                            Vec2::new(34.0, 26.0),
                                            now,
                                            reduced_motion,
                                        ) {
                                            cfg.side = Side::ALL[clicked].key().to_owned();
                                            *dirty = true;
                                        }
                                    });
                                }
                            },
                        );
                    });
                let line_y = ui.cursor().min.y;
                ui.painter().hline(
                    ui.max_rect().x_range(),
                    line_y,
                    Stroke::new(1.0_f32, border_subtle()),
                );
                self.draw_device_workspace(ui, cfg, dirty);
            });
        }

        if self.handle.status.connected() && !cfg.onboarding_done {
            ui.add_space(12.0);
            card(ui, "连接成功，试试这三步", "", |ui| {
                ui.label("1. 朝对端所在边缘继续推鼠标，即可跨屏。");
                ui.label(format!(
                    "2. {} 切换/返回；{} 临时锁在本机。",
                    cfg.switch_shortcut.label(),
                    cfg.lock_shortcut.label()
                ));
                ui.label(
                    "3. 复制文件后跨屏，在对端粘贴；关闭窗口仍在托盘运行，托盘退出才结束共享。",
                );
                if secondary_button(ui, "知道了").clicked() {
                    cfg.onboarding_done = true;
                    *dirty = true;
                }
            });
        }

        if cfg!(windows) {
            if !setup {
                ui.add_space(CARD_GAP);
            }
            self.draw_device_catalog(ui, cfg, dirty);
        } else {
            // 2. 方案 A 双列 Bento 速控区：左列连接控制+地址，右列我的设备
            ui.add_space(CARD_GAP);
            bento_row(ui, "connection_devices", &[1.0, 1.0], 380.0, |ui, col| {
                if col == 0 {
                    self.draw_connection_status(ui, cfg);
                } else {
                    self.draw_device_catalog(ui, cfg, dirty);
                }
            });
        }

        // 3. 整宽：局域网里的附近设备
        ui.add_space(12.0);
        self.draw_nearby_devices(ui, cfg, dirty);

        // 4. 底部整宽收起态：高级连接与配对（删去无意义的布局方案，界面清爽无冗余）
        ui.add_space(12.0);
        self.draw_connection_details(ui, cfg);
    }

    fn draw_connection_details(&mut self, ui: &mut egui::Ui, cfg: &mut Config) {
        let now = ui.ctx().input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        let can_edit_mode = self.can_initiate_here(cfg);
        let summary = if !can_edit_mode {
            "接收模式".to_owned()
        } else if self.manual_connection {
            if self.peer_ip.trim().is_empty() {
                "手动 IP".to_owned()
            } else {
                format!("手动 IP · {}", self.peer_ip.trim())
            }
        } else {
            "自动发现".to_owned()
        };

        card(ui, "", "", |ui| {
            let force_open = ui.ctx().data_mut(|data| {
                let id = egui::Id::new("show_connection_details");
                let open = data.get_temp::<bool>(id).unwrap_or(false);
                data.remove::<bool>(id);
                open
            });
            motion::animated_collapsing_with_summary(
                ui,
                ui.id().with("connection_details"),
                "高级连接与配对",
                Some(&summary),
                self.manual_connection,
                if force_open { Some(true) } else { None },
                reduced_motion,
                |ui| {
                    if cfg!(windows) {
                        self.draw_local_addresses(ui, cfg);
                        ui.add_space(8.);
                    }
                    ui.add_space(4.0);
                    let wide_split = can_edit_mode && ui.available_width() >= 580.0;
                    if wide_split {
                        let gap = 14.0;
                        let left_w = (ui.available_width() - gap) * 0.56;
                        let right_w = ui.available_width() - gap - left_w;
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            ui.vertical(|ui| {
                                ui.set_width(left_w);
                                self.draw_connection_mode_panel(ui, cfg, now, reduced_motion);
                            });
                            ui.vertical(|ui| {
                                ui.set_width(right_w);
                                self.draw_pairing_reset_panel(ui);
                            });
                        });
                    } else {
                        if can_edit_mode {
                            self.draw_connection_mode_panel(ui, cfg, now, reduced_motion);
                            ui.add_space(10.0);
                        }
                        self.draw_pairing_reset_panel(ui);
                    }
                },
            );
        });
    }

    fn draw_connection_mode_panel(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &mut Config,
        now: f64,
        reduced_motion: bool,
    ) {
        let transferring = transfers::center().has_active();
        surface_well(ui, |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 32.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(medium_text("连接方式", 14.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(clicked) = draw_segmented_pill(
                            ui,
                            &mut self.motion.discovery_pill,
                            &["自动发现", "手动 IP"],
                            Some(usize::from(self.manual_connection)),
                            Vec2::new(72.0, 26.0),
                            now,
                            reduced_motion,
                        ) {
                            self.manual_connection = clicked == 1;
                        }
                    });
                },
            );
            ui.add_space(6.0);
            let draft = if self.manual_connection {
                match config::normalize_peer_address(&self.peer_ip) {
                    Ok(Some(address)) => cfg.connect.as_deref() != Some(address.as_str()),
                    _ => true,
                }
            } else {
                cfg.connect.is_some()
            };
            if self.manual_connection {
                let btn_w = 104.0;
                let input_w = (ui.available_width() - btn_w - 8.0).max(160.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 34.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        let response = ui.add_sized(
                            [input_w, 34.0],
                            egui::TextEdit::singleline(&mut self.peer_ip)
                                .hint_text("192.168.1.20（端口默认 53728）")
                                .margin(egui::Margin::symmetric(10, 7)),
                        );
                        if response.lost_focus()
                            && let Ok(Some(address)) = config::normalize_peer_address(&self.peer_ip)
                        {
                            self.peer_ip = address;
                        }
                        let label = if self.handle.is_running() {
                            "应用并重连"
                        } else {
                            "保存并连接"
                        };
                        if ui
                            .add_enabled_ui(!transferring, |ui| compact_button(ui, label))
                            .inner
                            .clicked()
                        {
                            self.apply_connection(cfg, true);
                        }
                    },
                );
                if draft {
                    ui.add_space(4.0);
                    ui.label(RichText::new("地址修改尚未应用").size(12.0).color(AMBER));
                }
            } else {
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 28.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(
                            RichText::new("自动检索同局域网已配对设备并连接。")
                                .size(12.5)
                                .color(muted()),
                        );
                        if draft {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add_enabled_ui(!transferring, |ui| {
                                        compact_button(ui, "切回自动")
                                    })
                                    .inner
                                    .clicked()
                                {
                                    self.apply_connection(cfg, true);
                                }
                            });
                        }
                    },
                );
            }
            if transferring {
                ui.add_space(4.0);
                ui.label(
                    RichText::new("文件传输期间暂不可切换连接方式。")
                        .size(12.0)
                        .color(AMBER),
                );
            }
        });
    }

    fn draw_pairing_reset_panel(&mut self, ui: &mut egui::Ui) {
        let transferring = transfers::center().has_active();
        surface_well(ui, |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 32.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(medium_text("配对与信任", 14.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let forget_resp = ui
                            .add_enabled_ui(!transferring, |ui| danger_button(ui, "忘记全部设备"))
                            .inner;
                        if forget_resp.clicked() {
                            self.motion
                                .forget_modal
                                .set_anchor(forget_resp.rect.center());
                            self.confirm_forget_devices = true;
                        }
                    });
                },
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new("更换电脑或需要重新核对配对码时，清除本机配对记录（本机身份保留）。")
                    .size(12.5)
                    .color(muted()),
            );
        });
    }

    fn draw_device_workspace(&mut self, ui: &mut egui::Ui, cfg: &mut Config, dirty: &mut bool) {
        let editable = self.can_initiate_here(cfg);
        let now = ui.ctx().input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        // Mac 的 cfg.side 不是 Windows 传来的布局，不能把它当成已同步的位置。
        let mut target_side = if editable {
            Side::from_config(&cfg.side)
        } else {
            Side::Right
        };
        let available_width = ui.available_width();
        let (height, height_animating) =
            self.motion
                .workspace
                .canvas_height(target_side, available_width, now, reduced_motion);
        let (canvas, _) =
            ui.allocate_exact_size(Vec2::new(available_width, height), egui::Sense::hover());
        let painter = ui.painter().with_clip_rect(canvas);
        painter.rect_filled(
            canvas,
            egui::CornerRadius {
                nw: 0,
                ne: 0,
                sw: CARD_RADIUS,
                se: CARD_RADIUS,
            },
            canvas_fill(),
        );
        for x in (0..(canvas.width() as i32)).step_by(20) {
            for y in (0..(canvas.height() as i32)).step_by(20) {
                painter.circle_filled(
                    canvas.left_top() + Vec2::new(x as f32 + 10.0, y as f32 + 10.0),
                    0.8,
                    if cfg!(windows) && is_dark() {
                        Color32::from_rgb(52, 60, 80)
                    } else {
                        Color32::from_rgb(220, 224, 234)
                    },
                );
            }
        }
        let mut rects = workspace::device_rects(canvas, target_side);
        let drag_id = ui.id().with("mac_device_drag_origin");
        let interact_rect = self
            .motion
            .workspace
            .interact_mac_rect(rects.mac)
            .expand2(Vec2::new(7.0, 22.0));
        let response = ui.interact(
            interact_rect,
            ui.id().with("mac_device"),
            if editable {
                egui::Sense::drag()
            } else {
                egui::Sense::hover()
            },
        );
        if editable && response.drag_started() {
            let start_pos = response
                .interact_pointer_pos()
                .unwrap_or_else(|| rects.mac.center());
            ui.ctx()
                .data_mut(|data| data.insert_temp(drag_id, start_pos));
            self.motion
                .workspace
                .begin_drag(response.interact_pointer_pos(), now, reduced_motion);
        }
        let mut drag_pointer = None;
        let mut preview_target_mac = None;
        if editable
            && response.dragged()
            && let Some(pointer) = response.interact_pointer_pos()
        {
            drag_pointer = Some(pointer);
            let snapped = workspace::snapped_side(rects.windows.center(), pointer, target_side);
            preview_target_mac = Some(workspace::device_rects(canvas, snapped).mac);
        }
        if editable && response.drag_stopped() {
            if let Some(pointer) = response.interact_pointer_pos() {
                let origin = ui.ctx().data(|data| data.get_temp::<egui::Pos2>(drag_id));
                if origin.is_some_and(|origin| origin.distance(pointer) > 12.0) {
                    target_side = workspace::snapped_side(
                        rects.windows.center(),
                        pointer,
                        Side::from_config(&cfg.side),
                    );
                    cfg.side = target_side.key().to_owned();
                    *dirty = true;
                    rects = workspace::device_rects(canvas, target_side);
                }
            }
            ui.ctx().data_mut(|data| data.remove::<egui::Pos2>(drag_id));
            self.motion
                .workspace
                .end_drag(target_side, now, reduced_motion);
        }
        if editable {
            let cursor = if response.dragged() {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            };
            response.clone().on_hover_cursor(cursor);
        }

        let target_crossing = workspace::crossing_segment(rects.windows, target_side);
        let frame = self.motion.workspace.update(
            canvas,
            target_side,
            rects.windows,
            rects.mac,
            target_crossing,
            drag_pointer,
            preview_target_mac,
            now,
            reduced_motion,
        );

        if let Some(preview_rect) = frame.preview_rect {
            painter.rect_filled(preview_rect, 13, PURPLE.gamma_multiply(0.08));
            painter.rect_stroke(
                preview_rect,
                13,
                Stroke::new(1.5_f32, PURPLE),
                egui::StrokeKind::Inside,
            );
        }

        let connected = self.handle.status.connected();
        let state = self.handle.status.control_state();
        let local_active = connected && state != ControlState::Remote;
        let peer_active = connected && state == ControlState::Remote;
        let (local_weight, local_focus_anim) = self.motion.local_focus.update(
            if local_active { 1.0 } else { 0.0 },
            now,
            reduced_motion,
        );
        let (peer_weight, peer_focus_anim) =
            self.motion
                .peer_focus
                .update(if peer_active { 1.0 } else { 0.0 }, now, reduced_motion);
        let mac_ui = self.is_mac_ui();
        let screens = self.handle.status.screens();
        let aspect = |(w, h): (f32, f32)| (h > 0.0).then_some(w / h);
        let local_model = crate::device_model::local();
        let local_os = if mac_ui { "macOS" } else { "Windows" };
        // 空间排列只显示名字与系统；机型、电脑名等详情在「我的设备」里。
        let local_name = cfg.local_display_name();
        let local_battery = crate::battery::local();
        draw_screen(
            &painter,
            frame.windows_rect,
            &ScreenVisual {
                title: &local_name,
                badge: local_os,
                role: "本机",
                form: local_model.map_or(crate::device_model::DeviceForm::Display, |m| m.form),
                aspect: screens.and_then(|pair| aspect(pair.local)),
                battery: local_battery,
            },
            local_weight,
        );
        let active_record = cfg.devices.active();
        let peer_name = active_record.map_or("对端设备", |d| d.name.as_str());
        // v3 对端会报告真实机型；旧版本对端没有，按系统画成显示器。
        let peer_model = active_record
            .and_then(|record| record.id().ok())
            .and_then(|id| self.handle.status.peer_model(id.fingerprint()));
        let peer_battery = self.handle.status.active_peer_battery().or_else(|| {
            active_record.and_then(|record| {
                self.handle
                    .status
                    .battery_for_fingerprint(&record.fingerprint)
            })
        });
        // v9 对端会报告系统；旧版对端没有，按「另一种系统」显示（原 Win+Mac 组合）。
        let peer_os = match self.handle.status.peer_os() {
            Some(ms_proto::OS_WINDOWS) => "Windows",
            Some(ms_proto::OS_MACOS) => "macOS",
            Some(ms_proto::OS_LINUX) => "Linux",
            _ if mac_ui => "Windows",
            _ if cfg!(windows) => "对端",
            _ => "macOS",
        };
        draw_screen(
            &painter,
            frame.mac_rect,
            &ScreenVisual {
                title: peer_name,
                badge: peer_os,
                role: "当前连接目标",
                form: peer_model
                    .as_ref()
                    .map_or(crate::device_model::DeviceForm::Display, |m| m.form),
                aspect: screens.and_then(|pair| aspect(pair.peer)),
                battery: peer_battery,
            },
            peer_weight,
        );
        if editable {
            painter.line_segment(frame.crossing_segment, Stroke::new(4.0_f32, purple()));
        }
        // 两台设备之间：点击弹出对齐调整卡片（F-1067 二期）。
        let between = between_point(frame.windows_rect, frame.mac_rect, target_side);
        let entry = ui.interact(
            egui::Rect::from_center_size(between, Vec2::new(72.0, 44.0)),
            ui.id().with("align_card_entry"),
            egui::Sense::click(),
        );
        if entry.hovered() && !cfg!(windows) {
            let tip =
                egui::Rect::from_center_size(between + Vec2::new(0.0, 30.0), Vec2::new(64.0, 22.0));
            painter.rect_filled(tip, 11.0, purple());
            painter.text(
                tip.center(),
                egui::Align2::CENTER_CENTER,
                "调整对齐",
                FontId::proportional(11.5),
                Color32::WHITE,
            );
        }
        if entry
            .clone()
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            self.motion.align_modal.set_anchor(between);
            self.align_card_open = true;
        }
        if frame.arrow_alpha > 0.01 && !target_side.vertical() {
            let start = if target_side == Side::Left {
                frame.windows_rect.left_center() - Vec2::new(10.0, 0.0)
            } else {
                frame.windows_rect.right_center() + Vec2::new(10.0, 0.0)
            };
            let end = if target_side == Side::Left {
                frame.mac_rect.right_center() + Vec2::new(10.0, 0.0)
            } else {
                frame.mac_rect.left_center() - Vec2::new(10.0, 0.0)
            };
            let beam_color = if connected {
                purple().gamma_multiply(frame.arrow_alpha)
            } else if is_dark() {
                Color32::from_rgb(76, 86, 110).gamma_multiply(frame.arrow_alpha)
            } else {
                Color32::from_rgb(196, 202, 214).gamma_multiply(frame.arrow_alpha)
            };
            painter.line_segment([start, end], Stroke::new(1.8_f32, beam_color));
            let mid = start.lerp(end, 0.5);
            let badge_text = if cfg!(windows) && connected {
                Some("调整对齐".to_owned())
            } else {
                self.handle
                    .status
                    .rtt_ms()
                    .filter(|_| connected)
                    .map(|rtt| format!("{rtt} ms"))
            };
            if let Some(label) = badge_text {
                let badge = egui::Rect::from_center_size(
                    mid,
                    Vec2::new(if cfg!(windows) { 56. } else { 50. }, 22.),
                );
                let badge_bg = if is_dark() {
                    Color32::from_rgba_unmultiplied(24, 29, 44, 238)
                } else {
                    Color32::WHITE
                };
                painter.rect_filled(badge, 11.0, badge_bg.gamma_multiply(frame.arrow_alpha));
                painter.rect_stroke(
                    badge,
                    11.0,
                    Stroke::new(1.0_f32, purple_border().gamma_multiply(frame.arrow_alpha)),
                    egui::StrokeKind::Inside,
                );
                painter.text(
                    mid,
                    egui::Align2::CENTER_CENTER,
                    label,
                    if cfg!(windows) {
                        FontId::proportional(11.)
                    } else {
                        FontId::monospace(11.5)
                    },
                    purple().gamma_multiply(frame.arrow_alpha),
                );
            } else {
                painter.arrow(start, end - start, Stroke::new(1.5_f32, beam_color));
            }
        }
        if height_animating || frame.animating || local_focus_anim || peer_focus_anim {
            ui.ctx().request_repaint();
        }
    }

    /// 对齐调整卡片（F-1067 二期）：按真实尺寸画两块屏，主控端沿边拖动对端屏幕调整对齐，
    /// 两块真实屏幕边缘同步显示参考线；被控端只读并提示到主控设备上调整。
    fn draw_align_card(&mut self, ctx: &egui::Context, cfg: &mut Config, dirty: &mut bool) {
        let now = ctx.input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        let screen = ctx.screen_rect();
        let open = self.align_card_open;
        let frame = self
            .motion
            .align_modal
            .update(open, screen.center(), now, reduced_motion);
        if !frame.visible {
            return;
        }
        if frame.animating {
            ctx.request_repaint();
        }
        let editable = self.can_initiate_here(cfg);
        let side = if editable {
            Side::from_config(&cfg.side)
        } else {
            self.handle
                .status
                .physical_layout()
                .map_or(Side::Right, |(layout, _)| edge_side(layout.side))
        };
        let physical = physical_canvas_info(&self.handle.status, cfg, side);
        let mut close = false;

        egui::Area::new(egui::Id::new("align_card_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, response) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(
                    rect,
                    0.0,
                    Color32::from_rgba_unmultiplied(
                        24,
                        21,
                        34,
                        (74.0 * frame.backdrop_alpha).round() as u8,
                    ),
                );
                if open && response.clicked() {
                    close = true;
                }
            });

        egui::Area::new(egui::Id::new("align_card"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, frame.offset)
            .show(ctx, |ui| {
                let glass_idx = ui.painter().add(egui::Shape::Noop);
                let resp = ui.scope(|ui| {
                    if frame.content_alpha < 0.999 {
                        ui.multiply_opacity(frame.content_alpha);
                    }
                    egui::Frame::new()
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::new(
                            1.0_f32,
                            if is_dark() {
                                Color32::from_rgba_unmultiplied(255, 255, 255, 58)
                            } else {
                                Color32::from_rgba_unmultiplied(255, 255, 255, 230)
                            },
                        ))
                        .corner_radius(22)
                        .inner_margin(22)
                        .show(ui, |ui| {
                            ui.set_width(540.0);
                            eyebrow(ui, "ALIGN SCREENS");
let title=RichText::new("调整两块屏幕的对齐").size(19.0).strong();
ui.label(if cfg!(windows){title.color(ink())}else{title});
                            ui.add_space(4.0);
                            match &physical {
                                None => {
                                    ui.label(
                                        RichText::new(align_unavailable_text(cfg, self.handle.status.crossing_mode()))
                                            .size(12.5)
                                            .color(muted()),
);if cfg!(windows)&&!cfg.physical_align&&editable&&secondary_button(ui,"启用物理对齐").clicked(){cfg.physical_align=true;*dirty=true;}
                                }
                                Some(p) => {
                                    ui.label(
                                        RichText::new(if !editable {
                                            "对齐只能在主控设备上调整，这里显示的是两块屏幕的真实大小。"
                                        } else if p.guide_supported {
                                            "沿边拖动对端屏幕；两块真实屏幕边缘的紫线连成一条直线即对准。"
                                        } else {
                                            "沿边拖动对端屏幕（对端版本较旧，只在本机显示参考线）。"
                                        })
                                        .size(12.5)
                                        .color(muted()),
                                    );
                                    ui.add_space(12.0);
                                    self.draw_align_canvas(ui, p, side, editable, cfg, dirty);
                                }
                            }
                            ui.add_space(14.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                if editable
                                    && physical.is_some()
                                    && secondary_button(ui, "恢复居中").clicked()
                                    && let Some(p) = &physical
                                {
                                    cfg.physical_align_pos = 0.5;
                                    *dirty = true;
                                    tracing::info!(target: "mouseshare::ui", "对齐卡片：恢复居中");
                                    self.request_guides(
                                        p,
                                        cfg,
                                        0.5,
                                        Some(std::time::Instant::now() + crate::status::GUIDE_HOLD),
                                    );
                                }
                                if primary_button(ui, "完成").clicked() {
                                    close = true;
                                }
                            });
                        });
                });
                let panel_rect = resp.response.rect;
                if panel_rect.is_finite()
                    && let Ok(engine) = self.motion.glass.lock()
                {
                    let pad = Vec2::new(22.0, 26.0);
                    let canvas_rect = egui::Rect::from_min_max(panel_rect.min - pad, panel_rect.max + pad);
                    let params = liquid_glass::LensDrawParams {
                        center_pt: panel_rect.center() - canvas_rect.min,
                        half_pt: panel_rect.size() * 0.5,
                        radius_pt: 22.0,
                        bevel_pt: 20.0,
                        refract_pt: 14.0,
                        mag: 0.0,
                        disp: 0.14,
                        blur_c: 1.5,
                        blur_e: 2.8,
                        blur_sigma_pt: 9.0,
                        frost: if is_dark() { 0.80 } else { 0.74 },
                        frost_center: if is_dark() {
                            [0.10, 0.13, 0.21]
                        } else {
                            [0.99, 0.995, 1.0]
                        },
                        frost_edge: if is_dark() {
                            [0.06, 0.08, 0.14]
                        } else {
                            [0.91, 0.93, 0.97]
                        },
                        surface_rgb: if is_dark() {
                            [0.08, 0.10, 0.17]
                        } else {
                            [0.93, 0.94, 0.97]
                        },
                        rim: if is_dark() { 0.56 } else { 0.72 },
                        caustic: if is_dark() { 0.05 } else { 0.07 },
                        inner: 0.06,
                        top_refl: if is_dark() { 0.14 } else { 0.18 },
                        shadow_opacity: if is_dark() { 0.36 } else { 0.18 },
                        shadow_soft_pt: 18.0,
                        shadow_off_pt: 9.0,
                        stretch: Vec2::splat(1.0),
                        shift_pt: Vec2::ZERO,
                        light_dir: Vec2::new(0.4, -0.9),
                        light_mix: 0.4,
                        press_light: [0.0; 4],
                        body_x_pt: 0.0,
                        droplet_pt: [0.0; 3],
                        near_count: 0,
                        near_boxes_pt: [[0.0; 4]; 2],
                        near_shapes_pt: [[0.0; 2]; 2],
                        alpha: frame.content_alpha,
                    };
                    ui.painter().set(glass_idx, engine.make_lens_shape(canvas_rect, params));
                }
                if (frame.scale - 1.0).abs() > 1e-3 && panel_rect.is_finite() {
                    let center = panel_rect.center().to_vec2();
                    let transform = egui::emath::TSTransform::from_translation(center * (1.0 - frame.scale))
                        * egui::emath::TSTransform::from_scaling(frame.scale);
                    ctx.transform_layer_shapes(ui.layer_id(), transform);
                }
            });
        if open && ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            close = true;
        }
        if close {
            self.align_card_open = false;
            if editable && physical.is_some() {
                self.hide_guides();
            }
        }
    }

    /// 卡片里的真实比例画布：主控端可沿边拖动对端屏幕，拖动中显示参考线，松手保存。
    fn draw_align_canvas(
        &mut self,
        ui: &mut egui::Ui,
        p: &PhysicalCanvasInfo,
        side: Side,
        editable: bool,
        cfg: &mut Config,
        dirty: &mut bool,
    ) {
        let (canvas, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 300.0), egui::Sense::hover());
        let painter = ui.painter().with_clip_rect(canvas);
        painter.rect_filled(canvas, 16, background());
        let align_now = if editable {
            cfg.physical_align_pos
        } else {
            0.5
        };
        let start = |align: f64| {
            ms_core::physical::peer_start_mm(p.own.0.into(), p.peer.0.into(), align) as f32
        };
        let base = workspace::physical_rects(canvas, side, p.own, p.peer, start(align_now));
        let drag_id = ui.id().with("align_card_drag");
        let response = ui.interact(
            base.rects.mac,
            drag_id,
            if editable {
                egui::Sense::drag()
            } else {
                egui::Sense::hover()
            },
        );
        let mut align_shown = align_now;
        if editable
            && (response.dragged() || response.drag_stopped())
            && let Some(pointer) = response.interact_pointer_pos()
        {
            let candidate = p.candidate_align(canvas, side, align_now, pointer);
            align_shown = candidate;
            if response.drag_stopped() {
                cfg.physical_align_pos = candidate;
                *dirty = true;
                tracing::info!(target: "mouseshare::ui", align = candidate, "对齐卡片：已保存对齐位置");
                self.request_guides(
                    p,
                    cfg,
                    candidate,
                    Some(std::time::Instant::now() + crate::status::GUIDE_HOLD),
                );
            } else {
                self.request_guides(p, cfg, candidate, None);
            }
        }
        if editable {
            response.on_hover_cursor(if align_shown != align_now {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            });
        }
        let rects =
            workspace::physical_rects(canvas, side, p.own, p.peer, start(align_shown)).rects;
        let inches = |(along, across): (f32, f32)| along.hypot(across) / 25.4;
        let dark = is_dark();
        let own_fill = if dark {
            Color32::from_rgb(28, 34, 50)
        } else {
            Color32::WHITE
        };
        for (rect, label, fill, stroke) in [
            (
                rects.windows,
                format!("本机 · {:.1} 英寸", inches(p.own)),
                own_fill,
                border(),
            ),
            (
                rects.mac,
                format!("对端 · {:.1} 英寸", inches(p.peer)),
                purple_wash(),
                purple_border(),
            ),
        ] {
            painter.rect_filled(rect, 10, fill);
            painter.rect_stroke(
                rect,
                10,
                Stroke::new(1.5_f32, stroke),
                egui::StrokeKind::Inside,
            );
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                label,
                FontId::proportional(12.5),
                ink(),
            );
        }
        painter.line_segment(
            overlap_segment(rects.windows, rects.mac, side),
            Stroke::new(4.0_f32, purple()),
        );
        if !editable {
            let mask = if dark {
                Color32::from_rgba_unmultiplied(12, 15, 24, 155)
            } else {
                Color32::from_white_alpha(150)
            };
            painter.rect_filled(canvas, 16, mask);
            let pill = egui::Rect::from_center_size(
                canvas.center_bottom() - Vec2::new(0.0, 30.0),
                Vec2::new(176.0, 30.0),
            );
            painter.rect_filled(pill, 15.0, own_fill);
            painter.rect_stroke(
                pill,
                15.0,
                Stroke::new(1.0_f32, border()),
                egui::StrokeKind::Inside,
            );
            painter.text(
                pill.center(),
                egui::Align2::CENTER_CENTER,
                "请在主控设备上调整",
                FontId::proportional(13.5),
                ink(),
            );
        }
    }

    /// 拖动中 / 松手后：本机边缘显示参考线，对端 v12+ 时把对应位置发过去（F-1067 二期）。
    fn request_guides(
        &mut self,
        p: &PhysicalCanvasInfo,
        cfg: &Config,
        align: f64,
        hold_until: Option<std::time::Instant>,
    ) {
        let snap = &p.snapshot;
        let Some(point) = ms_core::physical::guide_point(&snap.own, &snap.own_rect, p.side) else {
            return;
        };
        self.pending_guide = Some(super::GuideCommand::Show {
            placement: super::align_guide::GuidePlacement {
                edge: p.side,
                x: point.x,
                y: point.y,
            },
            hold_until,
        });
        if p.guide_supported
            && let Some(ratio) = ms_core::physical::physical_entry_ratio(
                &snap.own,
                &snap.peer,
                &snap.own_rect,
                &snap.peer_rect,
                point,
                p.side,
                cfg.display_offset,
                align,
            )
        {
            self.handle.status.push_align_guide(ms_proto::AlignGuide {
                edge: ms_core::layout::opposite(p.side),
                ratio,
                on: true,
            });
        }
    }

    /// 收起两块屏幕上的参考线（换边或没拖动）。
    fn hide_guides(&mut self) {
        self.pending_guide = Some(super::GuideCommand::Hide);
        self.handle.status.push_align_guide(ms_proto::AlignGuide {
            edge: ms_proto::Edge::Left,
            ratio: 0.0,
            on: false,
        });
    }

    fn draw_controls(&mut self, ui: &mut egui::Ui, cfg: &mut Config, dirty: &mut bool) {
        // 1. 顶部双列 Bento：左「控制方式」，右「启动与后台」
        bento_row(ui, "controls_top", &[1.0, 1.0], 360.0, |ui, col| {
            if col == 0 {
                self.draw_control_mode_card(ui, cfg, dirty);
            } else {
                self.draw_startup(ui, cfg, dirty);
            }
        });

        // 2. 中部双列 Bento（允许主控时显示）：左「屏幕切换手感」，右「对端滚轮」
        if !self.is_mac_ui() || cfg.mac_control {
            ui.add_space(CARD_GAP);
            bento_row(
                ui,
                "controls_feel",
                if cfg!(windows) {
                    &[1., 1.]
                } else {
                    &[0.55, 0.45]
                },
                340.0,
                |ui, col| {
                    if col == 0 {
                        self.draw_edge_feel_card(ui, cfg, dirty);
                    } else {
                        self.draw_scroll_card(ui, cfg, dirty);
                    }
                },
            );
        }

        // 3. 体验双列 Bento：左「胶囊与外观」，右「屏幕与防误触」
        ui.add_space(CARD_GAP);
        bento_row(ui, "controls_experience", &[1.0, 1.0], 360.0, |ui, col| {
            if col == 0 {
                self.draw_capsule_and_theme_card(ui, cfg, dirty);
            } else {
                self.draw_screen_and_guard_card(ui, cfg, dirty);
            }
        });

        // 4. 底部整宽：纯粹的「快捷键与修饰键」
        ui.add_space(CARD_GAP);
        self.draw_shortcuts(ui, cfg, dirty);
    }

    fn draw_control_mode_card(&mut self, ui: &mut egui::Ui, cfg: &mut Config, dirty: &mut bool) {
        let can_control = (!self.is_mac_ui() || cfg.mac_control) && !cfg.no_takeover;
        card(ui, "", "", |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 28.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(medium_text("控制方式", 16.0));
                    if !cfg!(windows) {
                        tag_pill(
                            ui,
                            if can_control {
                                "双向互控"
                            } else {
                                "仅接收"
                            },
                            if can_control { PURPLE } else { muted() },
                            if can_control { purple_wash() } else { track() },
                        );
                    }
                },
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new("决定本机是否可通过屏幕边缘主动控制对端。")
                    .size(12.5)
                    .color(muted()),
            );
            ui.add_space(10.0);
            if self.is_mac_ui() {
                if setting_toggle_row(
                    ui,
                    "允许这台 Mac 主动控制对端",
                    "开启后可从屏幕边缘切入并操控另一台电脑。两台 Mac 互连时会自动允许。",
                    &mut cfg.mac_control,
                ) {
                    cfg.no_takeover = false;
                    *dirty = true;
                }
                ui.add_space(8.0);
            }
            #[cfg(windows)]
            {
                surface_well(ui, |ui| {
                    let now = ui.ctx().input(|input| input.time);
                    let reduced = self.motion.prefers_reduced_motion(now);
                    if let Some(idx) = draw_segmented_pill(
                        ui,
                        &mut self.motion.control_mode_pill,
                        &["双向互控", "仅接收"],
                        Some(usize::from(cfg.no_takeover)),
                        Vec2::new(86., 26.),
                        now,
                        reduced,
                    ) {
                        *dirty |= cfg.no_takeover != (idx == 1);
                        cfg.no_takeover = idx == 1;
                    }
                    ui.label(
                        RichText::new(if cfg.no_takeover {
                            "只接收另一台电脑的键鼠输入。"
                        } else {
                            "两台电脑均可主动跨屏。"
                        })
                        .size(12.)
                        .color(muted()),
                    );
                });
            }
            #[cfg(not(windows))]
            if self.can_initiate_here(cfg) {
                if setting_toggle_row(
                    ui,
                    "这台电脑只接收控制",
                    "仅响应对端输入，不会触发本机边缘跨屏。",
                    &mut cfg.no_takeover,
                ) {
                    *dirty = true;
                }
            } else {
                surface_well(ui, |ui| {
                    ui.label(
                        RichText::new("当前处于仅接收模式，屏幕边缘不会主动跨屏。")
                            .size(12.5)
                            .color(muted()),
                    );
                });
            }
        });
    }

    fn draw_edge_feel_card(&mut self, ui: &mut egui::Ui, cfg: &mut Config, dirty: &mut bool) {
        let now = ui.ctx().input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        let presets = [
            ("轻触", 30.0, 20.0),
            ("标准", 100.0, 60.0),
            ("防误触", 180.0, 120.0),
        ];
        let selected_preset = presets
            .iter()
            .position(|(_, enter, leave)| cfg.edge_push == *enter && cfg.return_push == *leave);
        let preset_label = selected_preset
            .map(|idx| presets[idx].0)
            .unwrap_or("自定义");

        card(ui, "", "", |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 28.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(medium_text("屏幕切换手感", 16.0));
                    tag_pill(ui, preset_label, PURPLE, purple_wash());
                },
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new("先选习惯的边缘推挤手感，也可展开下方微调像素距离。")
                    .size(12.5)
                    .color(muted()),
            );
            ui.add_space(10.0);
            surface_well(ui, |ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 32.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(medium_text("预设档位", 13.5));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if let Some(clicked) = draw_segmented_pill(
                                ui,
                                &mut self.motion.preset_pill,
                                &["轻触", "标准", "防误触"],
                                selected_preset,
                                Vec2::new(56.0, 28.0),
                                now,
                                reduced_motion,
                            ) {
                                let (_, enter, leave) = presets[clicked];
                                cfg.edge_push = enter;
                                cfg.return_push = leave;
                                *dirty = true;
                            }
                        });
                    },
                );
                ui.add_space(5.0);
                ui.label(
                    RichText::new("轻触：更快跨屏 · 标准：平衡手感 · 防误触：方便点击边缘菜单")
                        .size(12.0)
                        .color(muted()),
                );
            });
            ui.add_space(8.0);
            let push_summary = format!(
                "进入 {:.0}px · 返回 {:.0}px",
                cfg.edge_push, cfg.return_push
            );
            motion::animated_collapsing_with_summary(
                ui,
                ui.id().with("advanced_edge_push"),
                "高级 · 自定义推挤距离",
                Some(&push_summary),
                false,
                None,
                reduced_motion,
                |ui| {
                    ui.add_space(4.0);
                    surface_well(ui, |ui| {
                        ui.label(
                            RichText::new("贴住边缘后继续推够此距离才切换；0 表示触边即切换。")
                                .size(12.0)
                                .color(muted()),
                        );
                        ui.add_space(8.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), 22.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.label(medium_text("进入对端", 13.0));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    tag_pill(
                                        ui,
                                        &format!("{:.0} px", cfg.edge_push),
                                        PURPLE,
                                        purple_wash(),
                                    );
                                });
                            },
                        );
                        if glass_slider(ui, "edge_push", &mut cfg.edge_push, 0.0..=300.0, Some(1.0))
                            .changed()
                        {
                            *dirty = true;
                        }
                        ui.add_space(6.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), 22.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.label(medium_text("返回本机", 13.0));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    tag_pill(
                                        ui,
                                        &format!("{:.0} px", cfg.return_push),
                                        PURPLE,
                                        purple_wash(),
                                    );
                                });
                            },
                        );
                        if glass_slider(
                            ui,
                            "return_push",
                            &mut cfg.return_push,
                            0.0..=300.0,
                            Some(1.0),
                        )
                        .changed()
                        {
                            *dirty = true;
                        }
                    });
                },
            );
            ui.add_space(8.0);
            if setting_toggle_row(
                ui,
                "按显示器真实尺寸对齐光标",
                "两块屏幕大小不同时，光标从同一物理高度穿过；读不到尺寸时自动按比例。",
                &mut cfg.physical_align,
            ) {
                *dirty = true;
            }
            ui.add_space(4.0);
            ui.label(
                RichText::new(crossing_mode_text(self.handle.status.crossing_mode()))
                    .size(12.5)
                    .color(MUTED),
            );
            let side = Side::from_config(&cfg.side);
            ui.add_space(8.0);
            notice(
                ui,
                &format!(
                    "试一试：向{}边缘继续推鼠标进入对端，再向{}侧推回本机。",
                    side.label(),
                    side.opposite().label()
                ),
                PURPLE,
            );
        });
    }

    fn draw_scroll_card(&mut self, ui: &mut egui::Ui, cfg: &mut Config, dirty: &mut bool) {
        cfg.scroll_speed = config::normalize_scroll_speed(cfg.scroll_speed);
        card(ui, "", "", |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 28.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(medium_text("对端滚轮", 16.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if compact_button(ui, "恢复默认")
                            .on_hover_text("将滚轮速度、滚轮方向与边缘推挤恢复为默认值")
                            .clicked()
                        {
                            cfg.scroll_speed = 1.0;
                            cfg.invert_scroll = false;
                            cfg.edge_push = 100.0;
                            cfg.return_push = 60.0;
                            *dirty = true;
                        }
                    });
                },
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new("仅调整跨屏后的上下滚动速度，与方向设置独立。")
                    .size(12.5)
                    .color(muted()),
            );
            ui.add_space(10.0);
            surface_well(ui, |ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 24.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(medium_text("滚动倍率", 13.5));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            tag_pill(
                                ui,
                                &format!("{:.1} ×", cfg.scroll_speed),
                                PURPLE,
                                purple_wash(),
                            );
                        });
                    },
                );
                ui.add_space(6.0);
                if glass_slider(
                    ui,
                    "scroll_speed",
                    &mut cfg.scroll_speed,
                    1.0..=3.0,
                    Some(0.1),
                )
                .changed()
                {
                    cfg.scroll_speed = config::normalize_scroll_speed(cfg.scroll_speed);
                    *dirty = true;
                }
            });
            ui.add_space(8.0);
            if setting_toggle_row(
                ui,
                "反转滚轮方向",
                "对调跨屏后的上下滚动方向（自然滚动 / 传统滚轮）。",
                &mut cfg.invert_scroll,
            ) {
                *dirty = true;
            }
        });
    }

    fn draw_shortcuts(&mut self, ui: &mut egui::Ui, cfg: &mut Config, dirty: &mut bool) {
        card(ui, "", "", |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 30.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(medium_text("快捷键与修饰键", 16.0));
                    tag_pill(
                        ui,
                        if cfg.shortcuts_enabled {
                            "快捷键已开"
                        } else {
                            "快捷键已关"
                        },
                        if cfg.shortcuts_enabled {
                            GREEN
                        } else {
                            muted()
                        },
                        if cfg.shortcuts_enabled {
                            GREEN.gamma_multiply(0.10)
                        } else {
                            track()
                        },
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if toggle_switch(ui, &mut cfg.shortcuts_enabled).changed() {
                            *dirty = true;
                        }
                        if self.handle.status.connected() {
                            ui.add_space(6.0);
                            if compact_button(
                                ui,
                                if self.handle.status.local_locked() {
                                    "解除临时锁定"
                                } else {
                                    "暂时锁在本机"
                                },
                            )
                            .clicked()
                            {
                                self.handle
                                    .status
                                    .request_local_lock(!self.handle.status.local_locked());
                                if self.ui_preview {
                                    self.handle
                                        .status
                                        .set_local_locked(!self.handle.status.local_locked());
                                }
                            }
                        }
                    });
                },
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new(
                    "连接期间随时可用；临时锁定会释放对端按键并阻止自动跨屏，适合全屏场景。",
                )
                .size(12.5)
                .color(muted()),
            );
            ui.add_space(10.0);
            ui.add_enabled_ui(cfg.shortcuts_enabled, |ui| {
                if ui.available_width() >= 600.0 {
                    let gap = 10.0;
                    let half = (ui.available_width() - gap) * 0.5;
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        ui.vertical(|ui| {
                            ui.set_width(half);
                            *dirty |=
                                shortcut_editor(ui, "切换 / 返回本机", &mut cfg.switch_shortcut);
                        });
                        ui.vertical(|ui| {
                            ui.set_width(half);
                            *dirty |=
                                shortcut_editor(ui, "锁在本机 / 解锁", &mut cfg.lock_shortcut);
                        });
                    });
                } else {
                    *dirty |= shortcut_editor(ui, "切换 / 返回本机", &mut cfg.switch_shortcut);
                    ui.add_space(8.0);
                    *dirty |= shortcut_editor(ui, "锁在本机 / 解锁", &mut cfg.lock_shortcut);
                }
                ui.add_space(8.0);
                *dirty |= shortcut_editor(ui, "展开 / 收起顶部快捷胶囊", &mut cfg.capsule_shortcut);
            });
            if cfg.switch_shortcut == cfg.lock_shortcut
                || cfg.capsule_shortcut == cfg.switch_shortcut
                || cfg.capsule_shortcut == cfg.lock_shortcut
            {
                ui.add_space(8.0);
                notice(
                    ui,
                    "三个快捷键需要使用不同的组合键，冲突项保存时将恢复默认。",
                    AMBER,
                );
            }
            ui.add_space(10.0);
            if setting_toggle_row(
                ui,
                "按功能交换 Ctrl / Command",
                "跨系统时生效：Windows Ctrl+C 与 Mac ⌘C 按功能对应（需两端键盘布局一致）；两端系统相同时自动不交换。",
                &mut cfg.swap_modifiers,
            ) {
                *dirty = true;
            }
            if cfg!(target_os = "macos") {
                ui.add_space(10.0);
                if setting_toggle_row(
                    ui,
                    "平滑滚动",
                    "在接收端生效：Windows 滚轮每一格在 Mac 上连贯滑过，滚动距离不变。",
                    &mut cfg.smooth_scroll,
                ) {
                    *dirty = true;
                }
            }
        });
    }

    /// 操控页独立 Bento 卡：液态玻璃状态胶囊 + 浅色/深色外观主题。
    fn draw_capsule_and_theme_card(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &mut Config,
        dirty: &mut bool,
    ) {
        let now = ui.ctx().input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        let peer_side = Side::from_config(&cfg.side);
        let same_edge = matches!(
            (cfg.capsule_edge, peer_side),
            (config::CapsuleEdge::Top, Side::Top) | (config::CapsuleEdge::Bottom, Side::Bottom)
        );
        card(ui, "", "", |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 28.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(medium_text("胶囊与外观", 16.0));
                    tag_pill(
                        ui,
                        cfg.capsule_mode.label(),
                        if cfg.capsule_mode == config::CapsuleMode::Off {
                            muted()
                        } else {
                            purple()
                        },
                        if cfg.capsule_mode == config::CapsuleMode::Off {
                            track()
                        } else {
                            purple_wash()
                        },
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if cfg.capsule_mode != config::CapsuleMode::Off
                            && compact_button(ui, "展开胶囊").clicked()
                            && let Some(capsule) = self.status_capsule.as_mut()
                        {
                            capsule.toggle_expanded(cfg.capsule_mode);
                        }
                    });
                },
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new(
                    "液态玻璃主题外观与灵动状态胶囊；支持自由拖动停靠，左键点托盘可直达快控。",
                )
                .size(12.0)
                .color(muted()),
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("外观主题")
                        .font(medium_font(13.0))
                        .color(ink()),
                );
                ui.add_space(8.0);
                let theme_labels: Vec<&str> =
                    config::ThemeMode::ALL.iter().map(|m| m.label()).collect();
                let theme_idx = config::ThemeMode::ALL
                    .iter()
                    .position(|m| *m == cfg.theme_mode);
                if let Some(chosen) = draw_segmented_pill(
                    ui,
                    &mut self.motion.theme_mode_pill,
                    &theme_labels,
                    theme_idx,
                    Vec2::new(74.0, 26.0),
                    now,
                    reduced_motion,
                ) && let Some(&next_theme) = config::ThemeMode::ALL.get(chosen)
                    && next_theme != cfg.theme_mode
                {
                    cfg.theme_mode = next_theme;
                    *dirty = true;
                }
            });
            ui.add_space(10.0);
            ui.label(
                RichText::new("胶囊显示模式")
                    .font(medium_font(13.0))
                    .color(ink()),
            );
            ui.add_space(5.0);
            let mode_labels: Vec<&str> =
                config::CapsuleMode::ALL.iter().map(|m| m.label()).collect();
            let mode_idx = config::CapsuleMode::ALL
                .iter()
                .position(|m| *m == cfg.capsule_mode);
            if let Some(chosen) = draw_segmented_pill(
                ui,
                &mut self.motion.capsule_mode_pill,
                &mode_labels,
                mode_idx,
                Vec2::new(72.0, 28.0),
                now,
                reduced_motion,
            ) && let Some(&next_mode) = config::CapsuleMode::ALL.get(chosen)
                && next_mode != cfg.capsule_mode
            {
                cfg.capsule_mode = next_mode;
                *dirty = true;
            }
            if cfg.capsule_mode != config::CapsuleMode::Off {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("停靠边缘")
                            .font(medium_font(13.0))
                            .color(ink()),
                    );
                    ui.add_space(8.0);
                    let edge_labels: Vec<&str> =
                        config::CapsuleEdge::ALL.iter().map(|e| e.label()).collect();
                    let edge_idx = config::CapsuleEdge::ALL
                        .iter()
                        .position(|e| *e == cfg.capsule_edge);
                    if let Some(chosen) = draw_segmented_pill(
                        ui,
                        &mut self.motion.capsule_edge_pill,
                        &edge_labels,
                        edge_idx,
                        Vec2::new(76.0, 26.0),
                        now,
                        reduced_motion,
                    ) && let Some(&next_edge) = config::CapsuleEdge::ALL.get(chosen)
                        && next_edge != cfg.capsule_edge
                    {
                        cfg.capsule_edge = next_edge;
                        *dirty = true;
                    }
                    if (cfg.capsule_anchor_x - 0.5).abs() > 0.02 {
                        ui.add_space(4.0);
                        if compact_button(ui, "重置居中").clicked() {
                            cfg.capsule_anchor_x = 0.5;
                            *dirty = true;
                        }
                    }
                });
                if cfg.capsule_mode == config::CapsuleMode::EdgePeek && same_edge {
                    ui.add_space(8.0);
                    surface_well(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(
                                    "与跨屏方向同边：已收窄触发区并需停留 140ms 才唤出。",
                                )
                                .size(11.8)
                                .color(AMBER),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if compact_button(ui, "换到对侧").clicked() {
                                    cfg.capsule_edge = match cfg.capsule_edge {
                                        config::CapsuleEdge::Top => config::CapsuleEdge::Bottom,
                                        config::CapsuleEdge::Bottom => config::CapsuleEdge::Top,
                                    };
                                    *dirty = true;
                                }
                            });
                        });
                    });
                }
                ui.add_space(8.0);
                if setting_toggle_row(
                    ui,
                    "悬停自动展开快控面板",
                    "指针停留 160ms 自动展开，移开自动收起；拖动顶栏可自由换位。",
                    &mut cfg.capsule_hover_expand,
                ) {
                    *dirty = true;
                }
                ui.add_space(6.0);
                if setting_toggle_row(
                    ui,
                    "跨机事件微提示",
                    "跨机复制、文件传输完成或临时锁定时，在胶囊短暂弹出提示。",
                    &mut cfg.capsule_toasts,
                ) {
                    *dirty = true;
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("点击剪贴板条目")
                            .font(medium_font(13.0))
                            .color(ink()),
                    );
                    ui.add_space(8.0);
                    let click_labels: Vec<&str> = config::ClipClickAction::ALL
                        .iter()
                        .map(|a| a.label())
                        .collect();
                    let click_idx = config::ClipClickAction::ALL
                        .iter()
                        .position(|a| *a == cfg.clip_click_action);
                    if let Some(chosen) = draw_segmented_pill(
                        ui,
                        &mut self.motion.clip_click_pill,
                        &click_labels,
                        click_idx,
                        Vec2::new(76.0, 26.0),
                        now,
                        reduced_motion,
                    ) && let Some(&next_act) = config::ClipClickAction::ALL.get(chosen)
                        && next_act != cfg.clip_click_action
                    {
                        cfg.clip_click_action = next_act;
                        *dirty = true;
                    }
                });
            }
        });
    }

    /// 操控页独立 Bento 卡：屏幕快控入口、防休眠、穿越视觉反馈与全屏/应用自动防误触。
    /// 详细的亮度/对比度/音量/信号源滑条与外设电量统一收归液态玻璃胶囊「屏幕与外设」页签。
    fn draw_screen_and_guard_card(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &mut Config,
        dirty: &mut bool,
    ) {
        self.ensure_brightness_service();
        let display_count = self
            .brightness
            .as_ref()
            .map(|s| s.snapshot().displays.len())
            .unwrap_or(0);
        let peripheral_count = self
            .merged_peripherals(cfg.devices.active_target.as_deref())
            .len();
        let summary_tag = match (display_count, peripheral_count) {
            (0, 0) => "胶囊统一控制".to_owned(),
            (d, 0) => format!("{d} 块屏"),
            (0, p) => format!("{p} 件外设"),
            (d, p) => format!("{d} 块屏 · {p} 件外设"),
        };

        card(ui, "", "", |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 28.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(medium_text(
                        if cfg!(windows) {
                            "屏幕与外设"
                        } else {
                            "屏幕与防误触"
                        },
                        16.0,
                    ));
                    tag_pill(ui, &summary_tag, purple(), purple_wash());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if compact_button(
                            ui,
                            if cfg!(windows) {
                                "打开面板"
                            } else {
                                "打开胶囊调屏"
                            },
                        )
                        .clicked()
                        {
                            let _ = self.proxy.send_event(UserEvent::OpenCapsuleScreen);
                        }
                    });
                },
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new("显示器亮度、对比度、音量、信号源与外设电量统一在胶囊中即时调节。")
                    .size(12.0)
                    .color(muted()),
            );
            ui.add_space(8.0);
            surface_well(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                    if compact_button(ui, "立即息屏").clicked() && !self.ui_preview {
                        crate::brightness::sleep_display();
                    }
                    if compact_button(
                        ui,
                        if cfg!(windows) {
                            "调整对齐"
                        } else {
                            "双屏物理对准"
                        },
                    )
                    .clicked()
                    {
                        self.section = Section::Connection;
                        self.align_card_open = true;
                    }
                    if compact_button(ui, "刷新硬件").clicked()
                        && let Some(service) = &self.brightness
                    {
                        service.refresh();
                    }
                });
            });
            ui.add_space(8.0);
            if setting_toggle_row(
                ui,
                "保持本机屏幕常亮（防休眠）",
                "跨屏办公、看文档或演示时阻止系统自动黑屏与休眠。",
                &mut cfg.keep_awake,
            ) {
                if !self.ui_preview {
                    let _ = crate::brightness::set_keep_awake(cfg.keep_awake);
                }
                *dirty = true;
            }
            if cfg!(windows) {
                ui.add_space(14.0);
                ui.label(medium_text("跨屏反馈", 14.));
            }
            ui.add_space(8.0);
            if setting_toggle_row(
                ui,
                "穿越落点提示",
                "鼠标穿过屏幕边界时，在落点播放液态突破动画并短暂圈出光标。",
                &mut cfg.crossing_effect,
            ) {
                *dirty = true;
            }
            ui.add_space(8.0);
            if setting_toggle_row(
                ui,
                "边缘推挤蓄力光弧",
                "贴边继续推挤期间，在屏幕边缘显示随推力拱起的液态玻璃光弧。",
                &mut cfg.edge_tension_effect,
            ) {
                *dirty = true;
            }
            if cfg!(windows) {
                ui.add_space(14.0);
                ui.label(medium_text("防误触与自动锁定", 14.));
            }
            ui.add_space(8.0);
            if setting_toggle_row(
                ui,
                "全屏独占应用自动锁在本机",
                "全屏游戏、全屏视频或演示在前台时自动阻止边缘穿越，离开后恢复。",
                &mut cfg.auto_lock_fullscreen,
            ) {
                *dirty = true;
            }
            ui.add_space(8.0);
            ui.label(
                RichText::new("按前台应用名自动锁定（逗号分隔，如 Parsec, Valorant）")
                    .size(12.0)
                    .color(muted()),
            );
            ui.add_space(4.0);
            let resp = ui.add_sized(
                Vec2::new(ui.available_width(), 30.0),
                egui::TextEdit::singleline(&mut self.auto_lock_apps_draft)
                    .hint_text("留空表示仅按全屏规则；不区分大小写子串匹配")
                    .margin(egui::Margin::symmetric(10, 6)),
            );
            if resp.changed() {
                cfg.auto_lock_apps = self
                    .auto_lock_apps_draft
                    .split([',', '，', ';', '；'])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect();
                *dirty = true;
            }
        });
    }

    fn draw_startup(&mut self, ui: &mut egui::Ui, cfg: &mut Config, dirty: &mut bool) {
        card(ui, "", "", |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 28.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(medium_text("启动与后台", 16.0));
                    tag_pill(
                        ui,
                        if self.autostart_on {
                            "开机自启已开"
                        } else {
                            "手动启动"
                        },
                        if self.autostart_on { GREEN } else { muted() },
                        if self.autostart_on {
                            GREEN.gamma_multiply(0.10)
                        } else {
                            track()
                        },
                    );
                },
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new("关闭窗口后继续驻留托盘运行，可随时从菜单栏暂停或退出。")
                    .size(12.5)
                    .color(muted()),
            );
            ui.add_space(10.0);
            if setting_toggle_row(
                ui,
                "打开软件时自动连接设备",
                "启动后主动检索同局域网已配对设备并恢复连接。",
                &mut cfg.auto_start,
            ) {
                *dirty = true;
            }
            ui.add_space(8.0);
            if setting_toggle_row(
                ui,
                "登录电脑后自动启动 Fesilent Mouse",
                "开机进入桌面后静默启动，无需每次手动打开。",
                &mut self.autostart_on,
            ) {
                if self.ui_preview {
                    self.settings_notice = Some((
                        "预览模式：未更改系统启动项".into(),
                        std::time::Instant::now(),
                    ));
                } else if let Some(mut autostart) = platform_autostart() {
                    if let Err(error) = autostart.set_enabled(self.autostart_on) {
                        self.autostart_on = !self.autostart_on;
                        self.form_error = Some(format!("无法更改开机启动：{error}"));
                    } else if self.autostart_on {
                        AUTOSTART_BLOCKED.store(false, Ordering::Relaxed);
                    }
                } else {
                    self.autostart_on = false;
                    self.form_error = Some("当前系统未提供开机启动设置。".into());
                }
            }
            if !self.autostart_on && AUTOSTART_BLOCKED.load(Ordering::Relaxed) {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "开机自启被 Windows「启动应用」禁用了（任务管理器或安全软件可能会这样做）。打开上面的开关即可恢复。",
                    )
                    .size(12.5)
                    .color(AMBER),
                );
            }
        });
    }

    fn draw_transfers(&mut self, ui: &mut egui::Ui) {
        let now = ui.ctx().input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        let (highlight_alpha, mut transfer_anim) = self
            .motion
            .progress
            .transfer_highlight_alpha(now, reduced_motion);
        let items = transfers::center().snapshot();
        let active_ids: Vec<u64> = items
            .iter()
            .filter(|item| item.phase == Phase::Active)
            .map(|item| item.id)
            .collect();
        self.motion.progress.retain_items(&active_ids);
        let active_count = active_ids.len();
        let card_resp = ui.scope(|ui| {
            card(ui, "", "", |ui| {
                // 顶部单行标题栏：左「文件传输」+状态药丸，右「打开接收目录」
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 30.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.label(medium_text("文件传输", 16.0));
                        if active_count > 0 {
                            tag_pill(ui, &format!("进行中 {active_count}"), PURPLE, purple_wash());
                        } else {
                            tag_pill(ui, "空闲", muted(), track());
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if compact_button(ui, "打开接收目录").clicked() {
                                self.open_receive_directory();
                            }
                        });
                    },
                );
                ui.add_space(2.0);
                ui.label(
                    RichText::new("复制文件后切换到另一台电脑粘贴，大于 1 GB 会在发送前确认。")
                        .size(12.5)
                        .color(muted()),
                );
                ui.add_space(10.0);

                if !cfg!(windows) && items.is_empty() {
                    surface_well(ui, |ui| {
                        ui.add_space(4.0);
                        ui.label(medium_text("暂无进行中的文件传输", 13.5));
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(
                                "跨屏复制并粘贴文件后，实时进度与大文件确认会显示在这里。",
                            )
                            .size(12.5)
                            .color(muted()),
                        );
                        ui.add_space(4.0);
                    });
                }

                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        ui.add_space(8.0);
                    }
                    let direction = if item.dir == Dir::Send {
                        "发送"
                    } else {
                        "接收"
                    };
                    let highlight = matches!(item.phase, Phase::Active | Phase::Confirm);
                    egui::Frame::new()
                        .fill(if highlight {
                            purple_wash()
                        } else {
                            surface_subtle()
                        })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if highlight {
                                purple_border()
                            } else {
                                border_subtle()
                            },
                        ))
                        .corner_radius(12)
                        .inner_margin(egui::Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), 28.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 7.0;
                                    ui.label(medium_text(&item.name, 14.0));
                                    tag_pill(ui, direction, PURPLE, Color32::WHITE);
                                    tag_pill(ui, &human_size(item.total), muted(), Color32::WHITE);
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        match item.phase {
                                            Phase::Active => {
                                                if danger_button(ui, "取消传输").clicked() {
                                                    transfers::center().cancel(item.id);
                                                }
                                            }
                                            Phase::Done => {
                                                if item.dir == Dir::Recv
                                                    && compact_button(ui, "打开位置").clicked()
                                                {
                                                    self.open_receive_directory();
                                                }
                                                tag_pill(
                                                    ui,
                                                    "已完成",
                                                    GREEN,
                                                    GREEN.gamma_multiply(0.12),
                                                );
                                            }
                                            Phase::Failed => {
                                                tag_pill(
                                                    ui,
                                                    "失败",
                                                    ERROR,
                                                    ERROR.gamma_multiply(0.10),
                                                );
                                            }
                                            Phase::Cancelled => {
                                                tag_pill(ui, "已取消", muted(), track());
                                            }
                                            Phase::Confirm => {
                                                tag_pill(
                                                    ui,
                                                    "待确认",
                                                    AMBER,
                                                    AMBER.gamma_multiply(0.14),
                                                );
                                            }
                                        }
                                    });
                                },
                            );
                            match item.phase {
                                Phase::Confirm => {
                                    ui.add_space(6.0);
                                    ui.allocate_ui_with_layout(
                                        Vec2::new(ui.available_width(), 36.0),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new("大于 1 GB，确认后开始发送。")
                                                    .size(12.5)
                                                    .color(AMBER),
                                            );
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    if primary_button(ui, "确认发送").clicked()
                                                    {
                                                        transfers::center().decide(item.id, true);
                                                    }
                                                    if secondary_button(ui, "取消").clicked() {
                                                        transfers::center().decide(item.id, false);
                                                    }
                                                },
                                            );
                                        },
                                    );
                                }
                                Phase::Active => {
                                    let fraction = if item.total == 0 {
                                        0.0
                                    } else {
                                        (item.transferred as f32 / item.total as f32)
                                            .clamp(0.0, 1.0)
                                    };
                                    let (smooth_fraction, anim) = self.motion.progress.update_item(
                                        item.id,
                                        fraction,
                                        now,
                                        reduced_motion,
                                    );
                                    transfer_anim |= anim;
                                    ui.add_space(6.0);
                                    progress_bar_sleek(ui, smooth_fraction);
                                    ui.add_space(5.0);
                                    let mut text = format!(
                                        "{} / {}",
                                        human_size(item.transferred),
                                        human_size(item.total)
                                    );
                                    if item.rate_bps > 0.0 {
                                        text.push_str(&format!(
                                            " · {}/s",
                                            human_size(item.rate_bps as u64)
                                        ));
                                    }
                                    if let Some(eta) = item.eta_secs {
                                        text.push_str(&format!(" · 剩余 {}", human_secs(eta)));
                                    }
                                    ui.label(
                                        RichText::new(text).monospace().size(12.0).color(muted()),
                                    );
                                }
                                Phase::Failed => {
                                    ui.add_space(5.0);
                                    if let Some(error) = &item.error {
                                        ui.label(RichText::new(error).size(12.5).color(ERROR));
                                    }
                                    ui.label(
                                        RichText::new("检查连接后，重新复制文件并粘贴以重试。")
                                            .size(12.0)
                                            .color(muted()),
                                    );
                                }
                                Phase::Done | Phase::Cancelled => {}
                            }
                        });
                }

                let history = transfers::center().history();
                if !history.is_empty() {
                    ui.add_space(10.0);
                    let summary = format!("{} 条", history.len());
                    motion::animated_collapsing_with_summary(
                        ui,
                        ui.id().with("recent_transfers_history"),
                        "最近传输记录",
                        Some(&summary),
                        false,
                        None,
                        reduced_motion,
                        |ui| {
                            ui.add_space(4.0);
                            for (idx, item) in history.iter().enumerate() {
                                if idx > 0 {
                                    ui.add_space(6.0);
                                }
                                let (outcome, outcome_fg, outcome_bg) = match item.outcome {
                                    Phase::Done => ("完成", GREEN, GREEN.gamma_multiply(0.10)),
                                    Phase::Failed => ("失败", ERROR, ERROR.gamma_multiply(0.10)),
                                    _ => ("取消", muted(), track()),
                                };
                                let direction = if item.dir == Dir::Send {
                                    "发送"
                                } else {
                                    "接收"
                                };
                                surface_well(ui, |ui| {
                                    ui.allocate_ui_with_layout(
                                        Vec2::new(ui.available_width(), 28.0),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 7.0;
                                            ui.label(medium_text(&item.name, 13.5));
                                            tag_pill(ui, direction, muted(), Color32::WHITE);
                                            ui.label(
                                                RichText::new(format!(
                                                    "{} · {}",
                                                    human_size(item.bytes),
                                                    human_secs(item.secs)
                                                ))
                                                .size(12.0)
                                                .color(muted()),
                                            );
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    if item.dir == Dir::Recv
                                                        && item.outcome == Phase::Done
                                                        && compact_button(ui, "所在位置").clicked()
                                                    {
                                                        self.open_receive_directory();
                                                    }
                                                    tag_pill(ui, outcome, outcome_fg, outcome_bg);
                                                },
                                            );
                                        },
                                    );
                                    if let Some(error) = &item.error {
                                        ui.add_space(3.0);
                                        ui.label(RichText::new(error).size(12.0).color(ERROR));
                                    }
                                });
                            }
                        },
                    );
                }
            });
        });
        if highlight_alpha > 0.01 {
            ui.painter().rect_stroke(
                card_resp.response.rect,
                16,
                Stroke::new(2.0_f32, PURPLE.gamma_multiply(highlight_alpha * 0.7)),
                egui::StrokeKind::Inside,
            );
        }
        if transfer_anim {
            ui.ctx().request_repaint();
        }
    }

    fn open_receive_directory(&mut self) {
        if self.ui_preview {
            self.form_error = Some("预览模式：未打开系统文件夹。".into());
            return;
        }
        match ms_net::transfer::default_receive_dir() {
            Some(path) => {
                if let Err(error) = open_path(&path) {
                    self.form_error = Some(error);
                }
            }
            None => self.form_error = Some("暂时无法确定文件接收目录。".into()),
        }
    }

    fn draw_sharing(&mut self, ui: &mut egui::Ui, cfg: &mut Config, dirty: &mut bool) {
        let active_transfer = transfers::center().has_active();
        #[cfg(windows)]
        {
            let now = ui.ctx().input(|input| input.time);
            let reduced = self.motion.prefers_reduced_motion(now);
            if let Some(idx) = draw_segmented_pill(
                ui,
                &mut self.motion.sharing_pill,
                &["剪贴板", "文件"],
                Some(usize::from(self.sharing_files)),
                Vec2::new(82., 26.),
                now,
                reduced,
            ) {
                self.sharing_files = idx == 1;
            }
            ui.add_space(8.0);
            if active_transfer || self.sharing_files {
                self.draw_transfers(ui);
                ui.add_space(12.);
            }
            if self.sharing_files {
                self.draw_file_shelf(ui);
                return;
            }
        }
        #[cfg(not(windows))]
        {
            self.draw_transfers(ui);
            ui.add_space(12.0);
            self.draw_file_shelf(ui);
            ui.add_space(12.0);
        }
        let now = ui.ctx().input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        let clips = cliphist::snapshot();
        // 清理已移除条目的缩略图纹理缓存
        let live_ids: std::collections::HashSet<u64> = clips.iter().map(|e| e.id).collect();
        self.clip_thumbs.retain(|id, _| live_ids.contains(id));

        let unpinned_count = clips.iter().filter(|e| !e.pinned).count();
        #[cfg(windows)]
        if windows_ui::confirm_clear(ui.ctx()) {
            self.clip_result = None;
        }
        let pinned_count = clips.iter().filter(|e| e.pinned).count();
        let image_count = clips
            .iter()
            .filter(|e| e.kind == cliphist::Kind::Png)
            .count();
        let peer_count = clips.iter().filter(|e| e.from_peer).count();

        let mut pending_clip_action: Option<(u64, bool, bool)> = None;

        card(ui, "", "", |ui| {
            // 顶部单行标题栏：左「剪贴板工作台」+数量胶囊，右「+ 常用短语」与「清空历史」
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 30.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(medium_text("剪贴板工作台", 16.0));
                    tag_pill(ui, &format!("{} 条", clips.len()), muted(), track());
                    if pinned_count > 0 {
                        tag_pill(
                            ui,
                            &format!("★ {} 收藏", pinned_count),
                            AMBER,
                            AMBER.gamma_multiply(0.14),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if unpinned_count > 0 && compact_button(ui, "清空普通历史").clicked()
                        {
                            #[cfg(windows)]
                            windows_ui::request_clear(ui.ctx(), &clips);
                            #[cfg(not(windows))]
                            {
                                cliphist::clear();
                                self.clip_result = None;
                            }
                        }
                        if compact_button(
                            ui,
                            if self.clip_adding_phrase {
                                "收起表单"
                            } else {
                                "+ 常用短语"
                            },
                        )
                        .clicked()
                        {
                            self.clip_adding_phrase = !self.clip_adding_phrase;
                        }
                    });
                },
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new(
                    "普通历史默认退出清空（可改保留 1/7/30 天）；收藏与常用短语本地持久保存，不受清空影响。",
                )
                .size(12.5)
                .color(muted()),
            );
            ui.add_space(10.0);

            // 同步开关行
            let toggled = ui
                .add_enabled_ui(!active_transfer, |ui| {
                    setting_toggle_row(
                        ui,
                        "同步两台电脑的剪贴板",
                        "关闭后也会暂停复制粘贴式文件传输；更改后会自动重新连接。",
                        &mut cfg.clipboard,
                    )
                })
                .inner;
            if toggled {
                *dirty = true;
            }
            if active_transfer {
                ui.add_space(6.0);
                notice(ui, "文件传输期间暂不能更改剪贴板同步开关。", AMBER);
            }

            // 保留周期与点击行为栏
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                ui.label(
                    RichText::new("普通历史保留")
                        .font(medium_font(12.5))
                        .color(muted()),
                );
                let ret_labels: Vec<&str> = cliphist::ClipRetention::ALL
                    .iter()
                    .map(|r| r.label())
                    .collect();
                let ret_idx = cliphist::ClipRetention::ALL
                    .iter()
                    .position(|r| *r == cfg.clip_retention);
                if let Some(chosen) = draw_segmented_pill(
                    ui,
                    &mut self.motion.clip_retention_pill,
                    &ret_labels,
                    ret_idx,
                    Vec2::new(66.0, 26.0),
                    now,
                    reduced_motion,
                ) && let Some(&next_ret) = cliphist::ClipRetention::ALL.get(chosen)
                    && next_ret != cfg.clip_retention
                {
                    cfg.clip_retention = next_ret;
                    *dirty = true;
                }
            });

            // 内联新建常用短语
            if self.clip_adding_phrase {
                ui.add_space(8.0);
                surface_well(ui, |ui| {
                    ui.label(medium_text("新建常用短语", 13.5));
                    ui.add_space(5.0);
                    ui.add_sized(
                        Vec2::new(ui.available_width(), 54.0),
                        egui::TextEdit::multiline(&mut self.clip_phrase_draft)
                            .hint_text("输入常用文本、命令、邮箱或回复模板…"),
                    );
                    ui.add_space(5.0);
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            Vec2::new((ui.available_width() - 96.0).max(160.0), 28.0),
                            egui::TextEdit::singleline(&mut self.clip_phrase_note)
                                .hint_text("备注（可选，检索时自动匹配）"),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let can_save = !self.clip_phrase_draft.trim().is_empty();
                            if ui
                                .add_enabled(can_save, |ui: &mut egui::Ui| {
                                    primary_button(ui, "保存短语")
                                })
                                .clicked()
                            {
                                let _ = cliphist::add_phrase(
                                    &self.clip_phrase_draft,
                                    (!self.clip_phrase_note.trim().is_empty())
                                        .then(|| self.clip_phrase_note.clone()),
                                );
                                self.clip_phrase_draft.clear();
                                self.clip_phrase_note.clear();
                                self.clip_adding_phrase = false;
                                self.clip_result = Some("已保存常用短语并置顶收藏。".into());
                            }
                        });
                    });
                });
            }

            // 搜索框 + 分类筛选胶囊
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                let search_w = (ui.available_width() * 0.48).clamp(180.0, 300.0);
                ui.add_sized(
                    Vec2::new(search_w, 30.0),
                    egui::TextEdit::singleline(&mut self.clip_search)
                        .hint_text("搜索正文、备注、域名或颜色…")
                        .margin(egui::Margin::symmetric(10, 6)),
                );
                let filter_labels = [
                    format!("全部 {}", clips.len()),
                    format!("收藏 {pinned_count}"),
                    format!("图片 {image_count}"),
                    format!("对端 {peer_count}"),
                ];
                let filter_refs: Vec<&str> = filter_labels.iter().map(String::as_str).collect();
                if let Some(chosen) = draw_segmented_pill(
                    ui,
                    &mut self.motion.clip_filter_pill,
                    &filter_refs,
                    Some(self.clip_filter),
                    Vec2::new(58.0, 28.0),
                    now,
                    reduced_motion,
                ) {
                    self.clip_filter = chosen;
                }
            });

            let filtered: Vec<cliphist::Entry> = clips
                .into_iter()
                .filter(|entry| {
                    let pass_tab = match self.clip_filter {
                        1 => entry.pinned,
                        2 => entry.kind == cliphist::Kind::Png,
                        3 => entry.from_peer,
                        _ => true,
                    };
                    pass_tab && cliphist::matches_query(entry, &self.clip_search)
                })
                .collect();

            ui.add_space(10.0);
            let list_origin_y = ui.cursor().min.y;
            self.motion
                .clip_list
                .begin_frame(ui.available_width(), filtered.is_empty(), now);
            if filtered.is_empty() {
                let empty_alpha = self.motion.clip_list.empty_alpha(now, reduced_motion);
                surface_well(ui, |ui| {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(if self.clip_search.trim().is_empty() {
                            "暂无共享内容"
                        } else {
                            "没有找到匹配的剪贴板记录"
                        })
                        .font(medium_font(13.5))
                        .color(ink().gamma_multiply(empty_alpha)),
                    );
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(
                            "连接设备后，跨机复制的文本、代码、颜色或截图缩略图会自动出现在这里。",
                        )
                        .size(12.5)
                        .color(muted().gamma_multiply(empty_alpha)),
                    );
                    ui.add_space(4.0);
                });
            }

            let mut active_keys = Vec::with_capacity(filtered.len());
            for (row_idx, entry) in filtered.into_iter().enumerate() {
                if row_idx > 0 {
                    ui.add_space(8.0);
                }
                let key = format!("clip#{}", entry.id);
                let rel_y = ui.cursor().min.y - list_origin_y;
                let item_frame =
                    self.motion
                        .clip_list
                        .item_frame(&key, rel_y, row_idx, now, reduced_motion);
                active_keys.push(key);
                ui.with_visual_transform(
                    egui::emath::TSTransform::from_translation(Vec2::new(0.0, item_frame.offset_y)),
                    |ui| {
                        if item_frame.alpha < 0.999 {
                            ui.multiply_opacity(item_frame.alpha);
                        }
                        surface_well(ui, |ui| {
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), 28.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    if entry.pinned {
                                        tag_pill(
                                            ui,
                                            if entry.phrase { "短语" } else { "收藏" },
                                            AMBER,
                                            AMBER.gamma_multiply(0.14),
                                        );
                                    }
                                    if entry.from_peer {
                                        tag_pill(ui, "来自对端", PURPLE, purple_wash());
                                    } else if !entry.phrase {
                                        tag_pill(ui, "本机发出", ink(), Color32::WHITE);
                                    }
                                    if let cliphist::SemanticKind::Link { domain } = &entry.semantic
                                    {
                                        tag_pill(ui, domain, PURPLE, PURPLE.gamma_multiply(0.10));
                                    }
                                    ui.label(
                                        RichText::new(format!(
                                            "{} · {}",
                                            human_size(entry.bytes as u64),
                                            cliphist::relative_time(entry.created_unix_ms)
                                        ))
                                        .monospace()
                                        .size(11.5)
                                        .color(muted()),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.spacing_mut().item_spacing.x = 5.0;
                                        if compact_button(ui, "删除").clicked() {
                                            cliphist::remove(entry.id);
                                        }
                                        if compact_button(
                                            ui,
                                            if entry.pinned {
                                                "★ 已藏"
                                            } else {
                                                "☆ 收藏"
                                            },
                                        )
                                        .clicked()
                                        {
                                            cliphist::toggle_pin(entry.id);
                                        }
                                        if compact_button(ui, "备注").clicked() {
                                            self.clip_editing_note = Some((
                                                entry.id,
                                                entry.note.clone().unwrap_or_default(),
                                            ));
                                        }
                                        if entry.refill.is_some() {
                                            if entry.kind == cliphist::Kind::Html
                                                && compact_button(ui, "纯文本").clicked()
                                            {
                                                pending_clip_action = Some((entry.id, false, true));
                                            }
                                            if compact_button(ui, "复制到本机").clicked() {
                                                pending_clip_action =
                                                    Some((entry.id, false, false));
                                            }
                                        } else {
                                            tag_pill(ui, "仅预览", muted(), track());
                                        }
                                    });
                                },
                            );
                            ui.add_space(6.0);
                            match &entry.semantic {
                                cliphist::SemanticKind::Image { width, height } => {
                                    ui.horizontal(|ui| {
                                        if let Some(thumb) = &entry.thumbnail {
                                            let tex = self
                                                .clip_thumbs
                                                .entry(entry.id)
                                                .or_insert_with(|| {
                                                    let img =
                                                        egui::ColorImage::from_rgba_unmultiplied(
                                                            [
                                                                thumb.width as usize,
                                                                thumb.height as usize,
                                                            ],
                                                            &thumb.rgba,
                                                        );
                                                    ui.ctx().load_texture(
                                                        format!("main_clip_thumb_{}", entry.id),
                                                        img,
                                                        egui::TextureOptions::LINEAR,
                                                    )
                                                });
                                            let h = 68.0_f32;
                                            let w = (h * thumb.width as f32
                                                / thumb.height.max(1) as f32)
                                                .clamp(44.0, 152.0);
                                            let (rect, _) = ui.allocate_exact_size(
                                                Vec2::new(w, h),
                                                egui::Sense::hover(),
                                            );
                                            ui.painter().image(
                                                tex.id(),
                                                rect,
                                                egui::Rect::from_min_max(
                                                    egui::Pos2::ZERO,
                                                    egui::Pos2::new(1.0, 1.0),
                                                ),
                                                Color32::WHITE,
                                            );
                                            ui.painter().rect_stroke(
                                                rect,
                                                8.0,
                                                Stroke::new(1.0_f32, border()),
                                                egui::StrokeKind::Inside,
                                            );
                                        }
                                        ui.vertical(|ui| {
                                            let dim = if *width > 0 && *height > 0 {
                                                format!("图片 {width} × {height}")
                                            } else {
                                                "图片".into()
                                            };
                                            ui.label(medium_text(&dim, 13.5));
                                            ui.label(
                                                RichText::new(human_size(entry.bytes as u64))
                                                    .monospace()
                                                    .size(12.0)
                                                    .color(muted()),
                                            );
                                        });
                                    });
                                }
                                cliphist::SemanticKind::Color { rgb, label } => {
                                    ui.horizontal(|ui| {
                                        let (rect, _) = ui.allocate_exact_size(
                                            Vec2::splat(24.0),
                                            egui::Sense::hover(),
                                        );
                                        ui.painter().rect_filled(
                                            rect,
                                            6.0,
                                            Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
                                        );
                                        ui.painter().rect_stroke(
                                            rect,
                                            6.0,
                                            Stroke::new(1.0_f32, border()),
                                            egui::StrokeKind::Inside,
                                        );
                                        ui.label(
                                            RichText::new(label)
                                                .monospace()
                                                .size(13.5)
                                                .color(ink()),
                                        );
                                    });
                                }
                                cliphist::SemanticKind::Code => {
                                    egui::Frame::new()
                                        .fill(track())
                                        .corner_radius(8)
                                        .inner_margin(egui::Margin::symmetric(10, 6))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.label(
                                                RichText::new(&entry.excerpt)
                                                    .monospace()
                                                    .size(12.0)
                                                    .color(ink()),
                                            );
                                        });
                                }
                                cliphist::SemanticKind::Link { .. } => {
                                    ui.label(
                                        RichText::new(&entry.preview).size(13.5).color(PURPLE),
                                    );
                                }
                                cliphist::SemanticKind::PlainText => {
                                    ui.label(RichText::new(&entry.excerpt).size(13.5).color(ink()));
                                }
                            }
                            if let Some((edit_id, draft)) = &mut self.clip_editing_note
                                && *edit_id == entry.id
                            {
                                ui.add_space(6.0);
                                let mut done = false;
                                ui.horizontal(|ui| {
                                    ui.add_sized(
                                        Vec2::new((ui.available_width() - 120.0).max(160.0), 26.0),
                                        egui::TextEdit::singleline(draft).hint_text("输入备注…"),
                                    );
                                    if compact_button(ui, "保存").clicked() {
                                        cliphist::set_note(entry.id, Some(draft.clone()));
                                        done = true;
                                    }
                                    if compact_button(ui, "取消").clicked() {
                                        done = true;
                                    }
                                });
                                if done {
                                    self.clip_editing_note = None;
                                }
                            } else if let Some(note) = &entry.note {
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(format!("备注：{note}"))
                                        .size(12.0)
                                        .color(muted()),
                                );
                            }
                        });
                    },
                );
            }
            if self.motion.clip_list.end_frame(&active_keys) {
                ui.ctx().request_repaint();
            }
            let clip_notice = self.clip_result.clone();
            motion::animated_reveal(
                ui,
                ui.id().with("clip_result_notice"),
                clip_notice.is_some(),
                reduced_motion,
                |ui| {
                    if let Some(result) = &clip_notice {
                        ui.add_space(8.0);
                        notice(ui, result, PURPLE);
                    }
                },
            );
        });

        if let Some((id, paste, plain_text)) = pending_clip_action {
            self.trigger_clip_action(id, paste, plain_text, false);
        }
    }

    fn draw_file_shelf(&mut self, ui: &mut egui::Ui) {
        let items = crate::shelf::snapshot(self.ui_preview);
        let connected = self.handle.status.connected() || self.ui_preview;
        #[cfg(windows)]
        let peer = self.handle.status.peer_fingerprint();
        #[cfg(windows)]
        let recipient = peer
            .and_then(|fp| {
                let cfg = self.config.lock().ok()?;
                cfg.devices
                    .record(&ms_core::topology::DeviceId::from_fingerprint(fp).to_string())
                    .map(|r| r.name.clone())
            })
            .or_else(|| self.handle.status.peer_address())
            .unwrap_or_else(|| "对端".into());
        #[cfg(windows)]
        let recipient = super::status_capsule::truncate_chars(&recipient, 12);
        let mut pending_send: Option<Vec<PathBuf>> = None;

        card(ui, "", "", |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 30.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(medium_text(
                        if cfg!(windows) {
                            "文件中转架"
                        } else {
                            "零拷贝文件中转架"
                        },
                        16.,
                    ));
                    tag_pill(ui, &format!("{} 项", items.len()), muted(), track());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if !items.is_empty() && compact_button(ui, "清空引用").clicked() {
                            crate::shelf::clear();
                        }
                        #[cfg(windows)]
                        {
                            let sendable = items.iter().filter(|s| !s.missing && !s.is_dir).count();
                            if connected
                                && sendable > 0
                                && compact_button(ui, &format!("发送 {sendable} 个至 {recipient}"))
                                    .clicked()
                            {
                                pending_send = Some(windows_ui::batch_paths(&items));
                            }
                        }
                        #[cfg(not(windows))]
                        {
                            let sendable: Vec<PathBuf> = items
                                .iter()
                                .filter(|s| !s.missing && !s.is_dir)
                                .map(|s| s.path.clone())
                                .collect();
                            if connected
                                && !sendable.is_empty()
                                && compact_button(ui, "全部发往对端").clicked()
                            {
                                pending_send = Some(sendable);
                            }
                        }
                    });
                },
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new(
if cfg!(windows){"拖入文件即可暂存路径，不会复制原文件。"}else{"把文件拖到本窗口或顶部液态玻璃胶囊即可暂存（仅保留路径引用，不复制原文件），切到需要时一键直传对端。"},
                )
                .size(12.5)
                .color(muted()),
            );
            ui.add_space(10.0);
            if items.is_empty() {
                surface_well(ui, |ui| {
                    ui.label(medium_text("中转架为空", 13.5));
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new("从访达 / 资源管理器把任意文件拖到这里或顶部胶囊即可加入。")
                            .size(12.0)
                            .color(muted()),
                    );
                });
            } else {
                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        ui.add_space(6.0);
                    }
                    surface_well(ui, |ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), 28.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                if cfg!(windows) {
                                    let width = (ui.available_width() - 268.).max(70.);
                                    ui.allocate_ui(Vec2::new(width, 22.), |ui| {
                                        ui.add(
                                            egui::Label::new(medium_text(&item.name, 13.5))
                                                .truncate(),
                                        )
                                        .on_hover_text(&item.name);
                                    });
                                } else {
                                    ui.label(medium_text(&item.name, 13.5));
                                }
                                if item.missing {
                                    tag_pill(ui, "原文件已移动", ERROR, ERROR.gamma_multiply(0.12));
                                } else if item.is_dir {
                                    tag_pill(ui, "文件夹", muted(), track());
                                } else {
                                    ui.label(
                                        RichText::new(human_size(item.size))
                                            .monospace()
                                            .size(12.0)
                                            .color(muted()),
                                    );
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0;
                                    if compact_button(ui, "移除").clicked() {
                                        crate::shelf::remove(item.id);
                                    }
                                    if connected
                                        && !item.missing
                                        && !item.is_dir
                                        && compact_button(ui, "发往对端").clicked()
                                    {
                                        pending_send = Some(vec![item.path.clone()]);
                                    }
                                });
                            },
                        );
                    });
                }
            }
        });

        if let Some(paths) = pending_send {
            #[cfg(windows)]
            self.send_shelf_to(peer, paths);
            #[cfg(not(windows))]
            self.send_shelf_paths(paths);
        }
    }

    fn draw_about(&mut self, ui: &mut egui::Ui, cfg: &mut Config, _dirty: &mut bool) {
        let now = ui.ctx().input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        let running = self.handle.is_running();
        let connected = self.handle.status.connected() && running;
        let (status_label, status_fg, status_bg) = if connected {
            ("已连接", GREEN, GREEN.gamma_multiply(0.10))
        } else if running {
            ("等待连接", PURPLE, purple_wash())
        } else {
            ("未连接", muted(), track())
        };
        let port = cfg.port.unwrap_or(config::DEFAULT_PEER_PORT);
        let addresses = local_network::connection_addresses(&self.local_ips, port);
        let primary_addr = addresses
            .first()
            .cloned()
            .unwrap_or_else(|| format!("UDP :{port}"));
        let log_dir = self
            .args
            .log_dir
            .clone()
            .or_else(crate::logging::default_log_dir);

        // 1. 运行与连接诊断 Bento 卡片
        card(ui, "", "", |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(medium_text("运行与连接诊断", 16.0));
                    if !cfg!(windows) {
                        tag_pill(ui, status_label, status_fg, status_bg);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if primary_button(ui, "导出诊断包").clicked() {
                            self.diag_result = Some(if self.ui_preview {
                                "预览模式：未导出用户日志。".into()
                            } else {
                                match diag::export(self.args.log_dir.as_deref()) {
                                    Ok(path) => format!("已导出到：{}", path.display()),
                                    Err(error) => format!("导出失败：{error}"),
                                }
                            });
                        }
                        if let Some(dir) = &log_dir
                            && compact_button(ui, "打开日志目录").clicked()
                        {
                            if self.ui_preview {
                                self.diag_result = Some("预览模式：未打开日志目录。".into());
                            } else if !dir.exists() {
                                self.diag_result = Some("日志目录尚未创建。".into());
                            } else if let Err(error) = open_path(dir) {
                                self.diag_result = Some(error);
                            }
                        }
                    });
                },
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new(if cfg!(windows) {
                    "导出到桌面，包含最近 7 天的日志、设备配置和版本信息。"
                } else {
                    "打包最近 7 天日志、设备配置与版本信息到桌面，便于排查连接或权限问题。"
                })
                .size(12.5)
                .color(muted()),
            );
            ui.add_space(10.0);

            let status_summary = self.handle.status_summary();
            let devices_summary = format!(
                "{} 台 · {}",
                cfg.devices.records.len(),
                if cfg.auto_start {
                    "自动连接已开"
                } else {
                    "手动连接"
                }
            );
            let draw_metric = |ui: &mut egui::Ui, label: &str, value: &str, mono: bool| {
                surface_well(ui, |ui| {
                    ui.label(RichText::new(label).size(11.5).color(muted()));
                    ui.add_space(3.0);
                    if mono {
                        ui.label(RichText::new(value).monospace().size(13.0).color(ink()));
                    } else {
                        ui.label(medium_text(value, 13.5));
                    }
                });
            };
            if ui.available_width() >= 600.0 {
                let gap = 10.0;
                let col_w = (ui.available_width() - gap * 2.0) / 3.0;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    ui.vertical(|ui| {
                        ui.set_width(col_w);
                        draw_metric(ui, "当前状态", &status_summary, false);
                    });
                    ui.vertical(|ui| {
                        ui.set_width(col_w);
                        draw_metric(ui, "本机监听地址", &primary_addr, true);
                    });
                    ui.vertical(|ui| {
                        ui.set_width(col_w);
                        draw_metric(
                            ui,
                            if cfg!(windows) {
                                "已保存设备 · 连接方式"
                            } else {
                                "已保存设备"
                            },
                            &devices_summary,
                            false,
                        );
                    });
                });
            } else {
                draw_metric(ui, "当前状态", &status_summary, false);
                ui.add_space(6.0);
                draw_metric(ui, "本机监听地址", &primary_addr, true);
                ui.add_space(6.0);
                draw_metric(
                    ui,
                    if cfg!(windows) {
                        "已保存设备 · 连接方式"
                    } else {
                        "已保存设备"
                    },
                    &devices_summary,
                    false,
                );
            }

            let diag_notice = self.diag_result.clone();
            motion::animated_reveal(
                ui,
                ui.id().with("diag_result_notice"),
                diag_notice.is_some(),
                reduced_motion,
                |ui| {
                    if let Some(result) = &diag_notice {
                        ui.add_space(10.0);
                        notice(ui, result, PURPLE);
                    }
                },
            );
        });

        ui.add_space(12.0);

        // 2. 关于 Fesilent Mouse 卡片
        card(ui, "", "", |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 32.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    brand(ui, true);
                    tag_pill(
                        ui,
                        &format!("v{}", env!("CARGO_PKG_VERSION")),
                        PURPLE,
                        purple_wash(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        tag_pill(ui, "Rust · egui 原生界面", muted(), track());
                    });
                },
            );
            ui.add_space(10.0);
            surface_well(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    ui.label(
                        RichText::new("Bundle ID: com.fesilent.mouse")
                            .monospace()
                            .size(12.0)
                            .color(muted()),
                    );
                    ui.label(
                        RichText::new(format!("通信协议: QUIC / TLS · UDP {port}"))
                            .monospace()
                            .size(12.0)
                            .color(muted()),
                    );
                });
                ui.add_space(6.0);
                ui.label(
                    RichText::new("基于 Yujay-Z / MouseShare 的 Fork，保留原作者署名与项目来源。")
                        .size(13.0)
                        .color(ink()),
                );
                ui.add_space(2.0);
                ui.label(
                    RichText::new("上游尚未附加开源许可证，来源与权利边界详见仓库 NOTICE.md。")
                        .size(12.0)
                        .color(muted()),
                );
            });
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                link_pill(ui, "Fesilent 官网", "https://fesilent.com");
                link_pill(
                    ui,
                    "GitHub 源码",
                    "https://github.com/id399-dzx/fesilent-mouse",
                );
                link_pill(ui, "原作者与上游", "https://github.com/Yujay-Z/MouseShare");
            });
        });
    }

    fn draw_pairing_dialog(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        let pending = self.handle.status.pending_pairing();
        let cache_id = egui::Id::new("pairing_modal_cache");
        if let Some(request) = &pending {
            ctx.data_mut(|data| {
                data.insert_temp(cache_id, (request.address.clone(), request.sas.clone()))
            });
        }
        let open = pending.is_some();
        let screen = ctx.screen_rect();
        let frame = self
            .motion
            .pairing_modal
            .update(open, screen.center(), now, reduced_motion);
        if !frame.visible {
            ctx.data_mut(|data| data.remove::<(String, String)>(cache_id));
            return;
        }
        let Some((address, sas)) = ctx.data(|data| data.get_temp::<(String, String)>(cache_id))
        else {
            return;
        };

        egui::Area::new(egui::Id::new("confirm_peer_pairing_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(
                    rect,
                    0.0,
                    Color32::from_rgba_unmultiplied(
                        24,
                        21,
                        34,
                        (74.0 * frame.backdrop_alpha).round() as u8,
                    ),
                );
            });

        egui::Area::new(egui::Id::new("confirm_peer_pairing"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, frame.offset)
            .show(ctx, |ui| {
                let glass_idx = ui.painter().add(egui::Shape::Noop);
                let resp = ui.scope(|ui| {
                    if frame.content_alpha < 0.999 {
                        ui.multiply_opacity(frame.content_alpha);
                    }
                    egui::Frame::new()
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::new(
                            1.0_f32,
                            if is_dark() {
                                Color32::from_rgba_unmultiplied(255, 255, 255, 58)
                            } else {
                                Color32::from_rgba_unmultiplied(255, 255, 255, 230)
                            },
                        ))
                        .corner_radius(22)
                        .inner_margin(22)
                        .show(ui, |ui| {
                            ui.set_width(350.0);
                            eyebrow(ui, "PAIR YOUR DEVICES");
                            ui.label(RichText::new("确认新设备").size(19.0).strong());
                            ui.add_space(4.0);
                            ui.label("请核对两台电脑上的配对码是否一致。");
                            ui.label(RichText::new(&address).small().monospace().color(muted()));
                            ui.add_space(12.0);
                            ui.label(RichText::new(&sas).monospace().size(34.0).color(purple()));
                            ui.add_space(12.0);
                            ui.add_enabled_ui(open, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    if secondary_button(ui, "拒绝").clicked() {
                                        self.handle.status.decide_pairing(false);
                                    }
                                    if primary_button(ui, "一致，确认配对").clicked() {
                                        self.handle.status.decide_pairing(true);
                                    }
                                });
                            });
                        });
                });
                let panel_rect = resp.response.rect;
                if panel_rect.is_finite()
                    && let Ok(engine) = self.motion.glass.lock()
                {
                    let pad = Vec2::new(22.0, 26.0);
                    let canvas_rect =
                        egui::Rect::from_min_max(panel_rect.min - pad, panel_rect.max + pad);
                    let params = liquid_glass::LensDrawParams {
                        center_pt: panel_rect.center() - canvas_rect.min,
                        half_pt: panel_rect.size() * 0.5,
                        radius_pt: 22.0,
                        bevel_pt: 20.0,
                        refract_pt: 14.0,
                        mag: 0.0,
                        disp: 0.14,
                        blur_c: 1.5,
                        blur_e: 2.8,
                        blur_sigma_pt: 9.0,
                        frost: if is_dark() { 0.80 } else { 0.74 },
                        frost_center: if is_dark() {
                            [0.10, 0.13, 0.21]
                        } else {
                            [0.99, 0.995, 1.0]
                        },
                        frost_edge: if is_dark() {
                            [0.06, 0.08, 0.14]
                        } else {
                            [0.91, 0.93, 0.97]
                        },
                        surface_rgb: if is_dark() {
                            [0.08, 0.10, 0.17]
                        } else {
                            [0.93, 0.94, 0.97]
                        },
                        rim: if is_dark() { 0.56 } else { 0.72 },
                        caustic: if is_dark() { 0.05 } else { 0.07 },
                        inner: 0.06,
                        top_refl: if is_dark() { 0.14 } else { 0.18 },
                        shadow_opacity: if is_dark() { 0.36 } else { 0.18 },
                        shadow_soft_pt: 18.0,
                        shadow_off_pt: 9.0,
                        stretch: Vec2::splat(1.0),
                        shift_pt: Vec2::ZERO,
                        light_dir: Vec2::new(0.4, -0.9),
                        light_mix: 0.4,
                        press_light: [0.0; 4],
                        body_x_pt: 0.0,
                        droplet_pt: [0.0; 3],
                        near_count: 0,
                        near_boxes_pt: [[0.0; 4]; 2],
                        near_shapes_pt: [[0.0; 2]; 2],
                        alpha: frame.content_alpha,
                    };
                    ui.painter()
                        .set(glass_idx, engine.make_lens_shape(canvas_rect, params));
                }
                if (frame.scale - 1.0).abs() > 1e-3 && panel_rect.is_finite() {
                    let center = panel_rect.center().to_vec2();
                    let transform =
                        egui::emath::TSTransform::from_translation(center * (1.0 - frame.scale))
                            * egui::emath::TSTransform::from_scaling(frame.scale);
                    ctx.transform_layer_shapes(ui.layer_id(), transform);
                }
            });

        if frame.animating {
            ctx.request_repaint();
        }
    }

    fn draw_forget_confirmation(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        if self.confirm_forget_devices
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.confirm_forget_devices = false;
        }
        let open = self.confirm_forget_devices;
        let screen = ctx.screen_rect();
        let frame = self
            .motion
            .forget_modal
            .update(open, screen.center(), now, reduced_motion);
        if !frame.visible {
            return;
        }

        egui::Area::new(egui::Id::new("forget_paired_devices_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(
                    rect,
                    0.0,
                    Color32::from_rgba_unmultiplied(
                        24,
                        21,
                        34,
                        (74.0 * frame.backdrop_alpha).round() as u8,
                    ),
                );
                if open && resp.clicked() {
                    self.confirm_forget_devices = false;
                }
            });

        egui::Area::new(egui::Id::new("forget_paired_devices"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, frame.offset)
            .show(ctx, |ui| {
                let glass_idx = ui.painter().add(egui::Shape::Noop);
                let resp = ui.scope(|ui| {
                    if frame.content_alpha < 0.999 {
                        ui.multiply_opacity(frame.content_alpha);
                    }
                    egui::Frame::new()
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::new(
                            1.0_f32,
                            if is_dark() {
                                Color32::from_rgba_unmultiplied(255, 255, 255, 58)
                            } else {
                                Color32::from_rgba_unmultiplied(255, 255, 255, 230)
                            },
                        ))
                        .corner_radius(22)
                        .inner_margin(22)
                        .show(ui, |ui| {
                            ui.set_width(350.0);
                            ui.label(RichText::new("忘记已配对设备？").size(18.0).strong());
                            ui.add_space(6.0);
                            ui.label(
                                "当前连接会停止。请在两台电脑上都先忘记已配对设备，再重新连接并核对配对码。",
                            );
                            ui.label(
                                RichText::new("本机身份与其他设置会保留。")
                                    .small()
                                    .color(muted()),
                            );
                            ui.add_space(12.0);
                            ui.add_enabled_ui(open, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    if secondary_button(ui, "取消").clicked() {
                                        self.confirm_forget_devices = false;
                                    }
                                    if primary_button(ui, "忘记并断开").clicked() {
                                        self.confirm_forget_devices = false;
                                        if self.ui_preview {
                                            self.connection_notice =
                                                Some("预览模式：未修改已配对设备。".into());
                                        } else {
                                            self.pending_forget_device = None;
                                            self.forget_all_pending = true;
                                            self.handle.forget_devices();
                                            self.connection_notice = Some(
                                                "正在清除本机配对记录；请在另一台电脑上也先忘记设备，再重新连接。"
                                                    .into(),
                                            );
                                        }
                                    }
                                });
                            });
                        });
                });
                let panel_rect = resp.response.rect;
                if panel_rect.is_finite()
                    && let Ok(engine) = self.motion.glass.lock()
                {
                    let pad = Vec2::new(22.0, 26.0);
                    let canvas_rect =
                        egui::Rect::from_min_max(panel_rect.min - pad, panel_rect.max + pad);
                    let params = liquid_glass::LensDrawParams {
                        center_pt: panel_rect.center() - canvas_rect.min,
                        half_pt: panel_rect.size() * 0.5,
                        radius_pt: 22.0,
                        bevel_pt: 20.0,
                        refract_pt: 14.0,
                        mag: 0.0,
                        disp: 0.14,
                        blur_c: 1.5,
                        blur_e: 2.8,
                        blur_sigma_pt: 9.0,
                        frost: if is_dark() { 0.80 } else { 0.74 },
                        frost_center: if is_dark() {
                            [0.10, 0.13, 0.21]
                        } else {
                            [0.99, 0.995, 1.0]
                        },
                        frost_edge: if is_dark() {
                            [0.06, 0.08, 0.14]
                        } else {
                            [0.91, 0.93, 0.97]
                        },
                        surface_rgb: if is_dark() {
                            [0.08, 0.10, 0.17]
                        } else {
                            [0.93, 0.94, 0.97]
                        },
                        rim: if is_dark() { 0.56 } else { 0.72 },
                        caustic: if is_dark() { 0.05 } else { 0.07 },
                        inner: 0.06,
                        top_refl: if is_dark() { 0.14 } else { 0.18 },
                        shadow_opacity: if is_dark() { 0.36 } else { 0.18 },
                        shadow_soft_pt: 18.0,
                        shadow_off_pt: 9.0,
                        stretch: Vec2::splat(1.0),
                        shift_pt: Vec2::ZERO,
                        light_dir: Vec2::new(0.4, -0.9),
                        light_mix: 0.4,
                        press_light: [0.0; 4],
                        body_x_pt: 0.0,
                        droplet_pt: [0.0; 3],
                        near_count: 0,
                        near_boxes_pt: [[0.0; 4]; 2],
                        near_shapes_pt: [[0.0; 2]; 2],
                        alpha: frame.content_alpha,
                    };
                    ui.painter()
                        .set(glass_idx, engine.make_lens_shape(canvas_rect, params));
                }
                if (frame.scale - 1.0).abs() > 1e-3 && panel_rect.is_finite() {
                    let center = panel_rect.center().to_vec2();
                    let transform = egui::emath::TSTransform::from_translation(
                        center * (1.0 - frame.scale),
                    ) * egui::emath::TSTransform::from_scaling(frame.scale);
                    ctx.transform_layer_shapes(ui.layer_id(), transform);
                }
            });

        if frame.animating {
            ctx.request_repaint();
        }
    }
}

// 只改变已停止会话的展示；不自动连接、不修改后台错误，也不放宽输入权限检查。
fn permission_ready_to_retry(
    is_mac: bool,
    granted: bool,
    running: bool,
    phase: ConnectionPhase,
) -> bool {
    is_mac && granted && !running && phase == ConnectionPhase::PermissionRequired
}

fn shortcut_editor(
    ui: &mut egui::Ui,
    label: &str,
    shortcut: &mut crate::config::ShortcutConfig,
) -> bool {
    let before = *shortcut;
    surface_well(ui, |ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 24.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.label(medium_text(label, 13.5));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    tag_pill(ui, &shortcut.label(), PURPLE, purple_wash());
                });
            },
        );
        ui.add_space(6.0);
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 30.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let mut modifiers =
                    match (shortcut.ctrl, shortcut.alt, shortcut.shift, shortcut.meta) {
                        (true, true, false, false) => 0,
                        (true, false, true, false) => 1,
                        (false, true, true, false) => 2,
                        (true, false, false, true) => 3,
                        _ => 0,
                    };
                let labels = ["Ctrl + Alt", "Ctrl + Shift", "Alt + Shift", "Ctrl + Win/⌘"];
                egui::ComboBox::from_id_salt((label, "modifiers"))
                    .width(126.0)
                    .selected_text(labels[modifiers])
                    .show_ui(ui, |ui| {
                        for (index, text) in labels.iter().enumerate() {
                            ui.selectable_value(&mut modifiers, index, *text);
                        }
                    });
                (shortcut.ctrl, shortcut.alt, shortcut.shift, shortcut.meta) = match modifiers {
                    1 => (true, false, true, false),
                    2 => (false, true, true, false),
                    3 => (true, false, false, true),
                    _ => (true, true, false, false),
                };
                ui.label(RichText::new("+").size(13.0).color(muted()));
                egui::ComboBox::from_id_salt((label, "key"))
                    .width(74.0)
                    .selected_text(shortcut.label().rsplit(" + ").next().unwrap_or("空格"))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut shortcut.key, 0x2C, "空格");
                        for index in 0..26 {
                            ui.selectable_value(
                                &mut shortcut.key,
                                4 + index,
                                char::from(b'A' + index as u8).to_string(),
                            );
                        }
                        for index in 1..=12 {
                            ui.selectable_value(
                                &mut shortcut.key,
                                0x39 + index,
                                format!("F{index}"),
                            );
                        }
                    });
            },
        );
    });
    *shortcut != before
}

/// 工作区里一台设备的展示信息。
pub(super) struct ScreenVisual<'a> {
    /// 屏内主标题（本机为型号名，对端为用户命名）。
    pub title: &'a str,
    /// 屏内胶囊（系统或型号）。
    pub badge: &'a str,
    /// 屏幕下方角色说明。
    pub role: &'a str,
    pub form: crate::device_model::DeviceForm,
    /// 真实屏幕宽高比；未知时用 16:10。
    pub aspect: Option<f32>,
    /// 设备实时电量 `(百分比, 是否充电)`；台式机或未知时为 `None`。
    pub battery: Option<(u8, bool)>,
}

/// 屏幕面板在设备占位矩形里的实际位置：按真实宽高比收进占位框、顶部对齐，
/// 笔记本给键盘底座留出高度。
fn screen_panel(
    rect: egui::Rect,
    form: crate::device_model::DeviceForm,
    aspect: Option<f32>,
) -> egui::Rect {
    let aspect = aspect
        .filter(|a| a.is_finite())
        .unwrap_or(1.6)
        .clamp(1.2, 2.4);
    let reserve = if form == crate::device_model::DeviceForm::Laptop {
        7.0
    } else {
        0.0
    };
    let max_h = rect.height() - reserve;
    let mut size = Vec2::new(max_h * aspect, max_h);
    if size.x > rect.width() {
        size = Vec2::new(rect.width(), rect.width() / aspect);
    }
    egui::Rect::from_min_size(
        egui::pos2(
            rect.center().x - size.x * 0.5,
            rect.top() + (max_h - size.y) * 0.5,
        ),
        size,
    )
}

fn draw_screen(
    painter: &egui::Painter,
    rect: egui::Rect,
    visual: &ScreenVisual<'_>,
    active_weight: f32,
) {
    use crate::device_model::DeviceForm;
    let active_weight = active_weight.clamp(0.0, 1.0);
    let panel = screen_panel(rect, visual.form, visual.aspect);
    let dark = is_dark();
    let body = if dark {
        Color32::from_rgb(72, 78, 96)
    } else {
        Color32::from_rgb(212, 217, 227)
    };
    let body_dark = if dark {
        Color32::from_rgb(50, 56, 70)
    } else {
        Color32::from_rgb(190, 196, 209)
    };
    let led_color = if dark {
        Color32::from_rgb(172, 186, 220)
    } else {
        Color32::WHITE
    };

    // 硬件（先画，屏幕面板压在上面）
    let stand = |painter: &egui::Painter| {
        let neck = egui::Rect::from_center_size(
            panel.center_bottom() + Vec2::new(0.0, 4.5),
            Vec2::new(14.0, 7.0),
        );
        painter.rect_filled(neck, 1.5, body);
        let foot = egui::Rect::from_center_size(
            panel.center_bottom() + Vec2::new(0.0, 9.5),
            Vec2::new(42.0, 4.0),
        );
        painter.rect_filled(foot, 2.0, body);
        foot
    };
    match visual.form {
        DeviceForm::Laptop => {
            // 键盘底座：比屏幕略宽的扁梯形 + 开合凹口
            let top_y = panel.bottom();
            let bottom_y = top_y + 6.0;
            let half_top = panel.width() * 0.5 + 6.0;
            let half_bottom = panel.width() * 0.5 + 12.0;
            let cx = panel.center().x;
            painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(cx - half_top, top_y),
                    egui::pos2(cx + half_top, top_y),
                    egui::pos2(cx + half_bottom, bottom_y - 1.5),
                    egui::pos2(cx + half_bottom - 2.0, bottom_y),
                    egui::pos2(cx - half_bottom + 2.0, bottom_y),
                    egui::pos2(cx - half_bottom, bottom_y - 1.5),
                ],
                body,
                Stroke::NONE,
            ));
            let notch = egui::Rect::from_center_size(
                egui::pos2(cx, top_y + 1.2),
                Vec2::new(panel.width() * 0.16, 2.4),
            );
            painter.rect_filled(notch, 1.2, body_dark);
        }
        DeviceForm::AllInOne => {
            // 一体机：斜置支架
            let neck = egui::Rect::from_center_size(
                panel.center_bottom() + Vec2::new(0.0, 5.0),
                Vec2::new(panel.width() * 0.2, 10.0),
            );
            painter.rect_filled(neck, 1.0, body);
            let foot = egui::Rect::from_center_size(
                panel.center_bottom() + Vec2::new(0.0, 10.5),
                Vec2::new(panel.width() * 0.32, 3.0),
            );
            painter.rect_filled(foot, 1.5, body_dark);
        }
        DeviceForm::CompactDesktop => {
            let foot = stand(painter);
            // 小主机：显示器脚边的扁圆角方盒
            let mini = egui::Rect::from_min_size(
                egui::pos2(foot.right() + 10.0, foot.bottom() - 9.0),
                Vec2::new(30.0, 9.0),
            );
            painter.rect_filled(
                mini.translate(Vec2::new(0.0, 1.5)),
                3.0,
                Color32::from_rgba_unmultiplied(15, 23, 42, 14),
            );
            painter.rect_filled(mini, 3.0, body);
            painter.circle_filled(
                egui::pos2(mini.left() + 5.0, mini.center().y),
                0.9,
                led_color,
            );
        }
        DeviceForm::Tower => {
            let foot = stand(painter);
            // 塔式机箱：立在屏幕右侧
            let tower_h = (panel.height() * 0.55).clamp(30.0, 46.0);
            let tower = egui::Rect::from_min_size(
                egui::pos2(panel.right() + 8.0, foot.bottom() - tower_h),
                Vec2::new(16.0, tower_h),
            );
            painter.rect_filled(
                tower.translate(Vec2::new(0.0, 1.5)),
                3.0,
                Color32::from_rgba_unmultiplied(15, 23, 42, 14),
            );
            painter.rect_filled(tower, 3.0, body);
            painter.circle_filled(
                egui::pos2(tower.center().x, tower.top() + 6.0),
                1.4,
                led_color,
            );
        }
        DeviceForm::Display => {
            stand(painter);
        }
    }

    // 柔和多层投影 + 激活态淡靛紫光圈
    painter.rect_filled(
        panel.translate(Vec2::new(0.0, 5.0)).expand(2.0),
        14,
        Color32::from_rgba_unmultiplied(
            5,
            8,
            18,
            if dark {
                (44.0 + 34.0 * active_weight) as u8
            } else {
                (12.0 + 12.0 * active_weight) as u8
            },
        ),
    );
    if active_weight > 0.01 {
        painter.rect_filled(
            panel.expand(3.5 + 2.0 * active_weight),
            16,
            purple().gamma_multiply(if dark { 0.22 } else { 0.09 } * active_weight),
        );
    }
    let panel_fill = if dark {
        Color32::from_rgb(26, 31, 46)
    } else {
        Color32::WHITE
    };
    painter.rect_filled(panel, 13, panel_fill);
    // 一体机：屏幕下方铝制下巴
    let glass_area = if visual.form == DeviceForm::AllInOne {
        let chin_h = (panel.height() * 0.17).clamp(10.0, 16.0);
        let chin =
            egui::Rect::from_min_max(egui::pos2(panel.left(), panel.bottom() - chin_h), panel.max);
        painter.rect_filled(
            chin,
            egui::CornerRadius {
                nw: 0,
                ne: 0,
                sw: 13,
                se: 13,
            },
            if dark {
                Color32::from_rgb(54, 60, 76)
            } else {
                Color32::from_rgb(226, 230, 238)
            },
        );
        egui::Rect::from_min_max(panel.min, egui::pos2(panel.right(), chin.top()))
    } else {
        panel
    };
    let bezel = glass_area.shrink(3.5);
    let bezel_fill = if dark {
        Color32::from_rgb(18, 22, 34)
    } else {
        surface_subtle()
    };
    painter.rect_filled(bezel, 9.5, bezel_fill);
    if let Some((pct, charging)) = visual.battery {
        let pct_str = format!("{pct}%");
        let font = FontId::monospace(10.0);
        let pct_col = if charging {
            GREEN
        } else if pct <= 15 {
            ERROR
        } else if pct <= 25 {
            AMBER
        } else {
            muted()
        };
        let text_galley = painter.layout_no_wrap(pct_str, font, pct_col);
        let text_w = text_galley.size().x;
        let icon_w = 16.5_f32;
        let icon_h = 8.8_f32;
        let pad_r = 7.0_f32;
        let top_y = bezel.top() + 7.0;
        let text_pos = egui::pos2(bezel.right() - pad_r - text_w, top_y - 1.0);
        let icon_rect = egui::Rect::from_min_size(
            egui::pos2(text_pos.x - icon_w - 3.5, top_y + 1.2),
            Vec2::new(icon_w, icon_h),
        );
        paint_battery_icon(painter, icon_rect, pct, charging, muted(), 0.92);
        painter.galley(text_pos, text_galley, pct_col);
    }
    let idle_stroke = if dark {
        Color32::from_rgba_unmultiplied(255, 255, 255, 38)
    } else {
        Color32::from_rgb(208, 213, 224)
    };
    let active_stroke = if dark { purple() } else { PRIMARY };
    painter.rect_stroke(
        panel,
        13,
        Stroke::new(
            motion::lerp_f32(1.15, 1.85, active_weight),
            motion::lerp_color(idle_stroke, active_stroke, active_weight),
        ),
        egui::StrokeKind::Inside,
    );

    // 屏内主标题与胶囊（过长时按宽度截断）
    let center = glass_area.center();
    let max_text_w = (glass_area.width() - 16.0).max(40.0);
    let title_galley = painter.layout(
        visual.title.to_owned(),
        medium_font(15.0),
        ink(),
        max_text_w,
    );
    let title_galley = if title_galley.rows.len() > 1 {
        let mut job = egui::text::LayoutJob::simple_singleline(
            visual.title.to_owned(),
            medium_font(15.0),
            ink(),
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(max_text_w);
        painter.layout_job(job)
    } else {
        title_galley
    };
    let title_pos = center
        - Vec2::new(
            title_galley.size().x * 0.5,
            12.0 + title_galley.size().y * 0.5,
        );
    painter.galley(title_pos, title_galley, ink());

    let badge_center = center + Vec2::new(0.0, 15.0);
    let idle_alpha = 1.0 - (active_weight / 0.45).clamp(0.0, 1.0);
    let active_alpha = ((active_weight - 0.55) / 0.45).clamp(0.0, 1.0);
    let badge_text_w = painter
        .layout_no_wrap(visual.badge.to_owned(), medium_font(11.5), muted())
        .size()
        .x
        .max(48.0);
    let badge_w = (badge_text_w + 22.0).min(max_text_w + 8.0);
    let badge_rect = egui::Rect::from_center_size(badge_center, Vec2::new(badge_w, 22.0));
    painter.rect_filled(
        badge_rect,
        11.0,
        motion::lerp_color(track(), purple_wash(), active_weight),
    );
    if idle_alpha > 0.01 {
        painter.text(
            badge_center,
            egui::Align2::CENTER_CENTER,
            visual.badge,
            medium_font(11.5),
            muted().gamma_multiply(idle_alpha),
        );
    }
    if active_alpha > 0.01 {
        painter.text(
            badge_center,
            egui::Align2::CENTER_CENTER,
            "正在使用",
            medium_font(11.5),
            purple().gamma_multiply(active_alpha),
        );
    }

    painter.text(
        rect.center_bottom() + Vec2::new(0.0, 26.0),
        egui::Align2::CENTER_CENTER,
        visual.role,
        FontId::proportional(12.5),
        muted(),
    );
}

pub(super) fn spawn_local_ip_monitor() -> std::sync::mpsc::Receiver<Vec<String>> {
    local_network::monitor()
}

#[cfg(test)]
mod permission_tests {
    use super::*;

    #[test]
    fn 授权恢复只展示重新连接且不掩盖其他错误() {
        let phase = ConnectionPhase::PermissionRequired;
        assert!(!permission_ready_to_retry(true, false, false, phase));
        assert!(permission_ready_to_retry(true, true, false, phase));
        assert!(!permission_ready_to_retry(true, false, false, phase));
        assert!(!permission_ready_to_retry(true, true, true, phase));
        assert!(!permission_ready_to_retry(false, true, false, phase));
        for phase in [
            ConnectionPhase::Failed,
            ConnectionPhase::Connected,
            ConnectionPhase::Idle,
        ] {
            assert!(!permission_ready_to_retry(true, true, false, phase));
        }
    }
}

/// 空间排列按真实比例画所需的信息（F-1067 二期）。
struct PhysicalCanvasInfo {
    snapshot: ms_core::physical::LayoutSnapshot,
    guide_supported: bool,
    /// 本端 / 对端（沿相邻边毫米, 垂直相邻边毫米）。
    own: (f32, f32),
    peer: (f32, f32),
    side: ms_proto::Edge,
}

impl PhysicalCanvasInfo {
    /// 拖动中指针 → 候选对齐位置（已夹到允许范围）。
    fn candidate_align(
        &self,
        canvas: egui::Rect,
        side: Side,
        align_now: f64,
        pointer: egui::Pos2,
    ) -> f64 {
        let start =
            ms_core::physical::peer_start_mm(self.own.0.into(), self.peer.0.into(), align_now);
        let layout = workspace::physical_rects(canvas, side, self.own, self.peer, start as f32);
        let start = workspace::peer_start_from_pointer(&layout, side, self.peer.0, pointer);
        ms_core::physical::align_for_peer_start(self.own.0.into(), self.peer.0.into(), start.into())
    }
}

fn side_edge(side: Side) -> ms_proto::Edge {
    match side {
        Side::Left => ms_proto::Edge::Left,
        Side::Top => ms_proto::Edge::Top,
        Side::Right => ms_proto::Edge::Right,
        Side::Bottom => ms_proto::Edge::Bottom,
    }
}

/// 两端尺寸都已知、开关开着时返回按比例画所需信息；否则 None（空间排列保持原样）。
fn physical_canvas_info(
    status: &crate::status::ConnStatus,
    cfg: &Config,
    side: Side,
) -> Option<PhysicalCanvasInfo> {
    use ms_core::physical::edge_extent;
    if !cfg.physical_align {
        return None;
    }
    let (snapshot, guide_supported) = status.physical_layout()?;
    let edge = side_edge(side);
    let own = edge_extent(&snapshot.own, &snapshot.own_rect, edge)?;
    let peer = edge_extent(
        &snapshot.peer,
        &snapshot.peer_rect,
        ms_core::layout::opposite(edge),
    )?;
    Some(PhysicalCanvasInfo {
        snapshot,
        guide_supported,
        own: (own.0 as f32, own.1 as f32),
        peer: (peer.0 as f32, peer.1 as f32),
        side: edge,
    })
}

fn edge_side(edge: ms_proto::Edge) -> Side {
    match edge {
        ms_proto::Edge::Left => Side::Left,
        ms_proto::Edge::Top => Side::Top,
        ms_proto::Edge::Right => Side::Right,
        ms_proto::Edge::Bottom => Side::Bottom,
    }
}

/// 两台设备之间的点（对齐卡片入口、卡片生长锚点）。
fn between_point(own: egui::Rect, peer: egui::Rect, side: Side) -> egui::Pos2 {
    match side {
        Side::Left => egui::pos2((peer.max.x + own.min.x) / 2.0, own.center().y),
        Side::Right => egui::pos2((own.max.x + peer.min.x) / 2.0, own.center().y),
        Side::Top => egui::pos2(own.center().x, (peer.max.y + own.min.y) / 2.0),
        Side::Bottom => egui::pos2(own.center().x, (own.max.y + peer.min.y) / 2.0),
    }
}

/// 对齐卡片在读不到尺寸 / 开关关闭时显示的原因。
fn align_unavailable_text(cfg: &Config, mode: Option<ms_core::physical::CrossingMode>) -> String {
    use ms_core::physical::CrossingMode;
    if !cfg.physical_align {
        return "已在「使用偏好」中关闭「按显示器真实尺寸对齐光标」，当前按比例对齐。".to_string();
    }
    match mode {
        Some(CrossingMode::Ratio { reason }) => format!("{reason}，当前按比例对齐，暂时无法调整。"),
        Some(CrossingMode::Physical { .. }) => "正在读取两块屏幕的尺寸，请稍候。".to_string(),
        None => "连接设备后才能调整对齐。".to_string(),
    }
}

/// 两块屏相邻边上真正重叠（可穿越）的那一段；不重叠时取最近点的一小段。
fn overlap_segment(own: egui::Rect, peer: egui::Rect, side: Side) -> [egui::Pos2; 2] {
    let (lo, hi) = if side.vertical() {
        (own.min.x.max(peer.min.x), own.max.x.min(peer.max.x))
    } else {
        (own.min.y.max(peer.min.y), own.max.y.min(peer.max.y))
    };
    let (lo, hi) = if hi > lo { (lo, hi) } else { (hi, hi + 2.0) };
    match side {
        Side::Left => [egui::pos2(own.min.x, lo), egui::pos2(own.min.x, hi)],
        Side::Right => [egui::pos2(own.max.x, lo), egui::pos2(own.max.x, hi)],
        Side::Top => [egui::pos2(lo, own.min.y), egui::pos2(hi, own.min.y)],
        Side::Bottom => [egui::pos2(lo, own.max.y), egui::pos2(hi, own.max.y)],
    }
}

/// 穿越手感卡片里的「当前换算方式」一行（F-1067）。
fn crossing_mode_text(mode: Option<ms_core::physical::CrossingMode>) -> String {
    use ms_core::physical::CrossingMode;
    match mode {
        Some(CrossingMode::Physical {
            own_inches,
            peer_inches,
        }) => {
            format!("当前：按物理尺寸对齐 · 本机 {own_inches:.1} 英寸 · 对端 {peer_inches:.1} 英寸")
        }
        Some(CrossingMode::Ratio { reason }) => format!("当前：按比例对齐 · {reason}"),
        None => "连接设备后显示当前的对齐方式。".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 对齐卡片入口在两设备之间() {
        let own = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), Vec2::new(100.0, 80.0));
        let peer = egui::Rect::from_min_size(egui::pos2(140.0, 0.0), Vec2::new(100.0, 80.0));
        assert_eq!(
            between_point(own, peer, Side::Right),
            egui::pos2(120.0, 40.0)
        );
        assert_eq!(
            between_point(peer, own, Side::Left),
            egui::pos2(120.0, 40.0)
        );
    }

    #[test]
    fn 对齐卡片不可用原因() {
        use ms_core::physical::CrossingMode;
        let mut cfg = Config::default();
        assert_eq!(
            align_unavailable_text(&cfg, None),
            "连接设备后才能调整对齐。"
        );
        assert_eq!(
            align_unavailable_text(
                &cfg,
                Some(CrossingMode::Ratio {
                    reason: "对端尺寸未知"
                })
            ),
            "对端尺寸未知，当前按比例对齐，暂时无法调整。"
        );
        cfg.physical_align = false;
        assert!(align_unavailable_text(&cfg, None).contains("已在「使用偏好」中关闭"));
    }

    #[test]
    fn 穿屏换算说明文字() {
        use ms_core::physical::CrossingMode;
        assert_eq!(
            crossing_mode_text(Some(CrossingMode::Physical {
                own_inches: 13.6,
                peer_inches: 27.0
            })),
            "当前：按物理尺寸对齐 · 本机 13.6 英寸 · 对端 27.0 英寸"
        );
        assert_eq!(
            crossing_mode_text(Some(CrossingMode::Ratio {
                reason: "对端版本较旧"
            })),
            "当前：按比例对齐 · 对端版本较旧"
        );
        assert_eq!(crossing_mode_text(None), "连接设备后显示当前的对齐方式。");
    }
}
