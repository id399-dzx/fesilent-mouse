//! 方案 A × Liquid Glass 视觉系统：空间柔光极光衬底、半透磨砂白卡与原生 OpenGL 液态折射控件。

use std::ops::RangeInclusive;

use egui::{Color32, FontId, Pos2, RichText, Stroke, Vec2};

use super::liquid_glass::{GlassButtonStyle, context_glass};

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    let pr = ((r as u16 * a as u16 + 127) / 255) as u8;
    let pg = ((g as u16 * a as u16 + 127) / 255) as u8;
    let pb = ((b as u16 * a as u16 + 127) / 255) as u8;
    Color32::from_rgba_premultiplied(pr, pg, pb, a)
}

pub(super) const GREEN: Color32 = Color32::from_rgb(22, 163, 74);
pub(super) const ERROR: Color32 = Color32::from_rgb(220, 38, 38);
pub(super) const AMBER: Color32 = Color32::from_rgb(217, 119, 6);

/// 当前是否处于深色液态玻璃主题（由 `ThemeMode` + 系统外观动态驱动）。
static DARK_MODE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(super) fn set_dark_mode(dark: bool) {
    DARK_MODE.store(dark, std::sync::atomic::Ordering::Relaxed);
}

pub(super) fn is_dark() -> bool {
    DARK_MODE.load(std::sync::atomic::Ordering::Relaxed)
}

pub(super) fn ink() -> Color32 {
    if is_dark() {
        Color32::from_rgb(242, 245, 252)
    } else {
        Color32::from_rgb(18, 21, 31)
    }
}

pub(super) fn muted() -> Color32 {
    if is_dark() {
        Color32::from_rgb(148, 157, 180)
    } else {
        Color32::from_rgb(102, 109, 128)
    }
}

pub(super) fn purple() -> Color32 {
    if is_dark() {
        Color32::from_rgb(138, 146, 255)
    } else {
        Color32::from_rgb(79, 70, 229)
    }
}

pub(super) fn purple_wash() -> Color32 {
    if is_dark() {
        rgba(99, 102, 241, 48)
    } else {
        rgba(236, 240, 255, 236)
    }
}

pub(super) fn purple_border() -> Color32 {
    if is_dark() {
        rgba(138, 146, 255, 110)
    } else {
        Color32::from_rgb(197, 208, 254)
    }
}

pub(super) fn border() -> Color32 {
    if is_dark() {
        rgba(255, 255, 255, 30)
    } else {
        rgba(214, 221, 236, 220)
    }
}

pub(super) fn border_subtle() -> Color32 {
    if is_dark() {
        rgba(255, 255, 255, 22)
    } else {
        rgba(226, 232, 244, 220)
    }
}

pub(super) fn background() -> Color32 {
    if is_dark() {
        Color32::from_rgb(14, 17, 26)
    } else {
        Color32::from_rgb(245, 247, 252)
    }
}

pub(super) fn surface_subtle() -> Color32 {
    if is_dark() {
        rgba(255, 255, 255, 14)
    } else {
        rgba(246, 248, 253, 235)
    }
}

pub(super) fn track() -> Color32 {
    if is_dark() {
        rgba(255, 255, 255, 18)
    } else {
        rgba(229, 234, 246, 215)
    }
}

