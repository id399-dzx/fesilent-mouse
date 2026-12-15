//! 按显示器物理尺寸（毫米）换算穿屏入口（F-1067，设计稿
//! docs/superpowers/specs/2026-12-13-physical-cursor-alignment-design.md §7）。
//!
//! 光标从本端某个物理高度离开，就从对端同一物理高度进入。两端沿相邻边默认居中对齐；
//! 用户设过非零布局偏移时按本端离开显示器的密度把偏移换成毫米作基准。落在对端边缘
//! 之外贴到最近端点进入。任何所需信息缺失返回 None，调用方退回原有比例换算。

use ms_platform::Rect;
use ms_proto::Edge;

use crate::layout::Point;

/// 一块显示器：像素矩形（与本端虚拟屏同一坐标系）与毫米尺寸（≤ 0 表示未知）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Monitor {
    pub rect: Rect,
    pub width_mm: f64,
    pub height_mm: f64,
}

/// 对齐位置最小 / 最大值：允许两块屏只部分重叠（如笔记本放得比显示器底边还低）。
pub const ALIGN_MIN: f64 = -0.5;
pub const ALIGN_MAX: f64 = 1.5;

/// 对齐位置夹到 [ALIGN_MIN, ALIGN_MAX]，非数值回到居中。
pub fn normalize_align(align: f64) -> f64 {
    if align.is_finite() {
        align.clamp(ALIGN_MIN, ALIGN_MAX)
    } else {
        0.5
    }
}

/// 对端起点在本端沿边毫米坐标里的位置（对齐位置 → 毫米）。
pub fn peer_start_mm(own_len: f64, peer_len: f64, align: f64) -> f64 {
    (own_len - peer_len) * normalize_align(align)
}

/// [`peer_start_mm`] 的逆运算：空间排列里拖出的毫米起点 → 对齐位置。两端等长时无从换算，回到居中。
pub fn align_for_peer_start(own_len: f64, peer_len: f64, peer_start: f64) -> f64 {
    let span = own_len - peer_len;
    if span.abs() < 1e-9 || !peer_start.is_finite() {
        return 0.5;
    }
    normalize_align(peer_start / span)
}

/// 相邻边上显示器的沿边总毫米与第一块的垂直边毫米（空间排列按比例画用）；尺寸不全时 None。
pub fn edge_extent(monitors: &[Monitor], rect: &Rect, side: Edge) -> Option<(f64, f64)> {
    let along: f64 = edge_segments(monitors, rect, side)?
        .iter()
        .map(|s| s.len_mm)
        .sum();
    let first = first_on_edge(monitors, rect, side)?;
    let across = if along_vertical(side) {
        first.width_mm
    } else {
        first.height_mm
    };
    Some((along, across))
}

/// 参考线所在点：相邻边第一块显示器的沿边中点，坐标贴在虚拟屏该边上；尺寸不全时 None。
pub fn guide_point(monitors: &[Monitor], rect: &Rect, side: Edge) -> Option<Point> {
    edge_segments(monitors, rect, side)?;
    let first = first_on_edge(monitors, rect, side)?;
    Some(match side {
        Edge::Left => Point {
            x: rect.x,
            y: first.rect.y + first.rect.h / 2.0,
        },
        Edge::Right => Point {
            x: rect.x + rect.w,
            y: first.rect.y + first.rect.h / 2.0,
        },
        Edge::Top => Point {
            x: first.rect.x + first.rect.w / 2.0,
            y: rect.y,
        },
        Edge::Bottom => Point {
            x: first.rect.x + first.rect.w / 2.0,
            y: rect.y + rect.h,
        },
    })
}

fn first_on_edge<'a>(monitors: &'a [Monitor], rect: &Rect, side: Edge) -> Option<&'a Monitor> {
    touching(monitors, rect, side)
        .into_iter()
        .min_by(|a, b| along_start(a, side).total_cmp(&along_start(b, side)))
}

