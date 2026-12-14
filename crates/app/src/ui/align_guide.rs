//! 对齐参考线浮层（F-1067 二期）：空间排列里拖动对端屏幕时，在两块真实屏幕相邻的边上
//! 各显示一条紫色短线，两条线在实物上连成直线即对准。
//!
//! 窗口为 LEN×LEN 的透明、置顶、点击穿透浮层（[`create_gl_window`]），线贴着屏幕边、
//! 沿垂直于边的方向画在窗口正中。沿用拖动图标已真机验证的顺序：隐藏时画好一帧再显示。

use std::time::Instant;

use egui_glow::glow::{self, HasContext as _};
use glutin::context::PossiblyCurrentGlContext as _;
use glutin::prelude::GlSurface as _;
use ms_proto::Edge;
use winit::event_loop::ActiveEventLoop;
use winit::window::WindowId;

use super::crossing_overlay::{
    GlWindow, QuadProgram, build_quad_program, create_gl_window, hide_native, show_native,
};

/// 线长（逻辑像素）；窗口为同尺寸正方形。
const LEN: f64 = 160.0;
/// 线粗（逻辑像素）。
const THICK: f32 = 4.0;

const FRAG_BODY: &str = r#"
uniform vec2 uRes;
uniform float uS;
uniform float uHorizontal;
out vec4 outColor;

void main() {
    vec2 p = gl_FragCoord.xy;
    vec2 c = uRes * 0.5;
    float t = 2.0 * uS;
    vec2 hs = uHorizontal > 0.5 ? vec2(c.x - 1.0, t) : vec2(t, c.y - 1.0);
    float r = t;
    vec2 q = abs(p - c) - hs + vec2(r);
    float d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
    float a = clamp(0.5 - d, 0.0, 1.0);
    outColor = vec4(0.310, 0.275, 0.898, 1.0) * a;
}
"#;

/// 线的摆放：贴着本机屏幕的哪条边、贴边点的平台坐标（Windows 物理像素，macOS 逻辑点）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct GuidePlacement {
    pub edge: Edge,
    pub x: f64,
    pub y: f64,
}

/// 窗口左上角（与贴边点同一坐标单位）：线从边向屏幕内伸出 LEN，另一方向以贴边点居中。
pub(super) fn window_origin(placement: GuidePlacement, len: f64) -> (f64, f64) {
    let GuidePlacement { edge, x, y } = placement;
    match edge {
        Edge::Left => (x, y - len / 2.0),
        Edge::Right => (x - len, y - len / 2.0),
        Edge::Top => (x - len / 2.0, y),
        Edge::Bottom => (x - len / 2.0, y - len),
    }
}

pub(super) struct AlignGuide {
    gl: GlWindow,
    program: QuadProgram,
    u_res: Option<glow::UniformLocation>,
    u_s: Option<glow::UniformLocation>,
    u_horizontal: Option<glow::UniformLocation>,
    placement: Option<GuidePlacement>,
    shown: bool,
    hide_at: Option<Instant>,
    /// 需要画一帧（位置或方向变了）。与拖动图标相同：在事件循环里统一绘制，不在请求处当场画。
    dirty: bool,
}

impl AlignGuide {
    /// # Safety
    /// 同 [`create_gl_window`]：返回后当前 GL 上下文是本参考线窗口的。
    pub(super) unsafe fn new(event_loop: &ActiveEventLoop) -> Result<Self, String> {
        // SAFETY: 见函数约定。
        let gl =
            unsafe { create_gl_window(event_loop, "Fesilent Mouse 对齐参考线", (LEN, LEN))? };
        let program = build_quad_program(&gl.gl, FRAG_BODY)?;
        let p = program.program;
        // SAFETY: 本窗口上下文为当前；查询刚链接程序的 uniform 位置。
        let u = |name: &str| unsafe { gl.gl.get_uniform_location(p, name) };
        let (u_res, u_s, u_horizontal) = (u("uRes"), u("uS"), u("uHorizontal"));
        Ok(Self {
            gl,
            program,
            u_res,
            u_s,
            u_horizontal,
            placement: None,
            shown: false,
            hide_at: None,
            dirty: false,
        })
    }

    pub(super) fn id(&self) -> WindowId {
        self.gl.window.id()
    }