// 兼容尚未迁移的直接常量引用（浅色默认）。
#[allow(dead_code)]
pub(super) const INK: Color32 = Color32::from_rgb(18, 21, 31);
#[allow(dead_code)]
pub(super) const MUTED: Color32 = Color32::from_rgb(102, 109, 128);
#[allow(dead_code)]
pub(super) const PURPLE: Color32 = Color32::from_rgb(79, 70, 229);
#[allow(dead_code)]
pub(super) const PURPLE_WASH: Color32 = rgba(236, 240, 255, 236);
#[allow(dead_code)]
pub(super) const PURPLE_BORDER: Color32 = Color32::from_rgb(197, 208, 254);
#[allow(dead_code)]
pub(super) const BORDER: Color32 = rgba(214, 221, 236, 220);
#[allow(dead_code)]
pub(super) const BORDER_SUBTLE: Color32 = rgba(226, 232, 244, 220);
#[allow(dead_code)]
pub(super) const BACKGROUND: Color32 = Color32::from_rgb(245, 247, 252);
#[allow(dead_code)]
pub(super) const SURFACE_SUBTLE: Color32 = rgba(246, 248, 253, 235);
#[allow(dead_code)]
pub(super) const TRACK: Color32 = rgba(229, 234, 246, 215);
#[allow(dead_code)]
pub(super) const PRIMARY: Color32 = Color32::from_rgb(16, 19, 28);

/// 窗口背后是否已铺系统原生毛玻璃（macOS `NSVisualEffectView`）。开启后应用背景
/// 只画一层半透明浅色薄雾，让材质与桌面色彩透出；关闭时保持原不透明底色。
static NATIVE_MATERIAL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(super) fn set_native_material(enabled: bool) {
    NATIVE_MATERIAL.store(enabled, std::sync::atomic::Ordering::Relaxed);
}

pub(super) fn native_material() -> bool {
    NATIVE_MATERIAL.load(std::sync::atomic::Ordering::Relaxed)
}

/// 原生材质上的极薄薄雾：浅色压微亮、深色压微暗，桌面色彩与模糊自然透出。
fn material_haze() -> Color32 {
    if is_dark() {
        rgba(12, 15, 24, 56)
    } else {
        rgba(245, 247, 252, 38)
    }
}

/// 卡片统一圆角。
pub(super) const CARD_RADIUS: u8 = 18;

/// 卡片玻璃底色：深色态为通透烟熏液态玻璃，浅色态为晶莹白雾玻璃。
fn card_fill() -> Color32 {
    if is_dark() {
        if native_material() {
            rgba(24, 28, 42, 148)
        } else {
            rgba(24, 28, 42, 232)
        }
    } else if native_material() {
        rgba(255, 255, 255, 150)
    } else {
        rgba(255, 255, 255, 238)
    }
}

/// 顶栏/底栏玻璃底色。
pub(super) fn bar_fill() -> Color32 {
    if is_dark() {
        if native_material() {
            rgba(20, 24, 36, 130)
        } else {
            rgba(20, 24, 36, 228)
        }
    } else if native_material() {
        rgba(255, 255, 255, 96)
    } else {
        rgba(255, 255, 255, 228)
    }
}

/// 空间排列点阵画布底色。
pub(super) fn canvas_fill() -> Color32 {
    if is_dark() {
        if native_material() {
            rgba(16, 20, 32, 92)
        } else {
            rgba(18, 22, 34, 220)
        }
    } else if native_material() {
        rgba(246, 248, 253, 70)
    } else {
        surface_subtle()
    }
}

/// 竖向两色渐变矩形（顶点色插值，无纹理）。
fn vertical_gradient(painter: &egui::Painter, rect: egui::Rect, top: Color32, bottom: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    painter.add(egui::Shape::mesh(mesh));
}