/// 尺寸是否可信：宽高都在 100–2000 mm，且毫米宽高比与像素宽高比相差不超过 15%。
pub fn plausible_mm(width_px: f64, height_px: f64, width_mm: f64, height_mm: f64) -> bool {
    let in_range = |mm: f64| (MIN_MM..=MAX_MM).contains(&mm);
    if !in_range(width_mm) || !in_range(height_mm) || width_px <= 0.0 || height_px <= 0.0 {
        return false;
    }
    let skew = (width_mm / height_mm) / (width_px / height_px);
    skew.is_finite() && (skew - 1.0).abs() <= MAX_ASPECT_SKEW
}

const MIN_MM: f64 = 100.0;
const MAX_MM: f64 = 2000.0;
const MAX_ASPECT_SKEW: f64 = 0.15;
/// 判定显示器贴着虚拟屏某条边的像素容差。
const EDGE_TOLERANCE_PX: f64 = 1.0;
/// 比例上限：入口不能正好落在边的末端之外。
const MAX_RATIO: f64 = 1.0 - 1e-6;

/// 沿相邻边方向的一段显示器：像素起点、像素长度、毫米长度。
#[derive(Debug, Clone, Copy)]
struct Segment {
    start_px: f64,
    len_px: f64,
    len_mm: f64,
}

fn along_vertical(side: Edge) -> bool {
    matches!(side, Edge::Left | Edge::Right)
}

/// 空间排列按比例画、算参考线所需的两端几何（尺寸已做可信度处理）。
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutSnapshot {
    pub own: Vec<Monitor>,
    pub peer: Vec<Monitor>,
    pub own_rect: Rect,
    pub peer_rect: Rect,
    /// 对端相对本端的方位。
    pub side: Edge,
}

/// 当前穿屏换算方式（界面与日志用）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CrossingMode {
    /// 按毫米换算；英寸为相邻边上第一块显示器的对角线。
    Physical { own_inches: f32, peer_inches: f32 },
    /// 按比例换算及原因。
    Ratio { reason: &'static str },
}

/// 不可信尺寸置 0（视为未知），其余原样保留。
pub fn sanitized(monitors: Vec<Monitor>) -> Vec<Monitor> {
    monitors
        .into_iter()
        .map(|m| {
            if plausible_mm(m.rect.w, m.rect.h, m.width_mm, m.height_mm) {
                m
            } else {
                Monitor {
                    width_mm: 0.0,
                    height_mm: 0.0,
                    ..m
                }
            }
        })
        .collect()
}

/// 相邻边上的显示器尺寸都已知时，返回其中第一块的对角线英寸。
pub fn edge_inches(monitors: &[Monitor], rect: &Rect, side: Edge) -> Option<f32> {
    edge_segments(monitors, rect, side)?;
    let first = first_on_edge(monitors, rect, side)?;
    Some((first.width_mm.hypot(first.height_mm) / 25.4) as f32)
}

fn along_start(m: &Monitor, side: Edge) -> f64 {
    if along_vertical(side) {
        m.rect.y
    } else {
        m.rect.x
    }
}

/// 贴着 `rect` 的 `side` 边的显示器。
fn touching<'a>(monitors: &'a [Monitor], rect: &Rect, side: Edge) -> Vec<&'a Monitor> {
    let touches = |m: &Monitor| match side {
        Edge::Left => (m.rect.x - rect.x).abs() <= EDGE_TOLERANCE_PX,
        Edge::Right => (m.rect.x + m.rect.w - (rect.x + rect.w)).abs() <= EDGE_TOLERANCE_PX,
        Edge::Top => (m.rect.y - rect.y).abs() <= EDGE_TOLERANCE_PX,
        Edge::Bottom => (m.rect.y + m.rect.h - (rect.y + rect.h)).abs() <= EDGE_TOLERANCE_PX,
    };
    monitors.iter().filter(|m| touches(m)).collect()
}

