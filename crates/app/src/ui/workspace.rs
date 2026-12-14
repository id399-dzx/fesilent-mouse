//! 工作空间的四向布局与拖拽判定。与窗口绘制分开，避免显示和真实配置方向脱节。

use egui::{Pos2, Rect, Vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Left,
    Top,
    Right,
    Bottom,
}

impl Side {
    pub(super) const ALL: [Self; 4] = [Self::Left, Self::Top, Self::Right, Self::Bottom];

    pub(super) fn from_config(value: &str) -> Self {
        match value {
            "left" => Self::Left,
            "top" => Self::Top,
            "bottom" => Self::Bottom,
            _ => Self::Right,
        }
    }

    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Top => "top",
            Self::Right => "right",
            Self::Bottom => "bottom",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Left => "左",
            Self::Top => "上",
            Self::Right => "右",
            Self::Bottom => "下",
        }
    }

    pub(super) fn opposite(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Top => Self::Bottom,
            Self::Right => Self::Left,
            Self::Bottom => Self::Top,
        }
    }

    pub(super) fn vertical(self) -> bool {
        matches!(self, Self::Top | Self::Bottom)
    }

    fn vector(self) -> Vec2 {
        match self {
            Self::Left => Vec2::new(-1.0, 0.0),
            Self::Top => Vec2::new(0.0, -1.0),
            Self::Right => Vec2::new(1.0, 0.0),
            Self::Bottom => Vec2::new(0.0, 1.0),
        }
    }
}