pub(super) fn install(ctx: &egui::Context) {
    let dark = is_dark();
    let mut style = (*ctx.style()).clone();
    style.visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    style.visuals.override_text_color = Some(ink());
    style.visuals.panel_fill = if native_material() {
        Color32::TRANSPARENT
    } else {
        background()
    };
    style.visuals.window_fill = if dark {
        Color32::from_rgb(24, 28, 42)
    } else {
        Color32::WHITE
    };
    style.visuals.faint_bg_color = surface_subtle();
    style.visuals.extreme_bg_color = if dark {
        rgba(14, 17, 26, 220)
    } else {
        Color32::WHITE
    };
    style.visuals.selection.bg_fill = purple_wash();
    style.visuals.selection.stroke = Stroke::new(1.0_f32, purple());
    style.visuals.hyperlink_color = purple();
    let inactive_fill = if dark {
        rgba(255, 255, 255, 16)
    } else {
        Color32::from_rgb(243, 244, 248)
    };
    for widget in [
        &mut style.visuals.widgets.inactive,
        &mut style.visuals.widgets.noninteractive,
    ] {
        widget.bg_fill = inactive_fill;
        widget.weak_bg_fill = inactive_fill;
        widget.bg_stroke = Stroke::new(1.0_f32, border());
        widget.fg_stroke = Stroke::new(1.0_f32, ink());
        widget.corner_radius = 10.into();
    }
    for widget in [
        &mut style.visuals.widgets.hovered,
        &mut style.visuals.widgets.active,
    ] {
        widget.bg_fill = purple_wash();
        widget.weak_bg_fill = purple_wash();
        widget.bg_stroke = Stroke::new(1.0_f32, purple_border());
        widget.fg_stroke = Stroke::new(1.0_f32, ink());
        widget.corner_radius = 10.into();
    }
    style.spacing.item_spacing = if cfg!(windows) {
        Vec2::new(8., 4.)
    } else {
        Vec2::new(10., 9.)
    };
    style.spacing.button_padding = Vec2::new(14.0, 8.0);
    style.spacing.interact_size.y = if cfg!(windows) { 21. } else { 34. };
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
    if cfg!(windows) {
        // Winit may resolve the OS theme on the first frame after style installation.
        let theme = if dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        };
        ctx.set_theme(theme);
        ctx.set_style_of(theme, style);
    } else {
        ctx.set_style(style);
    }
}

/// 方案 1 专用中粗体（macOS 为 PingFang SC Medium + SF Pro；Windows 为微软雅黑粗体 + Segoe UI Bold）。
pub(super) fn medium_font(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name("medium".into()))
}

pub(super) fn medium_text(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(medium_font(size)).color(ink())
}

pub(super) fn eyebrow(ui: &mut egui::Ui, value: &str) {
    ui.label(
        RichText::new(value)
            .font(medium_font(10.5))
            .color(purple())
            .extra_letter_spacing(1.2),
    );
}

pub(super) fn primary_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let id = ui.make_persistent_id(("glass_primary_btn", label));
    let glass = context_glass(ui.ctx());
    let Ok(mut engine) = glass.lock() else {
        return ui.button(label);
    };
    engine.button(
        ui,
        id,
        label,
        GlassButtonStyle::Primary,
        Vec2::new(108.0, 36.0),
        medium_font(13.5),
        Color32::WHITE,
    )
}

/// 翠绿液态玻璃主操作按钮（用于连接设备、重新连接、等待对端接入）。
pub(super) fn success_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let id = ui.make_persistent_id(("glass_success_btn", label));
    let glass = context_glass(ui.ctx());
    let Ok(mut engine) = glass.lock() else {
        return ui.button(label);
    };
    engine.button(
        ui,
        id,
        label,
        GlassButtonStyle::Success,
        Vec2::new(112.0, 37.0),
        medium_font(13.5),
        Color32::WHITE,
    )
}

/// 绯红液态玻璃主操作按钮（用于暂停连接、取消连接）。
pub(super) fn danger_solid_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let id = ui.make_persistent_id(("glass_danger_solid_btn", label));
    let glass = context_glass(ui.ctx());
    let Ok(mut engine) = glass.lock() else {
        return ui.button(label);
    };
    engine.button(
        ui,
        id,
        label,
        GlassButtonStyle::DangerSolid,
        Vec2::new(112.0, 37.0),
        medium_font(13.5),
        Color32::WHITE,
    )
}

pub(super) fn secondary_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let id = ui.make_persistent_id(("glass_secondary_btn", label));
    let glass = context_glass(ui.ctx());
    let Ok(mut engine) = glass.lock() else {
        return ui.button(label);
    };
    engine.button(
        ui,
        id,
        label,
        GlassButtonStyle::Clear,
        Vec2::new(92.0, 36.0),
        medium_font(13.5),
        ink(),
    )
}

