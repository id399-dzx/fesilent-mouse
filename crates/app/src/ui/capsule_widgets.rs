//! 胶囊通用小部件与手绘图标（从 status_capsule.rs 拆出，F-1072）。

use super::*;

pub(super) fn dark_pill_button(ui: &mut egui::Ui, label: &str, primary: bool) -> bool {
    dark_pill_button_inner(ui, label, primary).clicked()
}

/// 同 [`dark_pill_button`]，返回完整响应（用于加悬停说明）。
pub(super) fn dark_pill_button_response(ui: &mut egui::Ui, label: &str) -> egui::Response {
    dark_pill_button_inner(ui, label, false)
}

fn dark_pill_button_inner(ui: &mut egui::Ui, label: &str, primary: bool) -> egui::Response {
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

/// 收起胶囊左侧的连接状态点（F-1081）：已连接为实心点加柔光，未连接为空心圈。
pub(super) fn paint_status_dot(
    painter: &egui::Painter,
    center: Pos2,
    color: Color32,
    connected: bool,
) {
    if connected {
        painter.circle_filled(center, 7.5, color.gamma_multiply(0.18));
        painter.circle_filled(center, 4.2, color);
    } else {
        painter.circle_stroke(center, 4.2, Stroke::new(1.8_f32, color));
    }
}

pub(in crate::ui) fn draw_search_icon(p: &egui::Painter, c: Pos2, col: Color32) {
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

/// 电量低于等于这个值时，环和数字改用橙色高亮（方案 A：去数字噪音、低电量高亮）。
pub(super) const LOW_BATTERY: u8 = 20;
const RING_GREEN: Color32 = Color32::from_rgb(52, 199, 89);
const RING_ORANGE: Color32 = Color32::from_rgb(245, 148, 48);

/// 电量对应的环颜色：低电量橙色，其余绿色。
pub(super) fn battery_ring_color(pct: u8) -> Color32 {
    if pct <= LOW_BATTERY {
        RING_ORANGE
    } else {
        RING_GREEN
    }
}

/// 环形电量徽章：浅色底环 + 从 12 点顺时针的电量弧 + 中间设备图标。
/// `pct` 为 None 时只画底环；有线连接画一整圈灰环。
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_battery_ring(
    p: &egui::Painter,
    c: Pos2,
    radius: f32,
    width: f32,
    pct: Option<u8>,
    wired: bool,
    kind: PeripheralKind,
    icon_scale: f32,
    alpha: f32,
) {
    let grey = c_muted();
    // 有线连接：一整圈淡蓝环 + 闪电图标（合入 main 版设计，2026-12-17）。
    let wired_col = c_blue().gamma_multiply(0.75);
    let arc_col = match pct {
        Some(v) if !wired => battery_ring_color(v),
        _ if wired => wired_col,
        _ => grey,
    };
    let track_a = if wired { 1.0 } else { 0.22 };
    p.circle_stroke(
        c,
        radius,
        Stroke::new(width, arc_col.gamma_multiply(track_a * alpha)),
    );
    if let Some(v) = pct.filter(|_| !wired) {
        let frac = f32::from(v.min(100)) / 100.0;
        let steps = ((48.0 * frac).ceil() as usize).max(2);
        let pts: Vec<Pos2> = (0..=steps)
            .map(|i| {
                let ang = -std::f32::consts::FRAC_PI_2
                    + frac * std::f32::consts::TAU * i as f32 / steps as f32;
                c + Vec2::new(radius * ang.cos(), radius * ang.sin())
            })
            .collect();
        p.add(egui::Shape::line(
            pts,
            Stroke::new(width, arc_col.gamma_multiply(alpha)),
        ));
    }
    let icon_col = match pct {
        Some(v) if !wired && v <= LOW_BATTERY => RING_ORANGE,
        Some(_) if !wired => c_secondary(),
        _ if wired => wired_col,
        _ => grey,
    };
    if wired {
        paint_wired_bolt_icon(p, c, icon_col.gamma_multiply(alpha), icon_scale);
    } else {
        paint_kind_icon_scaled(p, c, kind, icon_col.gamma_multiply(alpha), icon_scale);
    }
}

/// 有线设备的闪电图标（基准约 12 像素高）。
fn paint_wired_bolt_icon(p: &egui::Painter, c: Pos2, col: Color32, s: f32) {
    let pts: Vec<Pos2> = [
        (1.2, -6.2),
        (-3.4, 0.6),
        (0.2, 0.6),
        (-1.2, 6.2),
        (3.4, -0.6),
        (-0.2, -0.6),
        (1.2, -6.2),
    ]
    .iter()
    .map(|&(x, y)| c + Vec2::new(x, y) * (s * 0.9))
    .collect();
    p.add(egui::Shape::line(pts, Stroke::new(1.4_f32, col)));
}

/// 在指定中心点绘制一个收起胶囊外设环形徽章（横排与竖排胶囊共用）。
pub(super) fn paint_compact_peripheral_at(
    p: &egui::Painter,
    c: Pos2,
    kind: PeripheralKind,
    pct: u8,
    alpha: f32,
) {
    paint_battery_ring(p, c, 9.0, 2.2, Some(pct), false, kind, 0.95, alpha);
    if pct <= LOW_BATTERY {
        let text = pct.to_string();
        let w = if text.len() >= 2 { 13.0 } else { 9.0 };
        let badge = Rect::from_center_size(c + Vec2::new(7.5, 7.0), Vec2::new(w, 9.0));
        p.rect_filled(badge, 3.0, RING_ORANGE.gamma_multiply(alpha));
        p.text(
            badge.center(),
            egui::Align2::CENTER_CENTER,
            text,
            egui::FontId::proportional(7.5),
            Color32::WHITE.gamma_multiply(alpha),
        );
    }
}

/// 收起胶囊上的一个外设：22 像素环形徽章；只有低电量时在右下角挂一个橙色数字角标。
pub(super) fn draw_compact_peripheral(
    ui: &mut egui::Ui,
    kind: PeripheralKind,
    pct: u8,
    alpha: f32,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(COMPACT_RING_SIZE), Sense::hover());
    paint_compact_peripheral_at(ui.painter(), rect.center(), kind, pct, alpha);
}

/// 收起胶囊上每个环形徽章占的边长。
pub(super) const COMPACT_RING_SIZE: f32 = 22.0;

/// 胶囊「屏幕与外设」页的外设电量行（F-1081）：小圆环 + 设备名 + 来源 + 读数，
/// 一行 34 像素，面板里能完整放下 5～6 个外设，不再用大卡片截断。
pub(super) fn draw_peripheral_row(
    ui: &mut egui::Ui,
    width: f32,
    p: &CapsulePeripheral,
    peer_name: Option<&str>,
) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 34.0), Sense::hover());
    let painter = ui.painter();
    let low = !p.wired && p.percent.is_some_and(|v| v <= LOW_BATTERY);
    if low {
        painter.rect_filled(rect, 9.0, RING_ORANGE.gamma_multiply(0.10));
    } else if resp.hovered() {
        painter.rect_filled(rect, 9.0, c_glass_chip(true));
    }
    let alpha = if p.stale { 0.55 } else { 1.0 };
    let ring_c = Pos2::new(rect.left() + 17.0, rect.center().y);
    paint_battery_ring(
        painter,
        ring_c,
        10.5,
        2.2,
        p.percent,
        p.wired,
        kind_of(&p.name),
        0.95,
        alpha,
    );
    let (value, col) = match p.percent {
        _ if p.wired => ("有线".to_string(), c_secondary()),
        Some(v) => (
            format!("{}{v}%", if p.estimated { "约 " } else { "" }),
            if v <= LOW_BATTERY {
                RING_ORANGE
            } else {
                c_primary()
            },
        ),
        None => ("—".to_string(), c_muted()),
    };
    let value_galley = painter.layout_no_wrap(value, medium_font(12.5), col.gamma_multiply(alpha));
    let value_w = value_galley.size().x;
    painter.galley(
        Pos2::new(
            rect.right() - 8.0 - value_w,
            rect.center().y - value_galley.size().y / 2.0,
        ),
        value_galley,
        col,
    );
    let source = match (p.from_peer, peer_name) {
        (true, Some(name)) => truncate_chars(name, 10),
        (true, None) => "另一台".to_string(),
        (false, _) => "本机".to_string(),
    };
    let source = if p.stale {
        format!("{source} · 上次读数")
    } else {
        source
    };
    let text_left = rect.left() + 34.0;
    let name_w = rect.right() - 8.0 - value_w - 10.0 - text_left;
    painter.text(
        Pos2::new(text_left, rect.center().y - 7.0),
        egui::Align2::LEFT_CENTER,
        fit_to_width(painter, &p.name, medium_font(12.0), name_w),
        medium_font(12.0),
        c_primary().gamma_multiply(alpha),
    );
    painter.text(
        Pos2::new(text_left, rect.center().y + 8.0),
        egui::Align2::LEFT_CENTER,
        source,
        egui::FontId::proportional(10.0),
        c_secondary().gamma_multiply(alpha),
    );
    resp.on_hover_text(&p.name);
}

