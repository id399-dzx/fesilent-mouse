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
#[path = "page_about.rs"]
mod page_about;
#[path = "page_controls.rs"]
mod page_controls;
#[cfg(target_os = "macos")]
#[path = "page_phone.rs"]
mod page_phone;
#[path = "page_sharing.rs"]
mod page_sharing;
#[path = "page_workspace.rs"]
mod page_workspace;
#[path = "theme.rs"]
mod theme;
#[path = "workspace.rs"]
mod workspace;
pub(super) use motion::MotionState;
#[cfg(target_os = "macos")]
pub(super) use page_phone::PhonePage;
#[cfg(target_os = "macos")]
pub(super) use page_workspace::open_accessibility_settings;
use theme::*;
use workspace::Side;

/// 主窗口的几页，先后就是导航里从左到右的先后。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    Connection,
    Sharing,
    #[cfg(target_os = "macos")]
    Phone,
    Controls,
    About,
}

impl Section {
    /// 预览模式下按 FESILENT_UI_PREVIEW_SECTION 选择首屏（connection/sharing/phone/controls/about），
    /// switch 是来回切，见 `App::draw`。
    pub(super) fn from_preview_env() -> Self {
        match std::env::var("FESILENT_UI_PREVIEW_SECTION").ok().as_deref() {
            Some("files") => Self::Sharing,
            Some("sharing") => Self::Sharing,
            #[cfg(target_os = "macos")]
            Some("phone") => Self::Phone,
            Some("controls") => Self::Controls,
            Some("about") => Self::About,
            _ => Self::Connection,
        }
    }

    /// 导航里的几项。手机屏只有 Mac 上有，在 Mac 上预览 Windows 的界面时也不列。
    fn nav_items(mac: bool) -> impl Iterator<Item = (Self, &'static str)> {
        [
            (Self::Connection, "工作空间"),
            (Self::Sharing, "共享记录"),
            #[cfg(target_os = "macos")]
            (Self::Phone, "手机屏"),
            (Self::Controls, "使用偏好"),
            (Self::About, "关于与诊断"),
        ]
        .into_iter()
        .filter(move |(section, _)| mac || !section.is_phone())
    }

    fn nav_index(self) -> usize {
        self as usize
    }