/// 指针离本机屏幕中心过近时保持原方向，避免单击或拖到中心时意外切换。
pub(super) fn snapped_side(local_center: Pos2, pointer: Pos2, previous: Side) -> Side {
    let delta = pointer - local_center;
    if delta.length_sq() < 28.0 * 28.0 {
        return previous;
    }
    if delta.x.abs() >= delta.y.abs() {
        if delta.x < 0.0 {
            Side::Left
        } else {
            Side::Right
        }
    } else if delta.y < 0.0 {
        Side::Top
    } else {
        Side::Bottom
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct DeviceRects {
    pub windows: Rect,
    pub mac: Rect,
}

/// 矩形是屏幕面板本身，底部额外保留 54px 放设备名、角色和支架。
pub(super) fn device_rects(canvas: Rect, side: Side) -> DeviceRects {
    let width = (canvas.width() * 0.29).clamp(112.0, 172.0);
    let size = Vec2::new(width, 96.0);
    let distance = if side.vertical() {
        93.0
    } else {
        width / 2.0 + 32.0
    };
    let center = canvas.center() - Vec2::new(0.0, 18.0);
    let offset = side.vector() * distance;
    DeviceRects {
        windows: Rect::from_center_size(center - offset, size),
        mac: Rect::from_center_size(center + offset, size),
    }
}

pub(super) fn crossing_segment(screen: Rect, side: Side) -> [Pos2; 2] {
    let center = match side {
        Side::Left => screen.left_center(),
        Side::Top => screen.center_top(),
        Side::Right => screen.right_center(),
        Side::Bottom => screen.center_bottom(),
    };
    let offset = if side.vertical() {
        Vec2::new(18.0, 0.0)
    } else {
        Vec2::new(0.0, 18.0)
    };
    [center - offset, center + offset]
}

/// 两块屏按毫米比例摆放的结果（F-1067 二期）：矩形与每毫米像素数。
#[derive(Clone, Copy, Debug)]
pub(super) struct PhysicalCanvas {
    pub rects: DeviceRects,
    pub px_per_mm: f32,
}

/// 屏幕之间的间隙（像素）。
const PHYSICAL_GAP: f32 = 24.0;

/// 按真实尺寸摆放：`own`/`peer` 为（沿相邻边毫米, 垂直相邻边毫米），`peer_start_mm` 为对端
/// 沿边起点相对本端起点的毫米位置。本端居中不动，对端沿边按对齐位置平移；比例固定（不随
/// 拖动变化），取能放下两块屏的较小值。
pub(super) fn physical_rects(
    canvas: Rect,
    side: Side,
    own: (f32, f32),
    peer: (f32, f32),
    peer_start_mm: f32,
) -> PhysicalCanvas {
    // 底部 54px 留给设备名，与 device_rects 一致。
    let center = canvas.center() - Vec2::new(0.0, 18.0);
    let side_by_side = !side.vertical();
    let (along_avail, across_avail) = if side_by_side {
        (canvas.height() - 120.0, canvas.width() * 0.8)
    } else {
        (canvas.width() * 0.8, canvas.height() - 130.0)
    };
    let s = (along_avail * 0.9 / own.0.max(peer.0))
        .min((across_avail - PHYSICAL_GAP) / (own.1 + peer.1))
        .max(0.01);
    let (own_along, own_across) = (own.0 * s, own.1 * s);
    let (peer_along, peer_across) = (peer.0 * s, peer.1 * s);
    let across_total = own_across + PHYSICAL_GAP + peer_across;
    let peer_first = matches!(side, Side::Left | Side::Top);
    let (own_across0, peer_across0) = if peer_first {
        (
            -across_total / 2.0 + peer_across + PHYSICAL_GAP,
            -across_total / 2.0,
        )
    } else {
        (
            -across_total / 2.0,
            -across_total / 2.0 + own_across + PHYSICAL_GAP,
        )
    };
    let own_along0 = -own_along / 2.0;
    let peer_along0 = own_along0 + peer_start_mm * s;
    let rect = |along0: f32, along: f32, across0: f32, across: f32| {
        if side_by_side {
            Rect::from_min_size(
                center + Vec2::new(across0, along0),
                Vec2::new(across, along),
            )
        } else {
            Rect::from_min_size(
                center + Vec2::new(along0, across0),
                Vec2::new(along, across),
            )
        }
    };
    PhysicalCanvas {
        rects: DeviceRects {
            windows: rect(own_along0, own_along, own_across0, own_across),
            mac: rect(peer_along0, peer_along, peer_across0, peer_across),
        },
        px_per_mm: s,
    }
}

/// 拖动中指针位置 → 对端沿边起点（毫米，相对本端起点）：对端屏幕中心跟着指针。
pub(super) fn peer_start_from_pointer(
    layout: &PhysicalCanvas,
    side: Side,
    peer_along_mm: f32,
    pointer: Pos2,
) -> f32 {
    let own = layout.rects.windows;
    let (pointer_along, own_start) = if side.vertical() {
        (pointer.x, own.min.x)
    } else {
        (pointer.y, own.min.y)
    };
    (pointer_along - own_start) / layout.px_per_mm - peer_along_mm / 2.0
}

/// 拖动结束：方位没变才更新对齐位置；换了方位只换边，对齐位置保持原值。
pub(super) fn drag_outcome(previous: Side, snapped: Side, align: f64) -> (Side, Option<f64>) {
    if snapped == previous {
        (previous, Some(align))
    } else {
        (snapped, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 按真实比例摆放且居中对齐时中心等高() {
        let canvas = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(632.0, 360.0));
        // 14″ 笔记本（沿边 189、垂直 302）在左，37″ 显示器（469、819）在右。
        let layout = physical_rects(canvas, Side::Right, (189.0, 302.0), (469.0, 819.0), -140.0);
        let (own, peer) = (layout.rects.windows, layout.rects.mac);
        assert!((own.center().y - peer.center().y).abs() < 0.01);
        assert!((peer.height() / own.height() - 469.0 / 189.0).abs() < 1e-3);
        assert!(own.max.x < peer.min.x, "本端在左、对端在右且不重叠");
        assert!(canvas.contains_rect(own) && canvas.contains_rect(peer));
    }

    #[test]
    fn 指针换算对齐位置与摆放往返一致() {
        let canvas = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(632.0, 360.0));
        for side in Side::ALL {
            for start in [-300.0_f32, -140.0, 0.0, 120.0] {
                let layout = physical_rects(canvas, side, (189.0, 302.0), (469.0, 819.0), start);
                let back = peer_start_from_pointer(&layout, side, 469.0, layout.rects.mac.center());
                assert!((back - start).abs() < 0.01, "{side:?} {start} → {back}");
            }
        }
    }

    #[test]
    fn 换边时对齐位置不变() {
        assert_eq!(
            drag_outcome(Side::Right, Side::Right, 0.8),
            (Side::Right, Some(0.8))
        );
        assert_eq!(drag_outcome(Side::Right, Side::Top, 0.8), (Side::Top, None));
    }

    #[test]
    fn 拖拽按主要轴吸附四向且中心保持原方向() {
        let origin = Pos2::new(100.0, 100.0);
        for (pointer, expected) in [
            (Pos2::new(10.0, 130.0), Side::Left),
            (Pos2::new(180.0, 60.0), Side::Right),
            (Pos2::new(90.0, 10.0), Side::Top),
            (Pos2::new(120.0, 190.0), Side::Bottom),
        ] {
            assert_eq!(snapped_side(origin, pointer, Side::Right), expected);
        }
        assert_eq!(
            snapped_side(origin, Pos2::new(110.0, 110.0), Side::Left),
            Side::Left
        );
        assert_eq!(
            snapped_side(origin, Pos2::new(128.0, 100.0), Side::Left),
            Side::Right
        );
    }

    #[test]
    fn 各窗宽下设备不重叠且配置方向一致() {
        for width in [420.0, 632.0, 920.0] {
            for side in Side::ALL {
                let height = if side.vertical() { 360.0 } else { 244.0 };
                let canvas = Rect::from_min_size(Pos2::new(30.0, 50.0), Vec2::new(width, height));
                let rects = device_rects(canvas, side);
                assert!(canvas.contains_rect(rects.windows));
                assert!(canvas.contains_rect(rects.mac));
                assert!(!rects.windows.intersects(rects.mac));
                for screen in [rects.windows, rects.mac] {
                    assert!(canvas.contains(screen.center_bottom() + Vec2::new(0.0, 53.0)));
                }
                assert_eq!(
                    snapped_side(rects.windows.center(), rects.mac.center(), side),
                    side
                );
                let edge = crossing_segment(rects.windows, side);
                for point in edge {
                    assert!(rects.windows.contains(point));
                }
                assert_eq!(side.opposite().opposite(), side);
            }
        }
    }
}