/// 紧凑清澈液态玻璃胶囊按钮（用于卡片标题行与列表行右侧操作）。
pub(super) fn compact_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let id = ui.make_persistent_id(("glass_compact_btn", label));
    let glass = context_glass(ui.ctx());
    let Ok(mut engine) = glass.lock() else {
        return ui.button(label);
    };
    engine.button(
        ui,
        id,
        label,
        GlassButtonStyle::CompactClear,
        Vec2::new(72.0, 29.0),
        medium_font(12.5),
        ink(),
    )
}

/// 绯红液态玻璃危险操作胶囊按钮（用于移除配对、忘记全部设备、取消传输）。
pub(super) fn danger_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let id = ui.make_persistent_id(("glass_danger_btn", label));
    let glass = context_glass(ui.ctx());
    let Ok(mut engine) = glass.lock() else {
        return ui.button(label);
    };
    engine.button(
        ui,
        id,
        label,
        GlassButtonStyle::Danger,
        Vec2::new(78.0, 29.0),
        medium_font(12.5),
        ERROR,
    )
}

/// 小号圆角标签药丸（用于状态、方位、数量摘要）。
pub(super) fn tag_pill(ui: &mut egui::Ui, label: &str, fg: Color32, bg: Color32) {
    let fg = if cfg!(windows) && is_dark() && fg == PURPLE {
        purple()
    } else {
        fg
    };
    let bg = if cfg!(windows) && is_dark() && bg == Color32::WHITE {
        track()
    } else {
        bg
    };
    egui::Frame::new()
        .fill(bg)
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(label).font(medium_font(11.5)).color(fg));
        });
}

fn card_frame(margin: egui::Margin) -> egui::Frame {
    let dark = is_dark();
    egui::Frame::new()
        .fill(card_fill())
        .stroke(Stroke::new(
            1.0_f32,
            if dark {
                Color32::from_rgba_unmultiplied(255, 255, 255, 34)
            } else {
                Color32::from_rgba_unmultiplied(255, 255, 255, 250)
            },
        ))
        .corner_radius(CARD_RADIUS)
        .inner_margin(margin)
        .shadow(egui::epaint::Shadow {
            offset: [0, 4],
            blur: 16,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(
                if dark { 0 } else { 15 },
                if dark { 0 } else { 23 },
                if dark { 0 } else { 42 },
                if dark { 52 } else { 11 },
            ),
        })
}

/// 卡片之间的统一间距（行内列间距与上下间距一致）。
pub(super) const CARD_GAP: f32 = 12.0;

/// 并排一行中给本列第一张卡片的「撑高」指令：卡片按 `target` 总高度撑满，
/// 并把自身自然高度报到 `report`，供下一帧取一行中的最大值。
#[derive(Clone, Copy)]
struct FillSlot {
    target: f32,
    report: egui::Id,
}

fn fill_slot_id() -> egui::Id {
    egui::Id::new("fesilent_card_fill_slot")
}

/// 显示卡片外框；若本列有撑高指令，由第一张卡片消费（嵌套卡片不受影响）。
fn show_card_frame(
    ui: &mut egui::Ui,
    frame: egui::Frame,
    content: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let slot = ui.ctx().data_mut(|data| {
        let slot = data.get_temp::<FillSlot>(fill_slot_id());
        data.remove::<FillSlot>(fill_slot_id());
        slot
    });
    let chrome = frame.total_margin().sum().y;
    frame
        .show(ui, |ui| {
            let top = ui.cursor().top();
            if let Some(slot) = slot {
                ui.set_min_height((slot.target - chrome).max(0.0));
            }
            content(ui);
            if let Some(slot) = slot {
                let spacing = ui.spacing().item_spacing.y;
                let natural = (ui.cursor().top() - top - spacing).max(0.0) + chrome;
                ui.ctx()
                    .data_mut(|data| data.insert_temp(slot.report, natural));
            }
        })
        .response
}

