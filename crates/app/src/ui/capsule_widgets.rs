//! 胶囊通用小部件与手绘图标（从 status_capsule.rs 拆出，F-1072）。

use super::*;

pub(super) fn dark_pill_button(ui: &mut egui::Ui, label: &str, primary: bool) -> bool {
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

pub(super) fn icon_button(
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

pub(super) fn tiny_vector_action(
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

pub(super) fn paint_status_ring(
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

pub(super) fn draw_search_icon(p: &egui::Painter, c: Pos2, col: Color32) {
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

pub(super) fn draw_lock_icon(p: &egui::Painter, c: Pos2, col: Color32, locked: bool) {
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

pub(super) fn draw_gear_icon(p: &egui::Painter, c: Pos2, col: Color32) {
    p.circle_stroke(c, 3.0, Stroke::new(1.4_f32, col));
    for i in 0..6 {
        let a = i as f32 * std::f32::consts::TAU / 6.0;
        let p0 = Pos2::new(c.x + 4.4 * a.cos(), c.y + 4.4 * a.sin());
        let p1 = Pos2::new(c.x + 6.2 * a.cos(), c.y + 6.2 * a.sin());
        p.line_segment([p0, p1], Stroke::new(1.5_f32, col));
    }
}

pub(super) fn draw_plus_icon(p: &egui::Painter, c: Pos2, col: Color32) {
    p.line_segment(
        [Pos2::new(c.x - 4.5, c.y), Pos2::new(c.x + 4.5, c.y)],
        Stroke::new(1.5_f32, col),
    );
    p.line_segment(
        [Pos2::new(c.x, c.y - 4.5), Pos2::new(c.x, c.y + 4.5)],
        Stroke::new(1.5_f32, col),
    );
}

pub(super) fn draw_close_icon(p: &egui::Painter, c: Pos2, col: Color32) {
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

pub(super) fn draw_trash_icon(p: &egui::Painter, c: Pos2, col: Color32) {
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

pub(super) fn draw_star_icon(p: &egui::Painter, c: Pos2, col: Color32, filled: bool) {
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

pub(super) fn draw_device_icon(p: &egui::Painter, c: Pos2, col: Color32) {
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

pub(super) fn draw_file_icon(p: &egui::Painter, c: Pos2, col: Color32) {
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

pub(super) fn extract_url_path<'a>(url: &'a str, domain: &str) -> &'a str {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    rest.strip_prefix(domain).unwrap_or("")
}

pub(super) fn short_relative_time(created_unix_ms: u64) -> String {
    cliphist::relative_time(created_unix_ms)
        .replace(" 分钟前", " 分钟")
        .replace(" 小时前", " 小时")
        .replace(" 天前", " 天")
}

pub(in crate::ui) fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut out: String = text.chars().take(max_chars).collect();
    if text.chars().count() > max_chars {
        out.push('…');
    }
    out
}

/// 为 RGBA8 缩略图叠加抗锯齿圆角遮罩（仅上传纹理时执行一次）。
pub(super) fn round_rgba_corners(src: &[u8], w: u32, h: u32, radius: f32) -> Vec<u8> {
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

/// 收起胶囊上的一个外设电量标记：设备小图标 + 百分比；≤20% 用橙色。
pub(super) fn draw_compact_peripheral(
    ui: &mut egui::Ui,
    kind: PeripheralKind,
    pct: u8,
    alpha: f32,
) {
    let color = if pct <= 20 {
        Color32::from_rgb(0xe6, 0x6c, 0x49)
    } else {
        c_secondary()
    }
    .gamma_multiply(alpha);
    ui.label(
        RichText::new(format!("{pct}%"))
            .monospace()
            .size(10.5)
            .color(color),
    );
    let (rect, _) = ui.allocate_exact_size(Vec2::new(13.0, 13.0), Sense::hover());
    paint_kind_icon(ui.painter(), rect.center(), kind, color);
}

/// 设备类别小图标（约 12 像素）：鼠标、键盘、耳机、手柄、其他（电池）。
pub(super) fn paint_kind_icon(p: &egui::Painter, c: Pos2, kind: PeripheralKind, col: Color32) {
    let stroke = Stroke::new(1.2_f32, col);
    match kind {
        PeripheralKind::Mouse => {
            p.rect_stroke(
                Rect::from_center_size(c, Vec2::new(7.0, 11.0)),
                3.5,
                stroke,
                egui::StrokeKind::Middle,
            );
            p.line_segment([c + Vec2::new(0.0, -4.0), c + Vec2::new(0.0, -1.5)], stroke);
        }
        PeripheralKind::Keyboard => {
            p.rect_stroke(
                Rect::from_center_size(c, Vec2::new(12.0, 8.0)),
                1.5,
                stroke,
                egui::StrokeKind::Middle,
            );
            for dx in [-3.0_f32, 0.0, 3.0] {
                p.circle_filled(c + Vec2::new(dx, -1.2), 0.6, col);
            }
            p.line_segment([c + Vec2::new(-3.0, 1.8), c + Vec2::new(3.0, 1.8)], stroke);
        }
        PeripheralKind::Headphones => {
            let points: Vec<Pos2> = (0..=10)
                .map(|i| {
                    let a = std::f32::consts::PI * (1.0 + i as f32 / 10.0);
                    c + Vec2::new(5.0 * a.cos(), 5.0 * a.sin() + 1.0)
                })
                .collect();
            p.add(egui::Shape::line(points, stroke));
            p.rect_filled(
                Rect::from_center_size(c + Vec2::new(-5.0, 3.0), Vec2::new(2.5, 4.0)),
                1.0,
                col,
            );
            p.rect_filled(
                Rect::from_center_size(c + Vec2::new(5.0, 3.0), Vec2::new(2.5, 4.0)),
                1.0,
                col,
            );
        }
        PeripheralKind::Gamepad => {
            p.rect_stroke(
                Rect::from_center_size(c, Vec2::new(12.0, 7.0)),
                3.5,
                stroke,
                egui::StrokeKind::Middle,
            );
            p.line_segment([c + Vec2::new(-4.5, 0.0), c + Vec2::new(-1.5, 0.0)], stroke);
            p.line_segment(
                [c + Vec2::new(-3.0, -1.5), c + Vec2::new(-3.0, 1.5)],
                stroke,
            );
            p.circle_filled(c + Vec2::new(3.0, 0.0), 0.8, col);
        }
        PeripheralKind::Other => {
            p.rect_stroke(
                Rect::from_center_size(c - Vec2::new(0.8, 0.0), Vec2::new(10.0, 6.0)),
                1.2,
                stroke,
                egui::StrokeKind::Middle,
            );
            p.line_segment([c + Vec2::new(5.2, -1.2), c + Vec2::new(5.2, 1.2)], stroke);
        }
    }
}
