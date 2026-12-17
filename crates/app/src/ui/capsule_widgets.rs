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

/// 方案 A：外设电量环形进度色（>20% 翡翠绿，≤20% 琥珀橙，≤10% 警示红）。
pub(super) fn battery_ring_color(pct: u8) -> Color32 {
    if pct <= 10 {
        Color32::from_rgb(0xEF, 0x44, 0x44)
    } else if pct <= 20 {
        Color32::from_rgb(0xF5, 0x9E, 0x0B)
    } else {
        Color32::from_rgb(0x22, 0xC5, 0x5E)
    }
}

/// 绘制平滑圆头弧线电量环（从 12 点方向顺时针），低电量可带柔和外光晕。
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_battery_ring(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    stroke_w: f32,
    progress: f32,
    color: Color32,
    track: Color32,
    glow: bool,
) {
    if glow {
        painter.circle_stroke(
            center,
            radius,
            Stroke::new(stroke_w + 3.2, color.gamma_multiply(0.22)),
        );
    }
    painter.circle_stroke(center, radius, Stroke::new(stroke_w, track));
    let frac_total = progress.clamp(0.0, 1.0);
    if frac_total <= 0.005 {
        return;
    }
    let steps = 36usize;
    let end = ((frac_total * steps as f32).round() as usize).max(1);
    let mut pts = Vec::with_capacity(end + 1);
    for i in 0..=end {
        let angle =
            -std::f32::consts::FRAC_PI_2 + (i as f32 / steps as f32) * std::f32::consts::TAU;
        pts.push(Pos2::new(
            center.x + radius * angle.cos(),
            center.y + radius * angle.sin(),
        ));
    }
    if pts.len() >= 2 {
        painter.add(egui::Shape::line(pts.clone(), Stroke::new(stroke_w, color)));
        let cap_r = stroke_w * 0.48;
        if let Some(&first) = pts.first() {
            painter.circle_filled(first, cap_r, color);
        }
        if let Some(&last) = pts.last() {
            painter.circle_filled(last, cap_r, color);
        }
    }
}

/// 方案 A：收起胶囊上的极简环形电量微章。
///
/// - 电量健康（>20%）：仅 18px 细圆环包裹居中设备图标，去数字噪音，悬停显示完整名称与电量。
/// - 低电量（≤20%）：亮起琥珀/红光晕圆环并在右侧附精简数字角标，无需展开即可察觉。
pub(super) fn draw_compact_peripheral(
    ui: &mut egui::Ui,
    kind: PeripheralKind,
    pct: u8,
    name: &str,
    alpha: f32,
) {
    let low = pct <= 20;
    let ring_col = battery_ring_color(pct).gamma_multiply(alpha);
    let track_col = c_hairline().gamma_multiply(alpha);
    let icon_col = if low {
        ring_col
    } else {
        c_primary().gamma_multiply(0.86 * alpha)
    };

    // 右到左布局中，先放低电量数字徽章（显示在圆环右侧），再放圆环本身。
    if low {
        let badge_fill = ring_col.gamma_multiply(0.16);
        egui::Frame::new()
            .fill(badge_fill)
            .stroke(Stroke::new(0.8_f32, ring_col.gamma_multiply(0.45)))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(4, 1))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(format!("{pct}"))
                        .monospace()
                        .size(9.8)
                        .color(ring_col),
                );
            });
    }

    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
    paint_battery_ring(
        ui.painter(),
        rect.center(),
        7.6,
        1.8,
        f32::from(pct) / 100.0,
        ring_col,
        track_col,
        low,
    );
    paint_kind_icon_scaled(ui.painter(), rect.center(), kind, 0.56, icon_col);
    resp.on_hover_text(format!("{name} · {pct}%"));
}