/// 一行并排的卡片：宽度够时按 `weights` 分列、各列卡片等高（取自然高度最大值，
/// 内容顶部对齐）；任一列窄于 `min_col` 时改为上下堆叠。`column(ui, i)` 绘制第 i 列。
pub(super) fn bento_row(
    ui: &mut egui::Ui,
    id_salt: &str,
    weights: &[f32],
    min_col: f32,
    mut column: impl FnMut(&mut egui::Ui, usize),
) {
    let n = weights.len();
    if n == 0 {
        return;
    }
    let width = ui.available_width();
    let total: f32 = weights.iter().sum();
    let usable = width - CARD_GAP * (n - 1) as f32;
    let fits = n > 1
        && weights
            .iter()
            .all(|w| usable * w / total.max(f32::EPSILON) >= min_col);
    if !fits {
        for i in 0..n {
            if i > 0 {
                ui.add_space(CARD_GAP);
            }
            column(ui, i);
        }
        return;
    }
    let id = ui.make_persistent_id(("bento_row", id_salt));
    let target = ui
        .ctx()
        .data(|data| data.get_temp::<f32>(id))
        .unwrap_or(0.0);
    let mut naturals = vec![0.0_f32; n];
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = CARD_GAP;
        for (i, weight) in weights.iter().enumerate() {
            let col_w = usable * weight / total;
            let report = id.with(i);
            ui.ctx().data_mut(|data| data.remove::<f32>(report));
            let rect = ui
                .vertical(|ui| {
                    ui.set_width(col_w);
                    if target > 0.0 {
                        ui.ctx().data_mut(|data| {
                            data.insert_temp(fill_slot_id(), FillSlot { target, report })
                        });
                    }
                    column(ui, i);
                    // 本列没有卡片消费撑高指令时丢弃，避免串到后面的卡片。
                    ui.ctx()
                        .data_mut(|data| data.remove::<FillSlot>(fill_slot_id()));
                })
                .response
                .rect;
            naturals[i] = ui
                .ctx()
                .data(|data| data.get_temp::<f32>(report))
                .unwrap_or(rect.height());
        }
    });
    let next = naturals.iter().copied().fold(0.0_f32, f32::max);
    if (next - target).abs() > 0.5 {
        ui.ctx().data_mut(|data| data.insert_temp(id, next));
        ui.ctx().request_repaint();
    }
}

pub(super) fn card(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    content: impl FnOnce(&mut egui::Ui),
) {
    let resp = show_card_frame(ui, card_frame(egui::Margin::same(18)), |ui| {
        ui.set_min_width(ui.available_width());
        if !title.is_empty() {
            ui.label(medium_text(title, 16.0));
        }
        if !subtitle.is_empty() {
            ui.add_space(2.0);
            ui.label(RichText::new(subtitle).size(12.5).color(muted()));
        }
        if !title.is_empty() || !subtitle.is_empty() {
            ui.add_space(10.0);
        }
        content(ui);
    });
    // 外层微发丝玻璃轮廓，与内层高光白边形成双层玻璃切面感
    let outer_col = if is_dark() {
        Color32::from_rgba_unmultiplied(0, 0, 0, 95)
    } else {
        Color32::from_rgba_unmultiplied(195, 203, 224, 155)
    };
    ui.painter().rect_stroke(
        resp.rect,
        CARD_RADIUS,
        Stroke::new(0.8_f32, outer_col),
        egui::StrokeKind::Outside,
    );
}