/// 按实际像素宽度截断文字（超出时末尾加「…」）。
pub(super) fn fit_to_width(
    painter: &egui::Painter,
    text: &str,
    font: egui::FontId,
    max_w: f32,
) -> String {
    let width = |s: &str| {
        painter
            .layout_no_wrap(s.to_owned(), font.clone(), Color32::WHITE)
            .size()
            .x
    };
    if width(text) <= max_w {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut n = chars.len();
    while n > 1 {
        n -= 1;
        let head: String = chars[..n].iter().collect();
        let candidate = format!("{}…", head.trim_end());
        if width(&candidate) <= max_w {
            return candidate;
        }
    }
    "…".to_owned()
}

/// 设备类别图标（基准约 12 像素，`s` 为放大倍数；卡片里用 1.45 倍）：鼠标、键盘、耳机、手柄、其他（电池）。
pub(super) fn paint_kind_icon_scaled(
    p: &egui::Painter,
    c: Pos2,
    kind: PeripheralKind,
    col: Color32,
    s: f32,
) {
    let stroke = Stroke::new(1.2_f32 * s.max(1.0), col);
    match kind {
        PeripheralKind::Mouse => {
            p.rect_stroke(
                Rect::from_center_size(c, Vec2::new(7.0 * s, 11.0 * s)),
                3.5 * s,
                stroke,
                egui::StrokeKind::Middle,
            );
            p.line_segment(
                [c + Vec2::new(0.0, -4.0 * s), c + Vec2::new(0.0, -1.5 * s)],
                stroke,
            );
        }
        PeripheralKind::Keyboard => {
            p.rect_stroke(
                Rect::from_center_size(c, Vec2::new(12.0 * s, 8.0 * s)),
                1.5 * s,
                stroke,
                egui::StrokeKind::Middle,
            );
            for dx in [-3.0_f32, 0.0, 3.0] {
                p.circle_filled(c + Vec2::new(dx * s, -1.2 * s), 0.6 * s, col);
            }
            p.line_segment(
                [
                    c + Vec2::new(-3.0 * s, 1.8 * s),
                    c + Vec2::new(3.0 * s, 1.8 * s),
                ],
                stroke,
            );
        }
        PeripheralKind::Headphones => {
            let points: Vec<Pos2> = (0..=10)
                .map(|i| {
                    let a = std::f32::consts::PI * (1.0 + i as f32 / 10.0);
                    c + Vec2::new(5.0 * a.cos(), 5.0 * a.sin() + 1.0) * s
                })
                .collect();
            p.add(egui::Shape::line(points, stroke));
            p.rect_filled(
                Rect::from_center_size(
                    c + Vec2::new(-5.0 * s, 3.0 * s),
                    Vec2::new(2.5 * s, 4.0 * s),
                ),
                1.0 * s,
                col,
            );
            p.rect_filled(
                Rect::from_center_size(
                    c + Vec2::new(5.0 * s, 3.0 * s),
                    Vec2::new(2.5 * s, 4.0 * s),
                ),
                1.0 * s,
                col,
            );
        }
        PeripheralKind::Gamepad => {
            p.rect_stroke(
                Rect::from_center_size(c, Vec2::new(12.0 * s, 7.0 * s)),
                3.5 * s,
                stroke,
                egui::StrokeKind::Middle,
            );
            p.line_segment(
                [c + Vec2::new(-4.5 * s, 0.0), c + Vec2::new(-1.5 * s, 0.0)],
                stroke,
            );
            p.line_segment(
                [
                    c + Vec2::new(-3.0 * s, -1.5 * s),
                    c + Vec2::new(-3.0 * s, 1.5 * s),
                ],
                stroke,
            );
            p.circle_filled(c + Vec2::new(3.0 * s, 0.0), 0.8 * s, col);
        }
        PeripheralKind::Other => {
            p.rect_stroke(
                Rect::from_center_size(c - Vec2::new(0.8 * s, 0.0), Vec2::new(10.0, 6.0 * s)),
                1.2 * s,
                stroke,
                egui::StrokeKind::Middle,
            );
            p.line_segment(
                [
                    c + Vec2::new(5.2 * s, -1.2 * s),
                    c + Vec2::new(5.2 * s, 1.2 * s),
                ],
                stroke,
            );
        }
    }
}
