//! 方案 A · Apple 空间控制台视觉系统：冷瓷白底色、纯白发丝线卡片、深石板黑主控件与靛紫/翡翠绿功能点缀。

use egui::{Color32, FontId, RichText, Stroke, Vec2};

pub(super) const INK: Color32 = Color32::from_rgb(20, 21, 25);
pub(super) const MUTED: Color32 = Color32::from_rgb(113, 118, 132);
pub(super) const PURPLE: Color32 = Color32::from_rgb(79, 70, 229);
pub(super) const PURPLE_WASH: Color32 = Color32::from_rgb(238, 242, 255);
pub(super) const PURPLE_BORDER: Color32 = Color32::from_rgb(199, 210, 254);
pub(super) const BORDER: Color32 = Color32::from_rgb(230, 232, 238);
pub(super) const BORDER_SUBTLE: Color32 = Color32::from_rgb(240, 241, 245);
pub(super) const BACKGROUND: Color32 = Color32::from_rgb(245, 246, 248);
pub(super) const SURFACE_SUBTLE: Color32 = Color32::from_rgb(248, 249, 252);
pub(super) const TRACK: Color32 = Color32::from_rgb(241, 242, 246);
pub(super) const PRIMARY: Color32 = Color32::from_rgb(20, 21, 25);
pub(super) const GREEN: Color32 = Color32::from_rgb(22, 163, 74);
pub(super) const ERROR: Color32 = Color32::from_rgb(220, 38, 38);
pub(super) const AMBER: Color32 = Color32::from_rgb(217, 119, 6);

pub(super) fn install(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::light();
    style.visuals.override_text_color = Some(INK);
    style.visuals.panel_fill = BACKGROUND;
    style.visuals.window_fill = Color32::WHITE;
    style.visuals.faint_bg_color = SURFACE_SUBTLE;
    style.visuals.extreme_bg_color = Color32::WHITE;
    style.visuals.selection.bg_fill = PURPLE_WASH;
    style.visuals.selection.stroke = Stroke::new(1.0_f32, PURPLE);
    style.visuals.hyperlink_color = PURPLE;
    for widget in [
        &mut style.visuals.widgets.inactive,
        &mut style.visuals.widgets.noninteractive,
    ] {
        widget.bg_fill = Color32::from_rgb(243, 244, 248);
        widget.weak_bg_fill = Color32::from_rgb(243, 244, 248);
        widget.bg_stroke = Stroke::new(1.0_f32, BORDER);
        widget.fg_stroke = Stroke::new(1.0_f32, INK);
        widget.corner_radius = 10.into();
    }
    for widget in [
        &mut style.visuals.widgets.hovered,
        &mut style.visuals.widgets.active,
    ] {
        widget.bg_fill = PURPLE_WASH;
        widget.weak_bg_fill = PURPLE_WASH;
        widget.bg_stroke = Stroke::new(1.0_f32, PURPLE_BORDER);
        widget.fg_stroke = Stroke::new(1.0_f32, INK);
        widget.corner_radius = 10.into();
    }
    style.spacing.item_spacing = Vec2::new(10.0, 9.0);
    style.spacing.button_padding = Vec2::new(14.0, 8.0);
    style.spacing.interact_size.y = 34.0;
    style.spacing.slider_width = 210.0;
    for (kind, font) in [
        (egui::TextStyle::Heading, medium_font(20.0)),
        (egui::TextStyle::Body, FontId::proportional(14.5)),
        (egui::TextStyle::Button, medium_font(13.5)),
        (egui::TextStyle::Small, FontId::proportional(12.5)),
        (egui::TextStyle::Monospace, FontId::monospace(13.0)),
    ] {
        style.text_styles.insert(kind, font);
    }
    ctx.set_style(style);
}

/// 方案 1 专用中粗体（macOS 为 PingFang SC Medium + SF Pro；Windows 为微软雅黑粗体 + Segoe UI Bold）。
pub(super) fn medium_font(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name("medium".into()))
}

pub(super) fn medium_text(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(medium_font(size)).color(INK)
}

pub(super) fn eyebrow(ui: &mut egui::Ui, value: &str) {
    ui.label(
        RichText::new(value)
            .font(medium_font(10.5))
            .color(PURPLE)
            .extra_letter_spacing(1.2),
    );
}

pub(super) fn primary_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(
            RichText::new(label)
                .font(medium_font(13.5))
                .color(Color32::WHITE),
        )
        .fill(PRIMARY)
        .stroke(Stroke::NONE)
        .corner_radius(20)
        .min_size(Vec2::new(108.0, 36.0)),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(super) fn secondary_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).font(medium_font(13.5)).color(INK))
            .fill(Color32::from_rgb(243, 244, 248))
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(227, 229, 236)))
            .corner_radius(20)
            .min_size(Vec2::new(92.0, 36.0)),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 紧凑次级胶囊按钮（用于卡片标题行与列表行右侧操作）。
pub(super) fn compact_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).font(medium_font(12.5)).color(INK))
            .fill(Color32::WHITE)
            .stroke(Stroke::new(1.0_f32, BORDER))
            .corner_radius(16)
            .min_size(Vec2::new(68.0, 28.0)),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 柔和危险操作胶囊按钮（用于移除配对、忘记全部设备）。
pub(super) fn danger_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).font(medium_font(12.5)).color(ERROR))
            .fill(ERROR.gamma_multiply(0.07))
            .stroke(Stroke::new(1.0_f32, ERROR.gamma_multiply(0.28)))
            .corner_radius(16)
            .min_size(Vec2::new(76.0, 28.0)),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 小号圆角标签药丸（用于状态、方位、数量摘要）。