/// 无内边距半透玻璃白卡，供顶部带标题栏+下方点阵画布的主角容器使用。
pub(super) fn card_flush(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    let resp = show_card_frame(ui, card_frame(egui::Margin::ZERO), |ui| {
        ui.set_min_width(ui.available_width());
        content(ui);
    });
    let outer_col = if is_dark() {
        Color32::from_rgba_unmultiplied(0, 0, 0, 95)
    } else {
        Color32::from_rgba_unmultiplied(195, 203, 224, 155)
    };
    ui.painter().rect_stroke(
        resp.rect,
        CARD_RADIUS,
        Stroke::new(0.8_f32, outer_col),
        egui::StrokeKind::Outside,
    );
}

/// 半透玻璃内凹槽（用于 IP 地址复制条、设备清单项、设置开关行）。
pub(super) fn surface_well(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(surface_subtle())
        .stroke(Stroke::new(1.0_f32, border_subtle()))
        .corner_radius(12)
        .inner_margin(egui::Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            content(ui);
        });
}

/// 绘制低饱和空间柔光极光底纹与微点阵，为清澈液态玻璃 (`clear glass`) 提供可折射的光影梯度与微几何参照。
pub(super) fn paint_window_backdrop(ctx: &egui::Context) {
    let screen = ctx.screen_rect();
    if !screen.is_positive() {
        return;
    }
    let painter = ctx.layer_painter(egui::LayerId::background());
    let native = native_material();
    let dark = is_dark();
    painter.rect_filled(
        screen,
        0.0,
        if native {
            material_haze()
        } else {
            background()
        },
    );

    let draw_orb = |center: Pos2, max_r: f32, rgb: [u8; 3], peak_alpha: f32| {
        let rings = 10;
        for i in 0..rings {
            let t = i as f32 / rings as f32;
            let r = max_r * (1.0 - t * 0.82);
            let a = (peak_alpha * (1.0 / rings as f32) * (1.4 - t * 0.6))
                .round()
                .clamp(1.0, 255.0) as u8;
            painter.circle_filled(
                center,
                r,
                Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], a),
            );
        }
    };

    // 原生材质下光晕减半，只作液态玻璃里的淡彩折射，不遮住透出的桌面。
    let orb_gain = if native { 0.5 } else { 1.0 };
    let w = screen.width();
    let h = screen.height();
    draw_orb(
        screen.min + Vec2::new(w * 0.16, h * 0.14),
        w.max(h) * 0.44,
        [99, 102, 241],
        20.0 * orb_gain,
    );
    draw_orb(
        screen.min + Vec2::new(w * 0.84, h * 0.18),
        w.max(h) * 0.40,
        [56, 189, 248],
        18.0 * orb_gain,
    );
    draw_orb(
        screen.min + Vec2::new(w * 0.62, h * 0.86),
        w.max(h) * 0.42,
        [168, 85, 247],
        13.0 * orb_gain,
    );

    if native {
        // 液态玻璃高光：顶部一层柔白镜面光由上向下淡出，底部轻微压暗形成厚度，
        // 顶缘 1pt 亮边模拟玻璃切面反光。
        let sheen = egui::Rect::from_min_max(
            screen.min,
            Pos2::new(screen.right(), screen.top() + h * 0.38),
        );
        vertical_gradient(
            &painter,
            sheen,
            rgba(255, 255, 255, 70),
            rgba(255, 255, 255, 0),
        );
        let base = egui::Rect::from_min_max(
            Pos2::new(screen.left(), screen.bottom() - h * 0.30),
            screen.max,
        );
        vertical_gradient(&painter, base, rgba(40, 48, 80, 0), rgba(40, 48, 80, 16));
        painter.hline(
            screen.x_range(),
            screen.top() + 0.5,
            Stroke::new(1.0_f32, rgba(255, 255, 255, 150)),
        );
    }

    // 细腻建筑感微点阵（间距 26pt），让滑动透镜经过时产生肉眼可见的光学放大与边缘折射弯曲
    let step = 26.0;
    let dot_col = if dark {
        Color32::from_rgba_unmultiplied(200, 212, 255, 16)
    } else {
        Color32::from_rgba_unmultiplied(112, 124, 162, 17)
    };
    let mut y = (screen.top() / step).ceil() * step;
    while y < screen.bottom() {
        let mut x = (screen.left() / step).ceil() * step;
        while x < screen.right() {
            painter.circle_filled(Pos2::new(x, y), 1.0, dot_col);
            x += step;
        }
        y += step;
    }
}