/// 方案 A：展开态 2×2 网格中的单张外设环形电量微卡（仿 Apple 电池小组件）。
pub(super) fn draw_peripheral_ring_tile(ui: &mut egui::Ui, p: &CapsulePeripheral, width: f32) {
    let kind = kind_of(&p.name);
    let low = p.percent.is_some_and(|pct| pct <= 20);
    let ring_col = match (p.percent, p.wired) {
        (Some(pct), _) => battery_ring_color(pct),
        (None, true) => c_blue().gamma_multiply(0.75),
        (None, false) => c_muted().gamma_multiply(0.55),
    };
    let fill = if low {
        ring_col.gamma_multiply(0.08)
    } else {
        c_glass_chip(false)
    };
    let border = if low {
        ring_col.gamma_multiply(0.45)
    } else {
        c_hairline()
    };
    let source = match (p.from_peer, p.stale) {
        (false, false) => "本机",
        (true, false) => "对端",
        (false, true) => "旧值",
        (true, true) => "对端·旧",
    };

    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(12)
        .inner_margin(egui::Margin::symmetric(8, 8))
        .show(ui, |ui| {
            ui.set_width((width - 18.0).max(72.0));
            ui.vertical_centered(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                // 顶行极轻来源角标，右对齐不抢主视觉
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(source).size(9.2).color(if p.stale {
                            c_muted()
                        } else {
                            c_blue().gamma_multiply(0.85)
                        }));
                    });
                });

                // 中央 38px 环形电量仪表 + 居中矢量设备图标
                let (ring_rect, ring_resp) =
                    ui.allocate_exact_size(Vec2::splat(38.0), Sense::hover());
                let progress = match (p.percent, p.wired) {
                    (Some(pct), _) => f32::from(pct) / 100.0,
                    (None, true) => 1.0,
                    (None, false) => 0.0,
                };
                paint_battery_ring(
                    ui.painter(),
                    ring_rect.center(),
                    16.5,
                    3.0,
                    progress,
                    ring_col,
                    c_hairline(),
                    low,
                );
                let icon_col = if low {
                    ring_col
                } else {
                    c_primary().gamma_multiply(0.9)
                };
                if p.wired && p.percent.is_none() {
                    paint_wired_bolt_icon(ui.painter(), ring_rect.center(), icon_col);
                } else {
                    paint_kind_icon_scaled(ui.painter(), ring_rect.center(), kind, 1.15, icon_col);
                }
                let tip = match (p.percent, p.wired) {
                    (Some(pct), _) if p.estimated => {
                        format!("{} · 约 {}%（{}）", p.name, pct, source)
                    }
                    (Some(pct), _) => format!("{} · {}%（{}）", p.name, pct, source),
                    (None, true) => format!("{} · 有线连接（{}）", p.name, source),
                    (None, false) => format!("{} · 电量未知（{}）", p.name, source),
                };
                ring_resp.on_hover_text(tip);

                // 设备名
                let name_resp = ui.add(
                    egui::Label::new(
                        RichText::new(truncate_chars(&p.name, 11))
                            .font(medium_font(11.4))
                            .color(c_primary()),
                    )
                    .truncate(),
                );
                name_resp.on_hover_text(&p.name);

                // 电量读数
                let (val_text, val_col) = match (p.percent, p.wired) {
                    (Some(pct), _) if p.estimated => (
                        format!("约 {pct}%"),
                        if low { ring_col } else { c_secondary() },
                    ),
                    (Some(pct), _) => (format!("{pct}%"), if low { ring_col } else { c_primary() }),
                    (None, true) => ("有线".to_string(), c_muted()),
                    (None, false) => ("未知".to_string(), c_muted()),
                };
                ui.label(
                    RichText::new(val_text)
                        .monospace()
                        .size(12.2)
                        .color(val_col),
                );
            });
        });
}

fn paint_wired_bolt_icon(p: &egui::Painter, c: Pos2, col: Color32) {
    let pts = vec![
        c + Vec2::new(1.2, -6.2),
        c + Vec2::new(-3.4, 0.6),
        c + Vec2::new(0.2, 0.6),
        c + Vec2::new(-1.2, 6.2),
        c + Vec2::new(3.4, -0.6),
        c + Vec2::new(-0.2, -0.6),
        c + Vec2::new(1.2, -6.2),
    ];
    p.add(egui::Shape::line(pts, Stroke::new(1.4_f32, col)));
}

/// 按缩放系数绘制设备类别图标（兼容 18px 收起微章与 38px 展开卡片）。
pub(super) fn paint_kind_icon_scaled(
    p: &egui::Painter,
    c: Pos2,
    kind: PeripheralKind,
    s: f32,
    col: Color32,
) {
    let stroke = Stroke::new((1.2_f32 * s).clamp(1.0, 1.8), col);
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
                p.circle_filled(c + Vec2::new(dx * s, -1.2 * s), (0.65 * s).max(0.55), col);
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
                    c + Vec2::new(5.0 * s * a.cos(), 5.0 * s * a.sin() + 1.0 * s)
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
            p.circle_filled(c + Vec2::new(3.0 * s, 0.0), (0.8 * s).max(0.6), col);
        }
        PeripheralKind::Other => {
            p.rect_stroke(
                Rect::from_center_size(c - Vec2::new(0.8 * s, 0.0), Vec2::new(10.0 * s, 6.0 * s)),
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