    /// 显示（或移动到）新位置；`hold_until` 为 Some 时到点自动收起。
    pub(super) fn show(&mut self, placement: GuidePlacement, hold_until: Option<Instant>) {
        self.hide_at = hold_until;
        if self.placement != Some(placement) {
            self.placement = Some(placement);
            let (x, y) = if cfg!(target_os = "windows") {
                let s = self.gl.window.scale_factor();
                window_origin(placement, LEN * s)
            } else {
                window_origin(placement, LEN)
            };
            if cfg!(target_os = "windows") {
                self.gl
                    .window
                    .set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
            } else {
                self.gl
                    .window
                    .set_outer_position(winit::dpi::LogicalPosition::new(x, y));
            }
        }
        self.dirty = true;
    }

    /// 有待画的一帧。
    pub(super) fn needs_draw(&self) -> bool {
        self.dirty && self.placement.is_some()
    }

    pub(super) fn hide(&mut self) {
        self.hide_at = None;
        self.placement = None;
        if self.shown {
            hide_native(&self.gl.window);
            self.shown = false;
        }
    }

    /// 事件循环每轮调用：到点收起。
    pub(super) fn tick(&mut self, now: Instant) {
        if due(self.hide_at, now) {
            self.hide();
            tracing::info!(target: "mouseshare::ui", "对齐参考线已收起（到时）");
        }
    }

    pub(super) fn next_wake(&self) -> Option<Instant> {
        self.hide_at
    }

    pub(super) fn resized(&self, size: winit::dpi::PhysicalSize<u32>) {
        use std::num::NonZeroU32;
        self.gl.gl_surface.resize(
            &self.gl.gl_context,
            NonZeroU32::new(size.width).unwrap_or(NonZeroU32::MIN),
            NonZeroU32::new(size.height).unwrap_or(NonZeroU32::MIN),
        );
        if self.shown {
            self.gl.window.request_redraw();
        }
    }

    /// 画一帧。返回后当前 GL 上下文是本窗口的。
    pub(super) fn draw(&mut self, make_current: bool) {
        let Some(placement) = self.placement else {
            return;
        };
        if make_current
            && self
                .gl
                .gl_context
                .make_current(&self.gl.gl_surface)
                .is_err()
        {
            return;
        }
        let horizontal = matches!(placement.edge, Edge::Left | Edge::Right);
        let size = self.gl.window.inner_size();
        let s = self.gl.window.scale_factor() as f32;
        let gl = &self.gl.gl;
        // SAFETY: 本窗口上下文已为当前；只设置视口、清屏并画一个全屏矩形。
        unsafe {
            gl.viewport(0, 0, size.width as i32, size.height as i32);
            gl.disable(glow::BLEND);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.use_program(Some(self.program.program));
            gl.uniform_2_f32(self.u_res.as_ref(), size.width as f32, size.height as f32);
            gl.uniform_1_f32(self.u_s.as_ref(), s * THICK / 4.0);
            gl.uniform_1_f32(
                self.u_horizontal.as_ref(),
                if horizontal { 1.0 } else { 0.0 },
            );
            gl.bind_vertex_array(Some(self.program.vao));
            gl.draw_arrays(glow::TRIANGLES, 0, 6);
            gl.bind_vertex_array(None);
            gl.use_program(None);
        }
        let _ = self.gl.gl_surface.swap_buffers(&self.gl.gl_context);
        self.dirty = false;
        if !self.shown {
            show_native(&self.gl.window);
            self.shown = true;
        }
    }
}

/// 设了收起时刻且已到点。
fn due(hide_at: Option<Instant>, now: Instant) -> bool {
    hide_at.is_some_and(|at| now >= at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 参考线收件超时收起() {
        // 接收端每次收到更新都把收起时刻设为「现在 + GUIDE_HOLD」；没设时刻（拖动中）不收。
        let start = Instant::now();
        let hide_at = Some(start + crate::status::GUIDE_HOLD);
        assert!(!due(hide_at, start));
        assert!(!due(
            hide_at,
            start + std::time::Duration::from_millis(2_999)
        ));
        assert!(due(hide_at, start + crate::status::GUIDE_HOLD));
        assert!(!due(None, start + std::time::Duration::from_secs(60)));
    }

    #[test]
    fn 参考线窗口贴边向内且另一方向居中() {
        let at = |edge| GuidePlacement {
            edge,
            x: 1000.0,
            y: 500.0,
        };
        assert_eq!(window_origin(at(Edge::Right), 160.0), (840.0, 420.0));
        assert_eq!(window_origin(at(Edge::Left), 160.0), (1000.0, 420.0));
        assert_eq!(window_origin(at(Edge::Top), 160.0), (920.0, 500.0));
        assert_eq!(window_origin(at(Edge::Bottom), 160.0), (920.0, 340.0));
    }
}