pub(super) fn page_background(_ui: &egui::Ui) {}

pub(super) fn notice(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.09))
        .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.24)))
        .corner_radius(12)
        .inner_margin(egui::Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new(text).small().color(color));
        });
}

/// 液态玻璃胶囊开关 (`Switch.tsx`)：跨越轨道或拖拽时滑块膨胀为清澈高折射水滴透镜。
pub(super) fn toggle_switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let id = ui.next_auto_id();
    let glass = context_glass(ui.ctx());
    let Ok(mut engine) = glass.lock() else {
        return ui.checkbox(on, "");
    };
    engine.switch(ui, id, on)
}

/// 统一设置项行：半透玻璃槽内顶部标题与右侧液态玻璃开关严格居中，下方整宽说明文字。
pub(super) fn setting_toggle_row(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    value: &mut bool,
) -> bool {
    let mut changed = false;
    surface_well(ui, |ui| {
        ui.push_id(title, |ui| {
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
                ui.label(RichText::new(subtitle).size(12.0).color(muted()));
            }
        });
    });
    changed
}

/// 液态玻璃范围滑块 (`RangeSlider.tsx`)：按住拖动时白瓷胶囊滑块膨胀为清澈折射放大镜。
pub(super) fn glass_slider(
    ui: &mut egui::Ui,
    id_salt: &str,
    value: &mut f64,
    range: RangeInclusive<f64>,
    step: Option<f64>,
) -> egui::Response {
    let id = ui.make_persistent_id(("glass_range_slider", id_salt));
    let width = ui.available_width();
    let glass = context_glass(ui.ctx());
    let Ok(mut engine) = glass.lock() else {
        return ui.add(egui::Slider::new(value, range));
    };
    engine.slider(ui, id, value, range, step, width)
}

/// 6px 纤细圆角进度条（用于文件传输进度）。
pub(super) fn progress_bar_sleek(ui: &mut egui::Ui, fraction: f32) {
    let fraction = fraction.clamp(0.0, 1.0);
    let desired = Vec2::new(ui.available_width(), 6.0);
    let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect_filled(rect, 3.0, track());
        let fill_w = (rect.width() * fraction).max(if fraction > 0.0 { 6.0 } else { 0.0 });
        if fill_w > 0.0 {
            let fill_rect = egui::Rect::from_min_size(rect.min, Vec2::new(fill_w, rect.height()));
            painter.rect_filled(fill_rect, 3.0, purple());
        }
    }
}

