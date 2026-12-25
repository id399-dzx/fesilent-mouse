//! 手机屏界面里那盏灯的画法（F-1103，仅 macOS）：渐变方片、柔和的光晕、电源图标。
//! 都是顶点颜色，不要纹理也不要着色器，换显卡、换上下文都一样。

use egui::{Color32, Mesh, Pos2, Rect, Stroke, Vec2};

pub(super) const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// 填一块圆角方片，每个顶点的颜色由 `color` 定：圆形、斜向的渐变，叠上光晕，都这么画。
pub(super) fn gradient_rect(
    painter: &egui::Painter,
    rect: Rect,
    radius: f32,
    color: impl Fn(Pos2) -> Color32,
) {
    let pixel = 1.0 / painter.ctx().pixels_per_point();
    painter.add(gradient_mesh(rect, radius, pixel, color));
}

/// 从中心到边一圈一圈铺，`color` 只在顶点上问，圈和点都够密，渐变才平。最外面再加一圈一个像素宽的淡出，边就不毛。
fn gradient_mesh(rect: Rect, radius: f32, pixel: f32, color: impl Fn(Pos2) -> Color32) -> Mesh {
    const RINGS: u32 = 14;
    let edge = outline(rect, radius, -pixel / 2.0);
    let fade = outline(rect, radius, pixel / 2.0);
    let count = edge.len() as u32;
    let mut mesh = Mesh::default();
    let center = rect.center();
    mesh.colored_vertex(center, color(center));
    for ring in 1..=RINGS {
        for &point in &edge {
            let at = center + (point - center) * (ring as f32 / RINGS as f32);
            mesh.colored_vertex(at, color(at));
        }
    }
    for &point in &fade {
        mesh.colored_vertex(point, Color32::TRANSPARENT);
    }
    let vertex = |ring: u32, i: u32| 1 + (ring - 1) * count + i % count;
    for i in 0..count {
        mesh.add_triangle(0, vertex(1, i), vertex(1, i + 1));
        for ring in 1..=RINGS {
            let (near, near_next) = (vertex(ring, i), vertex(ring, i + 1));
            let (far, far_next) = (vertex(ring + 1, i), vertex(ring + 1, i + 1));
            mesh.add_triangle(near, far, far_next);
            mesh.add_triangle(near, far_next, near_next);
        }
    }
    mesh
}

/// 圆角方片的一圈点，顺时针；`grow` 是整圈往外扩多少。扩不扩点数都一样，两圈能一一对上。
fn outline(rect: Rect, radius: f32, grow: f32) -> Vec<Pos2> {
    use std::f32::consts::FRAC_PI_2;
    /// 每个圆角、每条直边分成几段
    const ARC: u32 = 12;
    const SIDE: u32 = 6;
    let radius = radius.clamp(0.0, rect.size().min_elem() / 2.0);
    let centers = rect.shrink(radius);
    let corners = [
        centers.right_top(),
        centers.right_bottom(),
        centers.left_bottom(),
        centers.left_top(),
    ];
    let on_arc = |corner: usize, step: u32| {
        let angle = FRAC_PI_2 * (corner as f32 - 1.0 + step as f32 / ARC as f32);
        corners[corner] + Vec2::angled(angle) * (radius + grow)
    };
    let mut points = Vec::with_capacity(4 * (ARC + SIDE) as usize);
    for corner in 0..4 {
        points.extend((0..=ARC).map(|step| on_arc(corner, step)));
        let (from, to) = (on_arc(corner, ARC), on_arc((corner + 1) % 4, 0));
        points.extend((1..SIDE).map(|step| from.lerp(to, step as f32 / SIDE as f32)));
    }
    points
}

/// 几个颜色连着过渡，`t` 从 0 到 1；`stops` 按位置从小到大。
pub(super) fn ramp(stops: &[(f32, Color32)], t: f32) -> Color32 {
    let Some(&(_, first)) = stops.first() else {
        return Color32::TRANSPARENT;
    };
    let mut color = first;
    for pair in stops.windows(2) {
        let [(from, _), (to, next)] = [pair[0], pair[1]];
        if t <= from {
            break;
        }
        let part = ((t - from) / (to - from).max(f32::EPSILON)).min(1.0);
        color = pair[0].1.lerp_to_gamma(next, part);
    }
    color
}

/// 点在斜向渐变上走到了哪里（0 到 1），角度和 CSS 的 `linear-gradient` 一个算法。
pub(super) fn along(rect: Rect, degrees: f32, at: Pos2) -> f32 {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let length = (rect.width() * sin).abs() + (rect.height() * cos).abs();
    (at - rect.center()).dot(Vec2::new(sin, -cos)) / length + 0.5
}

/// 一块方片发出的光在这一点有多亮（0 到 1），`blur` 和 CSS 的 `box-shadow` 一个意思。
pub(super) fn halo(rect: Rect, blur: f32, at: Pos2) -> f32 {
    let spread = blur / 2.0;
    let across =
        |low: f32, high: f32, x: f32| below((x - low) / spread) - below((x - high) / spread);
    across(rect.left(), rect.right(), at.x) * across(rect.top(), rect.bottom(), at.y)
}

/// 标准正态分布里小于 `x` 的部分（Abramowitz & Stegun 7.1.27，误差不到 0.0005）。
fn below(x: f32) -> f32 {
    let z = x.abs() / std::f32::consts::SQRT_2;
    let sum = 1.0 + z * (0.278_393 + z * (0.230_389 + z * (0.000_972 + z * 0.078_108)));
    let tail = 0.5 / sum.powi(4);
    if x < 0.0 { tail } else { 1.0 - tail }
}