pub(super) fn tag_pill(ui: &mut egui::Ui, label: &str, fg: Color32, bg: Color32) {
    egui::Frame::new()
        .fill(bg)
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(label).font(medium_font(11.5)).color(fg));
        });
}

fn card_frame(margin: egui::Margin) -> egui::Frame {
    egui::Frame::new()
        .fill(Color32::WHITE)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(16)
        .inner_margin(margin)
        .shadow(egui::epaint::Shadow {
            offset: [0, 2],
            blur: 10,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(15, 23, 42, 10),
        })
}

pub(super) fn card(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    content: impl FnOnce(&mut egui::Ui),
) {
    card_frame(egui::Margin::same(18)).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        if !title.is_empty() {
            ui.label(medium_text(title, 16.0));
        }
        if !subtitle.is_empty() {
            ui.add_space(2.0);
            ui.label(RichText::new(subtitle).size(12.5).color(MUTED));
        }
        if !title.is_empty() || !subtitle.is_empty() {
            ui.add_space(10.0);
        }
        content(ui);
    });
}

/// 无内边距圆角白卡，供顶部带标题栏+下方点阵画布的主角容器使用。
pub(super) fn card_flush(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    card_frame(egui::Margin::ZERO).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        content(ui);
    });
}

/// 浅灰内凹槽（用于 IP 地址复制条、设备清单项、次级信息条）。
pub(super) fn surface_well(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(SURFACE_SUBTLE)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(11)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            content(ui);
        });
}

/// 方案 A 保持清透冷瓷白底面，不铺漂浮色块光斑。
pub(super) fn page_background(_ui: &egui::Ui) {}

pub(super) fn notice(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.08))
        .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.22)))
        .corner_radius(11)
        .inner_margin(egui::Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new(text).small().color(color));
        });
}

/// 方案 A 胶囊开关：与 macOS 系统设置一致的 38×22 圆角滑块开关。
pub(super) fn toggle_switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let desired = Vec2::new(38.0, 22.0);
    let (rect, mut response) = ui.allocate_exact_size(desired, egui::Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *on, "")
    });
    if ui.is_rect_visible(rect) {
        let t = ui.ctx().animate_bool_with_time(response.id, *on, 0.14);
        let enabled = ui.is_enabled();
        let off_fill = Color32::from_rgb(212, 216, 226);
        let on_fill = PURPLE;
        let track_color = Color32::from_rgb(
            (off_fill.r() as f32 + (on_fill.r() as f32 - off_fill.r() as f32) * t).round() as u8,
            (off_fill.g() as f32 + (on_fill.g() as f32 - off_fill.g() as f32) * t).round() as u8,
            (off_fill.b() as f32 + (on_fill.b() as f32 - off_fill.b() as f32) * t).round() as u8,
        );
        let track_fill = if enabled {
            track_color
        } else {
            track_color.gamma_multiply(0.55)
        };
        let radius = rect.height() * 0.5;
        let painter = ui.painter();
        painter.rect_filled(rect, radius, track_fill);
        if response.hovered() && enabled {
            painter.rect_stroke(
                rect,
                radius,
                Stroke::new(1.0_f32, PURPLE_BORDER),
                egui::StrokeKind::Outside,
            );
        }
        let knob_r = radius - 2.5;
        let cx = egui::lerp((rect.left() + radius)..=(rect.right() - radius), t);
        let center = egui::pos2(cx, rect.center().y);
        painter.circle_filled(
            center,
            knob_r,
            if enabled {
                Color32::WHITE
            } else {
                Color32::from_rgb(246, 247, 250)
            },
        );
        painter.circle_stroke(
            center,
            knob_r,
            Stroke::new(0.6_f32, Color32::from_rgba_unmultiplied(15, 23, 42, 28)),
        );
    }
    if ui.is_enabled() {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// 统一设置项行：浅灰圆角槽内顶部标题与右侧开关严格居中，下方整宽说明文字。
pub(super) fn setting_toggle_row(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    value: &mut bool,
) -> bool {
    let mut changed = false;
    surface_well(ui, |ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 24.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.label(medium_text(title, 13.5));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if toggle_switch(ui, value).changed() {
                        changed = true;
                    }
                });
            },
        );
        if !subtitle.is_empty() {
            ui.add_space(3.0);
            ui.label(RichText::new(subtitle).size(12.0).color(MUTED));
        }
    });
    changed
}

/// 6px 纤细圆角进度条（用于文件传输进度）。
pub(super) fn progress_bar_sleek(ui: &mut egui::Ui, fraction: f32) {
    let fraction = fraction.clamp(0.0, 1.0);
    let desired = Vec2::new(ui.available_width(), 6.0);
    let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect_filled(rect, 3.0, TRACK);
        let fill_w = (rect.width() * fraction).max(if fraction > 0.0 { 6.0 } else { 0.0 });
        if fill_w > 0.0 {
            let fill_rect = egui::Rect::from_min_size(rect.min, Vec2::new(fill_w, rect.height()));
            painter.rect_filled(fill_rect, 3.0, PURPLE);
        }
    }
}

/// 胶囊外链按钮（用于关于页项目链接）。
pub(super) fn link_pill(ui: &mut egui::Ui, label: &str, url: &str) {
    let resp = ui
        .add(
            egui::Button::new(
                RichText::new(format!("{label} ↗"))
                    .font(medium_font(12.5))
                    .color(PURPLE),
            )
            .fill(SURFACE_SUBTLE)
            .stroke(Stroke::new(1.0_f32, BORDER))
            .corner_radius(16)
            .min_size(Vec2::new(84.0, 30.0)),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(url);
    if resp.clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
    }
}