/// 矢量绘制电池图标（macOS Control Center 风格圆角胶囊 + 正极凸点 + 比例电量条 + 充电闪电）。
pub(super) fn paint_battery_icon(
    painter: &egui::Painter,
    rect: egui::Rect,
    percent: u8,
    charging: bool,
    outline: Color32,
    alpha: f32,
) {
    let pct = percent.min(100);
    let nub_w = 1.8_f32;
    let body = egui::Rect::from_min_max(
        rect.min,
        Pos2::new(
            (rect.right() - nub_w - 0.8).max(rect.left() + 6.0),
            rect.bottom(),
        ),
    );
    let radius = (body.height() * 0.28).clamp(2.0, 3.2);
    painter.rect_stroke(
        body,
        radius,
        Stroke::new(1.0_f32, outline.gamma_multiply(alpha)),
        egui::StrokeKind::Inside,
    );
    // 右侧正极小凸点
    let nub_h = (body.height() * 0.42).clamp(3.2, 5.2);
    let nub = egui::Rect::from_center_size(
        Pos2::new(body.right() + 1.3, body.center().y),
        Vec2::new(nub_w, nub_h),
    );
    painter.rect_filled(nub, 0.9, outline.gamma_multiply(0.82 * alpha));

    // 按电量与充电状态着色：充电=翠绿、低电≤15%=红、偏低≤25%=琥珀、正常=自适应绿
    let fill_col = if charging {
        Color32::from_rgb(34, 197, 94)
    } else if pct <= 15 {
        ERROR
    } else if pct <= 25 {
        AMBER
    } else if is_dark() {
        Color32::from_rgb(52, 211, 114)
    } else {
        GREEN
    };

    let inner = body.shrink(1.8);
    if pct > 0 && inner.width() > 1.0 && inner.height() > 1.0 {
        let fill_w = (inner.width() * (f32::from(pct) / 100.0)).max(2.0);
        let fill_rect = egui::Rect::from_min_size(inner.min, Vec2::new(fill_w, inner.height()));
        painter.rect_filled(
            fill_rect,
            (radius - 1.2).max(1.0),
            fill_col.gamma_multiply(alpha),
        );
    }

    // 充电中：在电池内部居中绘制微缩闪电折线
    if charging {
        let c = body.center();
        let bolt = [
            Pos2::new(c.x + 1.1, c.y - 3.1),
            Pos2::new(c.x - 1.4, c.y + 0.3),
            Pos2::new(c.x + 0.2, c.y + 0.3),
            Pos2::new(c.x - 1.1, c.y + 3.1),
        ];
        painter.line_segment(
            [bolt[0], bolt[1]],
            Stroke::new(1.3_f32, Color32::WHITE.gamma_multiply(alpha)),
        );
        painter.line_segment(
            [bolt[1], bolt[2]],
            Stroke::new(1.1_f32, Color32::WHITE.gamma_multiply(alpha)),
        );
        painter.line_segment(
            [bolt[2], bolt[3]],
            Stroke::new(1.3_f32, Color32::WHITE.gamma_multiply(alpha)),
        );
    }
}

/// 行内电量微徽章（矢量电池图标 + 等宽百分比，带悬停状态说明）。
pub(super) fn battery_inline_pill(ui: &mut egui::Ui, percent: u8, charging: bool) {
    let pct = percent.min(100);
    let tip = if charging {
        format!("充电中 · {pct}%")
    } else {
        format!("剩余电量 {pct}%")
    };
    let text_col = if charging {
        if is_dark() {
            Color32::from_rgb(74, 222, 128)
        } else {
            GREEN
        }
    } else if pct <= 15 {
        ERROR
    } else if pct <= 25 {
        AMBER
    } else {
        muted()
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let (icon_rect, icon_resp) =
            ui.allocate_exact_size(Vec2::new(20.0, 10.5), egui::Sense::hover());
        paint_battery_icon(
            ui.painter(),
            icon_rect,
            pct,
            charging,
            muted().gamma_multiply(0.9),
            1.0,
        );
        let lbl_resp = ui.label(
            RichText::new(format!("{pct}%"))
                .monospace()
                .size(11.5)
                .color(text_col),
        );
        let _ = icon_resp.on_hover_text(&tip);
        let _ = lbl_resp.on_hover_text(tip);
    });
}

/// 清澈液态玻璃外链胶囊按钮（用于关于页项目链接）。
pub(super) fn link_pill(ui: &mut egui::Ui, label: &str, url: &str) {
    let id = ui.make_persistent_id(("glass_link_pill", label));
    let text = format!("{label} ↗");
    let resp = {
        let glass = context_glass(ui.ctx());
        if let Ok(mut engine) = glass.lock() {
            engine.button(
                ui,
                id,
                &text,
                GlassButtonStyle::Link,
                Vec2::new(88.0, 31.0),
                medium_font(12.5),
                PURPLE,
            )
        } else {
            ui.button(text)
        }
    }
    .on_hover_text(url);
    if resp.clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
    }
}