/// 贴着 `rect` 的 `side` 边的显示器，按沿边起点排序；有一块尺寸未知或没有任何一块时返回 None。
fn edge_segments(monitors: &[Monitor], rect: &Rect, side: Edge) -> Option<Vec<Segment>> {
    let mut segments = Vec::new();
    for m in touching(monitors, rect, side) {
        let (start_px, len_px, len_mm) = if along_vertical(side) {
            (m.rect.y, m.rect.h, m.height_mm)
        } else {
            (m.rect.x, m.rect.w, m.width_mm)
        };
        if !(start_px.is_finite() && len_px > 0.0 && len_mm > 0.0 && len_mm.is_finite()) {
            return None;
        }
        segments.push(Segment {
            start_px,
            len_px,
            len_mm,
        });
    }
    segments.sort_by(|a, b| a.start_px.total_cmp(&b.start_px));
    (!segments.is_empty()).then_some(segments)
}

/// 对端入口边上的比例（0..1）。`side` 为对端相对本端的方位（同 `layout.peer_position`），
/// `offset_px` 为布局偏移（对端顶/左相对本端顶/左，本端坐标单位；非 0 时优先于对齐位置）。
/// `align` 为对齐位置：0 = 顶/左边对齐，0.5 = 居中，1 = 底/右边对齐（越界或非数值按 0.5）。
#[allow(clippy::too_many_arguments)] // 换算所需的几何量各不相同，打包成结构体只会多一层转手
pub fn physical_entry_ratio(
    own: &[Monitor],
    peer: &[Monitor],
    own_rect: &Rect,
    peer_rect: &Rect,
    pos: Point,
    side: Edge,
    offset_px: f64,
    align: f64,
) -> Option<f32> {
    let own_segments = edge_segments(own, own_rect, side)?;
    let peer_segments = edge_segments(peer, peer_rect, crate::layout::opposite(side))?;
    let vertical = along_vertical(side);
    let along_px = if vertical { pos.y } else { pos.x };
    if !along_px.is_finite() || !offset_px.is_finite() {
        return None;
    }

    // 离开点所在的本端显示器，及它在沿边毫米坐标里的位置（各块依次累加，不计缝隙）。
    let mut own_start_mm = 0.0;
    let mut exit = None;
    for seg in &own_segments {
        if (seg.start_px..=seg.start_px + seg.len_px).contains(&along_px) {
            exit = Some((seg, own_start_mm));
            break;
        }
        own_start_mm += seg.len_mm;
    }
    let (exit_seg, exit_seg_mm) = exit?;
    let mm_per_px = exit_seg.len_mm / exit_seg.len_px;
    let along_mm = exit_seg_mm + (along_px - exit_seg.start_px) * mm_per_px;
    let own_total: f64 = own_segments.iter().map(|s| s.len_mm).sum();
    let peer_total: f64 = peer_segments.iter().map(|s| s.len_mm).sum();

    // 对端起点在本端沿边毫米坐标里的位置：默认居中，非零偏移按离开显示器的密度换算。
    // 偏移与比例路径同以两端虚拟屏起点为原点（对端顶/左 = 本端顶/左 + offset），而毫米坐标
    // 从各自第一块贴边显示器量起，所以要补上两端「第一块显示器离虚拟屏起点」的距离。
    let peer_start = if offset_px == 0.0 {
        peer_start_mm(own_total, peer_total, align)
    } else {
        let (own_origin, peer_origin) = if vertical {
            (own_rect.y, peer_rect.y)
        } else {
            (own_rect.x, peer_rect.x)
        };
        let own_first = own_segments[0];
        let peer_first = peer_segments[0];
        (offset_px - (own_first.start_px - own_origin)) * mm_per_px
            + (peer_first.start_px - peer_origin) * peer_first.len_mm / peer_first.len_px
    };
    let target = (along_mm - peer_start).clamp(0.0, peer_total * MAX_RATIO);

    let mut seg_mm = 0.0;
    let mut entry_px = None;
    for seg in &peer_segments {
        if target < seg_mm + seg.len_mm {
            entry_px = Some(seg.start_px + (target - seg_mm) / seg.len_mm * seg.len_px);
            break;
        }
        seg_mm += seg.len_mm;
    }
    let last = peer_segments.last()?;
    let entry_px = entry_px.unwrap_or(last.start_px + last.len_px);
    let (start, len) = if vertical {
        (peer_rect.y, peer_rect.h)
    } else {
        (peer_rect.x, peer_rect.w)
    };
    if len.is_nan() || len <= 0.0 {
        return None;
    }
    Some(((entry_px - start) / len).clamp(0.0, MAX_RATIO) as f32)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    /// 既有用例都按默认居中对齐（对齐位置 0.5）。
    fn physical_entry_ratio(
        own: &[Monitor],
        peer: &[Monitor],
        own_rect: &Rect,
        peer_rect: &Rect,
        pos: Point,
        side: Edge,
        offset_px: f64,
    ) -> Option<f32> {
        super::physical_entry_ratio(own, peer, own_rect, peer_rect, pos, side, offset_px, 0.5)
    }

    #[test]
    fn 对齐位置_顶边与底边() {
        // 本端 197mm 高、对端 336mm 高：顶边对齐时本端顶 = 对端顶；底边对齐时本端底 = 对端底。
        let (own, peer) = (mac(), big());
        let at_align = |y, align| {
            super::physical_entry_ratio(
                &[own],
                &[peer],
                &own.rect,
                &peer.rect,
                at(1469.0, y),
                Edge::Right,
                0.0,
                align,
            )
            .unwrap()
        };
        assert!(close(at_align(0.0, 0.0), 0.0));
        assert!(close(at_align(478.0, 0.0), 98.5 / 336.0));
        assert!(close(at_align(0.0, 1.0), 139.0 / 336.0));
        assert!(at_align(955.999, 1.0) > 0.999);
        // 越界与非数值按居中处理。
        assert_eq!(at_align(0.0, f64::NAN), at_align(0.0, 0.5));
        assert_eq!(at_align(0.0, 7.0), at_align(0.0, 1.5));
    }

    #[test]
    fn 放宽范围两端仍能进入() {
        let (own, peer) = (mac(), big());
        for align in [-0.5, 1.5] {
            for y in [0.0, 478.0, 955.999] {
                let ratio = super::physical_entry_ratio(
                    &[own],
                    &[peer],
                    &own.rect,
                    &peer.rect,
                    at(1469.0, y),
                    Edge::Right,
                    0.0,
                    align,
                )
                .unwrap();
                assert!((0.0..1.0).contains(&ratio), "align={align} y={y} {ratio}");
            }
        }
    }

    #[test]
    fn 对齐位置与毫米起点互换() {
        assert_eq!(peer_start_mm(197.0, 336.0, 0.5), -69.5);
        assert_eq!(peer_start_mm(197.0, 336.0, 1.0), -139.0);
        for align in [-0.5, 0.0, 0.3, 1.0, 1.5] {
            let start = peer_start_mm(197.0, 336.0, align);
            assert!((align_for_peer_start(197.0, 336.0, start) - align).abs() < 1e-9);
        }
        assert_eq!(
            align_for_peer_start(300.0, 300.0, 12.0),
            0.5,
            "等长时无从换算，回到居中"
        );
        assert_eq!(align_for_peer_start(197.0, 336.0, -1000.0), 1.5, "越界夹紧");
    }

    #[test]
    fn 相邻边尺寸与参考点() {
        let own = mac();
        assert_eq!(
            edge_extent(&[own], &own.rect, Edge::Right),
            Some((197.0, 303.0))
        );
        assert_eq!(
            guide_point(&[own], &own.rect, Edge::Right),
            Some(Point {
                x: 1470.0,
                y: 478.0
            })
        );
        assert_eq!(
            guide_point(&[own], &own.rect, Edge::Top),
            Some(Point { x: 735.0, y: 0.0 })
        );
        let unknown = mon(0.0, 0.0, 1470.0, 956.0, 0.0, 0.0);
        assert_eq!(edge_extent(&[unknown], &unknown.rect, Edge::Right), None);
        assert_eq!(guide_point(&[unknown], &unknown.rect, Edge::Right), None);
    }

    fn mon(x: f64, y: f64, w: f64, h: f64, wmm: f64, hmm: f64) -> Monitor {
        Monitor {
            rect: Rect { x, y, w, h },
            width_mm: wmm,
            height_mm: hmm,
        }
    }

    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    fn at(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    fn close(a: f32, b: f64) -> bool {
        (f64::from(a) - b).abs() < 1e-4
    }

    // 13.6″ Mac（点坐标）在左，27″ 2560×1440 在右。
    fn mac() -> Monitor {
        mon(0.0, 0.0, 1470.0, 956.0, 303.0, 197.0)
    }
    fn big() -> Monitor {
        mon(0.0, 0.0, 2560.0, 1440.0, 597.0, 336.0)
    }

    #[test]
    fn 同尺寸同密度与比例换算一致() {
        let m = mon(0.0, 0.0, 1920.0, 1080.0, 527.0, 296.0);
        let ratio = physical_entry_ratio(
            &[m],
            &[m],
            &m.rect,
            &m.rect,
            at(1919.0, 270.0),
            Edge::Right,
            0.0,
        );
        assert!(close(ratio.unwrap(), 0.25), "{ratio:?}");
    }

    #[test]
    fn 小屏到大屏居中对齐() {
        let (own, peer) = (mac(), big());
        let mid = physical_entry_ratio(
            &[own],
            &[peer],
            &own.rect,
            &peer.rect,
            at(1469.0, 478.0),
            Edge::Right,
            0.0,
        );
        assert!(close(mid.unwrap(), 0.5), "{mid:?}");
        let top = physical_entry_ratio(
            &[own],
            &[peer],
            &own.rect,
            &peer.rect,
            at(1469.0, 0.0),
            Edge::Right,
            0.0,
        );
        assert!(close(top.unwrap(), 69.5 / 336.0), "{top:?}");
    }

    #[test]
    fn 非零偏移按本端密度换成毫米() {
        let (own, peer) = (mac(), big());
        let ratio = physical_entry_ratio(
            &[own],
            &[peer],
            &own.rect,
            &peer.rect,
            at(1469.0, 0.0),
            Edge::Right,
            100.0,
        );
        assert_eq!(ratio, Some(0.0));
        // 本端 y=400 点 = 82.43mm，偏移 100 点 = 20.61mm → 对端 61.82mm。
        let lower = physical_entry_ratio(
            &[own],
            &[peer],
            &own.rect,
            &peer.rect,
            at(1469.0, 400.0),
            Edge::Right,
            100.0,
        );
        assert!(
            close(lower.unwrap(), (300.0 * 197.0 / 956.0) / 336.0),
            "{lower:?}"
        );
    }

    #[test]
    fn 贴边显示器不从虚拟屏起点开始时偏移仍以虚拟屏为原点() {
        // 本端 Windows：左块 27″ 1920×1440 在 (0,0)，右块 24″ 1920×1080 在 (1920,360)；
        // Mac 在右，布局偏移 360 = Mac 顶边与右块顶边对齐（与比例路径的原点一致）。
        let left = mon(0.0, 0.0, 1920.0, 1440.0, 597.0, 336.0);
        let right = mon(1920.0, 360.0, 1920.0, 1080.0, 527.0, 296.0);
        let own_rect = r(0.0, 0.0, 3840.0, 1440.0);
        let peer = mac();
        let ratio = |y| {
            physical_entry_ratio(
                &[left, right],
                &[peer],
                &own_rect,
                &peer.rect,
                at(3839.0, y),
                Edge::Right,
                360.0,
            )
            .unwrap()
        };
        assert!(close(ratio(360.0), 0.0), "{}", ratio(360.0));
        // 右块中点（向下 148mm）→ Mac 自顶向下 148mm。
        assert!(close(ratio(900.0), 148.0 / 197.0), "{}", ratio(900.0));
    }

    #[test]
    fn 偏移后完全错开也贴边进入() {
        let (own, peer) = (mac(), big());
        let ratio = |offset| {
            physical_entry_ratio(
                &[own],
                &[peer],
                &own.rect,
                &peer.rect,
                at(1469.0, 478.0),
                Edge::Right,
                offset,
            )
        };
        assert_eq!(ratio(5000.0), Some(0.0));
        let below = ratio(-5000.0).unwrap();
        assert!((0.999..1.0).contains(&below), "{below}");
    }

    #[test]
    fn 沿边任一显示器未知则回退() {
        let own = mac();
        let upper = mon(0.0, 0.0, 1920.0, 1080.0, 527.0, 296.0);
        let lower = mon(0.0, 1080.0, 1920.0, 1080.0, 527.0, 0.0);
        let peer_rect = r(0.0, 0.0, 1920.0, 2160.0);
        assert_eq!(
            physical_entry_ratio(
                &[own],
                &[upper, lower],
                &own.rect,
                &peer_rect,
                at(1469.0, 10.0),
                Edge::Right,
                0.0,
            ),
            None
        );
        assert_eq!(
            physical_entry_ratio(
                &[],
                &[upper],
                &own.rect,
                &upper.rect,
                at(1469.0, 10.0),
                Edge::Right,
                0.0,
            ),
            None
        );
    }

    #[test]
    fn 交界与末像素不越界() {
        // 本端两块上下拼接共 592mm；对端同样两块，居中对齐即一一对应。
        let upper = mon(0.0, 0.0, 1920.0, 1080.0, 527.0, 296.0);
        let lower = mon(0.0, 1080.0, 1920.0, 1080.0, 527.0, 296.0);
        let rect = r(0.0, 0.0, 1920.0, 2160.0);
        for y in [1079.0, 1080.0, 2159.0, 2159.999] {
            let ratio = physical_entry_ratio(
                &[upper, lower],
                &[upper, lower],
                &rect,
                &rect,
                at(1919.0, y),
                Edge::Right,
                0.0,
            )
            .unwrap();
            assert!((0.0..1.0).contains(&ratio), "y={y} ratio={ratio}");
            assert!(
                (f64::from(ratio) - y / 2160.0).abs() < 1e-3,
                "y={y} ratio={ratio}"
            );
        }
    }

    #[test]
    fn 上下相邻换轴() {
        // 与「小屏到大屏居中对齐」对称：交换宽高，对端在下方。
        let own = mon(0.0, 0.0, 956.0, 1470.0, 197.0, 303.0);
        let peer = mon(0.0, 0.0, 1440.0, 2560.0, 336.0, 597.0);
        let left = physical_entry_ratio(
            &[own],
            &[peer],
            &own.rect,
            &peer.rect,
            at(0.0, 1469.0),
            Edge::Bottom,
            0.0,
        );
        assert!(close(left.unwrap(), 69.5 / 336.0), "{left:?}");
    }

    #[test]
    fn 尺寸可信度() {
        assert!(plausible_mm(1920.0, 1080.0, 527.0, 296.0));
        assert!(plausible_mm(1366.0, 768.0, 293.0, 165.0));
        assert!(!plausible_mm(1920.0, 1080.0, 0.0, 0.0));
        assert!(!plausible_mm(1920.0, 1080.0, 50.0, 30.0));
        assert!(!plausible_mm(1920.0, 1080.0, 527.0, 527.0));
        assert!(!plausible_mm(1920.0, 1080.0, 3000.0, 1700.0));
    }
}