/// 电源图标：一竖和一圈缺口朝上的弧，`size` 是整个图标的边长。
pub(super) fn power_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    use std::f32::consts::{FRAC_PI_2, TAU};
    // 照设计稿的 22 格画布：弧的半径 7.5、缺口半宽 4.8，圆心比画布中心低一点，粗 2.2
    let unit = size / 22.0;
    let at = |x: f32, y: f32| center + Vec2::new(x - 11.0, y - 11.0) * unit;
    let gap = (4.8_f32 / 7.5).asin();
    let arc = (0..=40).map(|i| {
        let angle = -FRAC_PI_2 + gap + (TAU - 2.0 * gap) * i as f32 / 40.0;
        at(11.0, 11.163) + Vec2::angled(angle) * 7.5 * unit
    });
    let stroke = Stroke::new(2.2 * unit, color);
    for line in [arc.collect::<Vec<_>>(), vec![at(11.0, 2.5), at(11.0, 10.5)]] {
        for end in [line.first(), line.last()].into_iter().flatten() {
            painter.circle_filled(*end, 1.1 * unit, color);
        }
        painter.add(egui::Shape::line(line, stroke));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RECT: Rect = Rect {
        min: Pos2::new(10.0, 20.0),
        max: Pos2::new(218.0, 224.0),
    };

    /// 到圆角方片（半径 24）边上的距离，里面是负的。
    fn past_edge(at: Pos2) -> f32 {
        let from_corner = (at - RECT.center()).abs() - RECT.size() / 2.0 + Vec2::splat(24.0);
        from_corner.max(Vec2::ZERO).length() + from_corner.max_elem().min(0.0) - 24.0
    }

    /// 所有三角形面积加起来；有缝或有重叠都会对不上。
    fn area(mesh: &Mesh) -> f32 {
        let triangle = |t: &[u32]| {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| mesh.vertices[i as usize].pos);
            ((b - a).x * (c - a).y - (b - a).y * (c - a).x) / 2.0
        };
        mesh.indices.chunks(3).map(triangle).sum()
    }

    #[test]
    fn 渐变方片正好铺满圆角方片_边上淡出() {
        let mesh = gradient_mesh(RECT, 24.0, 1.0, |_| Color32::WHITE);
        // 淡出的一圈里外各半个像素，算进去就是往外扩半个像素的圆角方片
        let (w, h, r) = (RECT.width() + 1.0, RECT.height() + 1.0, 24.5);
        let want = w * h - (4.0 - std::f32::consts::PI) * r * r;
        assert!((area(&mesh) - want).abs() < want * 0.001, "{}", area(&mesh));
        for vertex in &mesh.vertices {
            let past = past_edge(vertex.pos);
            let clear = vertex.color == Color32::TRANSPARENT;
            assert_eq!(past > 0.0, clear, "{:?}", vertex.pos);
            assert!(past < 0.51, "{:?}", vertex.pos);
        }
    }

    #[test]
    fn 渐变方片的颜色照位置来() {
        let half = |p: Pos2| {
            if p.y < RECT.center().y {
                Color32::RED
            } else {
                Color32::BLUE
            }
        };
        let mesh = gradient_mesh(RECT, 24.0, 1.0, half);
        for vertex in mesh.vertices.iter().filter(|v| past_edge(v.pos) < 0.0) {
            assert_eq!(vertex.color, half(vertex.pos), "{:?}", vertex.pos);
        }
        let near = |p: Pos2| p.distance(RECT.center()) < 12.0;
        assert!(
            mesh.vertices.iter().filter(|v| near(v.pos)).count() > 4,
            "中间也要有点，不然颜色只在边上变"
        );
    }

    #[test]
    fn 渐变色在两头停住_中间按比例() {
        let stops = [(0.25, Color32::BLACK), (0.75, Color32::WHITE)];
        assert_eq!(ramp(&stops, 0.0), Color32::BLACK);
        assert_eq!(ramp(&stops, 0.5), Color32::from_gray(128));
        assert_eq!(ramp(&stops, 1.0), Color32::WHITE);
    }

    #[test]
    fn 斜向渐变和网页一个算法() {
        // 180 度从上到下，90 度从左到右
        assert!((along(RECT, 180.0, RECT.center_top())).abs() < 1e-3);
        assert!((along(RECT, 180.0, RECT.center_bottom()) - 1.0).abs() < 1e-3);
        assert!((along(RECT, 90.0, RECT.right_center()) - 1.0).abs() < 1e-3);
        // 斜着时两个对角正好是 0 和 1
        assert!((along(RECT, 135.0, RECT.left_top())).abs() < 1e-3);
        assert!((along(RECT, 135.0, RECT.right_bottom()) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn 光晕里面亮_边上一半_远处没有() {
        let lamp = Rect::from_center_size(Pos2::new(0.0, 0.0), Vec2::new(250.0, 544.0));
        assert!((halo(lamp, 60.0, lamp.center()) - 1.0).abs() < 0.01);
        assert!((halo(lamp, 60.0, lamp.right_center()) - 0.5).abs() < 0.01);
        assert!(halo(lamp, 60.0, lamp.right_center() + Vec2::new(90.0, 0.0)) < 0.01);
        let near = halo(lamp, 60.0, lamp.right_center() + Vec2::new(10.0, 0.0));
        let far = halo(lamp, 60.0, lamp.right_center() + Vec2::new(30.0, 0.0));
        assert!(near > far && far > 0.0);
    }
}