    pub(super) fn is_phone(self) -> bool {
        #[cfg(target_os = "macos")]
        return self == Self::Phone;
        #[cfg(not(target_os = "macos"))]
        false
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
    dark: bool,
    alpha: f32,
) {
    theme::paint_battery_icon(painter, rect, percent, charging, outline, dark, alpha);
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

/// 顶栏、底栏的底和描边。`shade` 是手机屏那面墙盖住了多少，全盖住时栏上只剩一层薄薄的白。
fn bar_frame(shade: f32, margin: i8) -> egui::Frame {
    let line = if is_dark() {
        border_subtle()
    } else {
        Color32::from_rgba_unmultiplied(226, 231, 242, 235)
    };
    let fill = bar_fill().lerp_to_gamma(Color32::from_white_alpha(15), shade);
    let line = line.lerp_to_gamma(Color32::from_white_alpha(26), shade);
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, line))
        .inner_margin(egui::Margin::symmetric(0, margin))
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
        // 动画检查：FESILENT_UI_PREVIEW_SECTION=switch 每秒在工作空间和手机屏之间换一次
        #[cfg(target_os = "macos")]
        if self.ui_preview
            && std::env::var("FESILENT_UI_PREVIEW_SECTION").as_deref() == Ok("switch")
        {
            let phone = ctx.input(|input| input.time) as u64 % 2 == 1;
            self.section = if phone {
                Section::Phone
            } else {
                Section::Connection
            };
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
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
        #[cfg(target_os = "macos")]
        let shade = self.phone_shade(ctx, reduced_motion);
        #[cfg(not(target_os = "macos"))]
        let shade = 0.0;
        // 手机屏那一页总是深色，别的跟着设置和系统走；换了当场就换
        let dark = shade > 0.5 || effective_dark_mode(cfg.theme_mode);
        if dark != is_dark() {
            set_dark_mode(dark);
            install(ctx);
        }
        if shade < 1.0 {
            paint_window_backdrop(ctx);
        }
        #[cfg(target_os = "macos")]
        let wall = ctx
            .layer_painter(egui::LayerId::background())
            .add(egui::Shape::Noop);
        let nav_axis = motion::Axis::Horizontal;
        let mut animating = false;

        self.draw_footer(ctx, &cfg, shade);
        egui::TopBottomPanel::top("workspace_header")
            .frame(bar_frame(shade, 10))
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
                            animating |= self.draw_navigation(ui, shade, now, reduced_motion);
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
                #[cfg(target_os = "macos")]
                if self.section == Section::Phone {
                    return self.draw_phone_page(ui, &section_frame);
                }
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
if self.section!=Section::Connection && (self.section!=Section::Sharing){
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
                                            #[cfg(target_os = "macos")]
                                            Section::Phone => ("", ""),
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
                                        #[cfg(target_os = "macos")]
                                        Section::Phone => {}
                                    }
                                    ui.add_space(10.0);
                                });
                            });
                        });
                    });
            });

        #[cfg(target_os = "macos")]
        self.paint_phone_wall(ctx, wall, shade);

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
        #[cfg(target_os = "macos")]
        if self.section == Section::Phone {
            return page_phone::draw_pill(ui, &self.phone_snapshot());
        }
        let running = self.handle.is_running();
        let phase = self.handle.status.displayed_phase();
        // F-1085：3 秒内恢复的重连不打扰用户，仍显示已连接。
        let connected =
            (self.handle.status.connected() || phase == ConnectionPhase::Connected) && running;
        let locked = connected && self.handle.status.local_locked();
        let (dot_color, text) = if locked {
            (PURPLE, "已锁定".to_owned())
        } else if connected {
            let suffix = self
                .handle
                .status
                .rtt_ms()
                // F-1082：延迟正常时只写「已连接」，偏高才显示数字。
                .filter(|&rtt| rtt >= 30)
                .map(|rtt| format!(" · 延迟 {rtt} ms"))
                // 窗口窄、导航项多时放不下，压到导航上不如不写
                .filter(|_| ui.available_width() > 165.0)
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
                frost_center: if is_dark() {
                    [0.16, 0.19, 0.27]
                } else {
                    [1.0; 3]
                },
                frost_edge: if is_dark() {
                    [0.19, 0.23, 0.32]
                } else {
                    [0.955, 0.97, 0.996]
                },
                surface_rgb: [0.96, 0.97, 0.99],
                rim: if is_dark() { 0.22 } else { 0.60 },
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

    fn draw_navigation(
        &mut self,
        ui: &mut egui::Ui,
        shade: f32,
        now: f64,
        reduced_motion: bool,
    ) -> bool {
        let mut animating = false;
        let nav_id = ui.make_persistent_id("glass_top_navigation_lens");
        // 手机屏那面墙上，选中的这一项和浅色主题一样是白的
        let dark_lens = is_dark() && shade <= 0.5;
        let active_ink = if dark_lens { ink() } else { INK };
        let idle_ink = muted().lerp_to_gamma(Color32::from_rgb(0xD6, 0xD9, 0xF2), shade);
        egui::Frame::new()
            .fill(track())
            .stroke(Stroke::new(
                1.0_f32,
                Color32::from_white_alpha(190).lerp_to_gamma(Color32::from_white_alpha(30), shade),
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

                    let mut items = Vec::new();
                    let mut selected_rect = egui::Rect::NOTHING;
                    let mut hovered_rect = None;
                    let mut pointer_held = false;

                    for (section, label) in Section::nav_items(self.is_mac_ui()) {
                        let galley = ui.painter().layout_no_wrap(
                            label.to_owned(),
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
                            self.section = section;
                        }
                        if self.section != section && (response.hovered() || response.has_focus()) {
                            hovered_rect = Some(rect);
                        }
                        if self.section == section {
                            selected_rect = rect;
                        }
                        items.push((section, label, rect, response.hovered()));
                    }

                    if let Some(rect) = hovered_rect {
                        ui.painter().set(
                            hover_idx,
                            egui::Shape::rect_filled(
                                rect,
                                18.0,
                                if is_dark() {
                                    Color32::from_white_alpha(16)
                                } else {
                                    Color32::from_rgba_unmultiplied(20, 21, 25, 11)
                                },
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
                    for (_, label, rect, hovered) in &items {
                        let idle_color = if *hovered { ink() } else { idle_ink };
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
                                dark_lens,
                                pill.alpha,
                            );
                            travel = t;
                            ui.painter().add(lens_shape);
                        } else {
                            ui.painter().rect_filled(
                                pill.rect,
                                18.0,
                                (if dark_lens { track() } else { Color32::WHITE })
                                    .gamma_multiply(pill.alpha),
                            );
                        }
                    }

                    // 第 3 层：静止落稳后的锐利表层中粗体导航文字
                    let resting_alpha = ((1.0 - travel).powi(2) * pill.alpha).clamp(0.0, 1.0);
                    if resting_alpha > 0.01 {
                        for (section, label, rect, _) in &items {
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
                                    active_ink.gamma_multiply(resting_alpha * overlap),
                                );
                            }
                        }
                    }

                    animating = pill.animating;
                });
            });
        animating
    }

    fn draw_footer(&mut self, ctx: &egui::Context, cfg: &Config, shade: f32) {
        let now = ctx.input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        let mut footer_animating = false;
        egui::TopBottomPanel::bottom("workspace_footer")
            .frame(bar_frame(shade, 8))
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
                                    if cfg.clipboard && (self.handle.status.connected()) {
                                        GREEN
                                    } else {
                                        muted()
                                    },
                                );
                                let sharing = if cfg.clipboard && !self.handle.status.connected() {
                                    "剪贴板已开启 · 等待连接"
                                } else if cfg.clipboard {
                                    "剪贴板同步已开启"
                                } else {
                                    "剪贴板同步已关闭"
                                };
                                ui.label(RichText::new(sharing).size(12.5).color(muted()));
                            }
                            // 共享记录已在顶部导航；底栏只在有文件等待确认时给出直达按钮。
                            if pending > 0 && compact_button(ui, "查看并确认").clicked() {
                                self.section = Section::Sharing;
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
                                let keys = format!(
                                    "{} 切换 · {} 锁定",
                                    cfg.switch_shortcut.label(),
                                    cfg.lock_shortcut.label()
                                );
                                // F-1082：熟悉之后（点过「知道了」）底栏只留一个「快捷键」，悬停再看。
                                if cfg.onboarding_done {
                                    ui.label(RichText::new("快捷键").size(12.0).color(muted()))
                                        .on_hover_text(keys);
                                } else {
                                    ui.label(
                                        RichText::new(keys).monospace().size(12.0).color(muted()),
                                    );
                                }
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
            #[cfg(target_os = "macos")]
            self.sync_phone_screen();
            self.settings_notice = Some(("设置已保存".into(), std::time::Instant::now()));
            true
        } else {
            self.form_error = Some("暂时无法更新设置，请重试。".to_owned());
            false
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
        paint_battery_icon(painter, icon_rect, pct, charging, muted(), is_dark(), 0.92);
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

#[cfg(test)]
mod nav_tests {
    use super::*;

    fn names(mac: bool) -> Vec<&'static str> {
        Section::nav_items(mac).map(|(_, name)| name).collect()
    }

    #[test]
    fn 手机屏只在_mac_界面的导航里() {
        let others = ["工作空间", "共享记录", "使用偏好", "关于与诊断"];
        assert_eq!(names(false), others);
        #[cfg(target_os = "macos")]
        assert_eq!(
            names(true),
            ["工作空间", "共享记录", "手机屏", "使用偏好", "关于与诊断"]
        );
    }

    #[test]
    fn 编号跟着导航里的先后() {
        // 选中的白块往哪边滑、页面从哪边进来，都看编号
        let order = Section::nav_items(true).map(|(section, _)| section.nav_index());
        assert!(order.is_sorted());
    }
}
