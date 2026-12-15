//! 跨屏拖放中的文件图标（T-508）：拖着文件到了另一台电脑时，在那台的光标右下方显示
//! 一张跟着走的文件卡片（多个文件叠成两层并标出数量），让用户知道「文件还带在手上」，
//! 松手或回到源端时消失。
//!
//! 与穿越提示共用透明、置顶、鼠标穿透、不激活的 GL 窗口；窗口很小（64×64 逻辑点），
//! 每帧只是跟随光标移动，内容只在数量变化时重画。

use std::time::{Duration, Instant};

use egui_glow::glow::{self, HasContext as _};
use glutin::context::PossiblyCurrentGlContext as _;
use glutin::prelude::GlSurface as _;
use winit::event_loop::ActiveEventLoop;
use winit::window::WindowId;

use crate::status::DragBadgeState;

use super::crossing_overlay::{
    GlWindow, QuadProgram, build_quad_program, create_gl_window, hide_native, platform_cursor,
    show_native,
};

/// 图标窗口边长（逻辑点）。
const SIZE: f64 = 64.0;
/// 图标相对光标尖端的偏移（逻辑点），避开箭头本体。
const OFFSET: (f64, f64) = (14.0, 16.0);
/// 跟随光标与动画的帧间隔（约 120 FPS，配合高刷新率屏幕跟手）。
const FRAME: Duration = Duration::from_micros(8_333);

/// 片元着色器：物理像素、GL 坐标（左下原点），输出预乘 alpha。
const FRAG_BODY: &str = r#"
uniform vec2 uRes;
uniform float uS;
uniform float uCount;
// 进度 0..1；小于 0 表示不画进度环。
uniform float uProgress;
// 整体透明度与缩放（出现/落地动画）。
uniform float uAlpha;
uniform float uScale;
out vec4 outColor;

float sdRound(vec2 p, vec2 hs, float r) {
    vec2 q = abs(p) - hs + vec2(r);
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

// 7 段数码管：d 为 0..9，p 为以字符中心为原点、高约 1 的坐标。
float segment(vec2 p, vec2 a, vec2 b) {
    vec2 pa = p - a, ba = b - a;
    float h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
    return length(pa - ba * h);
}
float digit(vec2 p, int d) {
    // 段：a 上 b 右上 c 右下 d 下 e 左下 f 左上 g 中
    int m[10];
    m[0] = 63; m[1] = 6; m[2] = 91; m[3] = 79; m[4] = 102;
    m[5] = 109; m[6] = 125; m[7] = 7; m[8] = 127; m[9] = 111;
    int bits = m[d];
    float w = 0.28, h = 0.5, dist = 9.0;
    vec2 A0 = vec2(-w, h), A1 = vec2(w, h), M0 = vec2(-w, 0.0), M1 = vec2(w, 0.0);
    vec2 D0 = vec2(-w, -h), D1 = vec2(w, -h);
    if ((bits / 1) % 2 == 1) dist = min(dist, segment(p, A0, A1));
    if ((bits / 2) % 2 == 1) dist = min(dist, segment(p, A1, M1));
    if ((bits / 4) % 2 == 1) dist = min(dist, segment(p, M1, D1));
    if ((bits / 8) % 2 == 1) dist = min(dist, segment(p, D0, D1));
    if ((bits / 16) % 2 == 1) dist = min(dist, segment(p, M0, D0));
    if ((bits / 32) % 2 == 1) dist = min(dist, segment(p, A0, M0));
    if ((bits / 64) % 2 == 1) dist = min(dist, segment(p, M0, M1));
    return dist;
}

vec4 over(vec4 top, vec4 base) { return top + base * (1.0 - top.a); }

vec4 card(vec2 p, vec2 c, float s, float shade) {
    vec2 hs = vec2(15.0, 19.0) * s;
    vec2 q = p - c;
    float d = sdRound(q, hs, 4.0 * s);
    // 阴影
    float sh = (1.0 - smoothstep(-2.0 * s, 6.0 * s, sdRound(q + vec2(-1.0, 2.5) * s, hs, 4.0 * s))) * 0.22;
    vec4 col = vec4(0.0, 0.0, 0.0, sh) * vec4(1.0, 1.0, 1.0, 1.0);
    col.rgb *= col.a;
    float fill = 1.0 - smoothstep(-0.75, 0.75, d);
    float edge = (1.0 - smoothstep(-0.75, 0.75, abs(d + 0.5 * s) - 0.5 * s)) * 0.35;
    vec3 rgb = mix(vec3(1.0), vec3(0.93, 0.94, 0.97), shade);
    // 折角与三条正文线
    vec2 corner = q - vec2(hs.x, hs.y);
    float fold = step(-8.0 * s, corner.x) * step(-8.0 * s, corner.y) * step(-8.0 * s, corner.x + corner.y);
    rgb = mix(rgb, vec3(0.80, 0.82, 0.88), fold);
    for (int i = 0; i < 3; i++) {
        float y = (6.0 - float(i) * 6.0) * s;
        float lw = (i == 2 ? 9.0 : 15.0) * s;
        float ld = sdRound(q - vec2(-2.0 * s - (15.0 * s - lw) * 0.5, y), vec2(lw * 0.5, 1.1 * s), 1.1 * s);
        rgb = mix(rgb, vec3(0.72, 0.75, 0.82), (1.0 - smoothstep(-0.6, 0.6, ld)) * (1.0 - shade * 0.5));
    }
    vec4 body = vec4(mix(rgb, vec3(0.30, 0.33, 0.42), edge) * fill, fill);
    return over(body, col);
}

void main() {
    vec2 mid = uRes * 0.5;
    // 以窗口中心缩放：把像素反向缩放到未缩放的坐标里再画。
    vec2 p = mid + (gl_FragCoord.xy - mid) / max(uScale, 0.01);
    float s = uS;
    vec2 c = vec2(uRes.x * 0.5 - 2.0 * s, uRes.y * 0.5 + 2.0 * s);
    vec4 col = vec4(0.0);
    if (uCount > 1.5) {
        col = card(p, c + vec2(5.0, 4.0) * s, s, 1.0);
    }
    col = over(card(p, c, s, 0.0), col);
    if (uCount > 1.5) {
        vec2 bc = c + vec2(13.0, -15.0) * s;
        float bd = length(p - bc) - 9.0 * s;
        float disc = 1.0 - smoothstep(-0.75, 0.75, bd);
        vec3 brand = vec3(0.063, 0.075, 0.11);
        float glyph = 0.0;
        vec2 gp = (p - bc) / (10.0 * s);
        if (uCount < 9.5) {
            glyph = 1.0 - smoothstep(0.06, 0.13, digit(gp, int(uCount + 0.5)));
        } else {
            float plus = min(segment(gp, vec2(-0.32, 0.0), vec2(0.32, 0.0)), segment(gp, vec2(0.0, -0.32), vec2(0.0, 0.32)));
            glyph = 1.0 - smoothstep(0.06, 0.13, plus);
        }
        vec3 rgb = mix(brand, vec3(1.0), glyph);
        col = over(vec4(rgb * disc, disc), col);
    }
    if (uProgress >= 0.0) {
        // 进度环：卡片外一圈，浅色底环 + 品牌色已完成弧（从 12 点顺时针）。
        vec2 q = p - c;
        float r = 27.0 * s;
        float ring = 1.0 - smoothstep(1.2 * s, 2.2 * s, abs(length(q) - r));
        float ang = atan(q.x, q.y);
        float t = ang < 0.0 ? ang / 6.2831853 + 1.0 : ang / 6.2831853;
        float done = step(t, uProgress);
        vec3 rgb = mix(vec3(0.82, 0.84, 0.90), vec3(0.31, 0.27, 0.90), done);
        col = over(vec4(rgb * ring, ring), col);
    }
    outColor = col * uAlpha;
}
"#;

/// 图标所处阶段。
#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Hidden,
    /// 跟随光标。
    Following {
        files: u32,
        since: Instant,
    },
    /// 停在落点，等本机接收完成。
    Landing {
        files: u32,
        since: Instant,
    },
    /// 收缩淡出。
    Leaving {
        files: u32,
        since: Instant,
        progress: f32,
    },
}

/// 出现动画时长。
const APPEAR: Duration = Duration::from_millis(140);
/// 收缩淡出时长。
const LEAVE: Duration = Duration::from_millis(220);
/// 落地后至少停留，让人看清「放在这里了」。
const LAND_MIN: Duration = Duration::from_millis(350);
/// 落地后一直没有接收任务登记时的等待上限（极小文件可能已瞬间完成）。
const LAND_GRACE: Duration = Duration::from_millis(900);

/// 本机正在接收的文件的总进度；没有进行中的接收返回 None。
#[cfg(target_os = "windows")]
fn receive_progress() -> Option<f32> {
    crate::transfers::center().receive_progress()
}

#[cfg(not(target_os = "windows"))]
fn receive_progress() -> Option<f32> {
    let views = crate::transfers::center().snapshot();
    let active: Vec<_> = views
        .iter()
        .filter(|v| {
            v.dir == crate::transfers::Dir::Recv && v.phase == crate::transfers::Phase::Active
        })
        .collect();
    if active.is_empty() {
        return None;
    }
    let total: u64 = active.iter().map(|v| v.total.max(1)).sum();
    let done: u64 = active.iter().map(|v| v.transferred.min(v.total)).sum();
    Some((done as f64 / total as f64) as f32)
}

/// 落地时只有进度会变。首帧、进度变化和淡出都要画，未成功提交的帧下次重试。
#[cfg(target_os = "windows")]
fn paint_landing(
    painted: bool,
    previous: Option<f32>,
    current: Option<f32>,
    finished: bool,
) -> bool {
    !painted || previous != current || finished
}

pub(super) struct DragBadge {
    gl: GlWindow,
    program: QuadProgram,
    u_res: Option<glow::UniformLocation>,
    u_s: Option<glow::UniformLocation>,
    u_count: Option<glow::UniformLocation>,
    u_progress: Option<glow::UniformLocation>,
    u_alpha: Option<glow::UniformLocation>,
    u_scale: Option<glow::UniformLocation>,
    mode: Mode,
    shown: bool,
    next_tick: Option<Instant>,
    /// 落地后最近一次读到的接收进度。
    last_progress: Option<f32>,
    #[cfg(target_os = "windows")]
    landing_painted: bool,
}

impl DragBadge {
    /// # Safety
    /// 同 [`create_gl_window`]：返回后当前 GL 上下文是本图标窗口的。
    pub(super) unsafe fn new(event_loop: &ActiveEventLoop) -> Result<Self, String> {
        // SAFETY: 见函数约定。
        let gl = unsafe { create_gl_window(event_loop, "Fesilent Mouse 拖放", (SIZE, SIZE))? };
        let program = build_quad_program(&gl.gl, FRAG_BODY)?;
        let p = program.program;
        // SAFETY: 本窗口上下文为当前；查询刚链接程序的 uniform 位置。
        let u = |name: &str| unsafe { gl.gl.get_uniform_location(p, name) };
        let (u_res, u_s, u_count) = (u("uRes"), u("uS"), u("uCount"));
        let (u_progress, u_alpha, u_scale) = (u("uProgress"), u("uAlpha"), u("uScale"));
        Ok(Self {
            gl,
            program,
            u_res,
            u_s,
            u_count,
            u_progress,
            u_alpha,
            u_scale,
            mode: Mode::Hidden,
            shown: false,
            next_tick: None,
            last_progress: None,
            #[cfg(target_os = "windows")]
            landing_painted: false,
        })
    }

    pub(super) fn id(&self) -> WindowId {
        self.gl.window.id()
    }

    pub(super) fn set(&mut self, state: DragBadgeState) {
        let now = Instant::now();
        #[cfg(target_os = "windows")]
        if let DragBadgeState::Carry(count) = state {
            if let Mode::Following { files, .. } = self.mode
                && files != count
            {
                self.gl.window.request_redraw();
            }
            self.landing_painted = false;
        }
        self.mode = match (state, self.mode) {
            (DragBadgeState::Hidden, _) => {
                self.hide();
                return;
            }
            (DragBadgeState::Carry(files), Mode::Following { since, .. }) => {
                Mode::Following { files, since }
            }
            (DragBadgeState::Carry(files), _) => {
                self.follow();
                // 先显示再画：Windows 上隐藏窗口收不到重绘（WM_PAINT），等画完再显示会永远不显示。
                if !self.shown {
                    show_native(&self.gl.window);
                    self.shown = true;
                }
                self.gl.window.request_redraw();
                Mode::Following { files, since: now }
            }
            (DragBadgeState::Landing, Mode::Following { files, .. }) => {
                Mode::Landing { files, since: now }
            }
            (DragBadgeState::Landing, mode) => mode,
        };
        self.next_tick = Some(now);
    }

    fn saw_progress(&self) -> bool {
        self.last_progress.is_some()
    }

    fn hide(&mut self) {
        self.mode = Mode::Hidden;
        self.next_tick = None;
        if self.shown {
            hide_native(&self.gl.window);
            self.shown = false;
        }
    }

    /// 把窗口移到光标右下方（平台坐标：Windows 物理像素，macOS 逻辑点）。
    fn follow(&self) {
        let Some((x, y)) = platform_cursor() else {
            return;
        };
        if cfg!(target_os = "windows") {
            let s = self.gl.window.scale_factor();
            // 比较实际物理位置，移动失败或系统挪动窗口后仍会重试。
            let target = winit::dpi::PhysicalPosition::new(x + OFFSET.0 * s, y + OFFSET.1 * s);
            if self.gl.window.outer_position().ok() == Some(target.cast::<i32>()) {
                return;
            }
            self.gl.window.set_outer_position(target);
        } else {
            self.gl
                .window
                .set_outer_position(winit::dpi::LogicalPosition::new(x + OFFSET.0, y + OFFSET.1));
        }
    }

    /// 事件循环每轮调用：到点就推进一帧（跟随移动 / 动画重画）。
    pub(super) fn tick(&mut self, now: Instant) {
        if !self.next_tick.is_some_and(|due| now >= due) {
            return;
        }
        match self.mode {
            Mode::Hidden => {
                self.next_tick = None;
                return;
            }
            Mode::Following { since, .. } => {
                self.follow();
                // 出现动画期间需要重画，之后只移动窗口。
                if now.duration_since(since) <= APPEAR + FRAME {
                    self.gl.window.request_redraw();
                }
            }
            Mode::Landing { files, since } => {
                #[cfg(target_os = "windows")]
                let previous = self.last_progress;
                let progress = receive_progress();
                let elapsed = now.duration_since(since);
                let finished = progress.is_none()
                    && (elapsed >= LAND_GRACE || (elapsed >= LAND_MIN && self.saw_progress()));
                if finished {
                    self.mode = Mode::Leaving {
                        files,
                        since: now,
                        progress: if self.saw_progress() { 1.0 } else { -1.0 },
                    };
                } else if let Some(p) = progress {
                    self.last_progress = Some(p);
                }
                #[cfg(not(target_os = "windows"))]
                self.gl.window.request_redraw();
                #[cfg(target_os = "windows")]
                if paint_landing(self.landing_painted, previous, self.last_progress, finished) {
                    self.landing_painted = false;
                    self.gl.window.request_redraw();
                }
            }
            Mode::Leaving { since, .. } => {
                if now.duration_since(since) >= LEAVE {
                    self.hide();
                    self.last_progress = None;
                    return;
                }
                self.gl.window.request_redraw();
            }
        }
        self.next_tick = Some(now + FRAME);
    }

    pub(super) fn next_wake(&self) -> Option<Instant> {
        self.next_tick
    }

    pub(super) fn resized(&self, size: winit::dpi::PhysicalSize<u32>) {
        use std::num::NonZeroU32;
        self.gl.gl_surface.resize(
            &self.gl.gl_context,
            NonZeroU32::new(size.width).unwrap_or(NonZeroU32::MIN),
            NonZeroU32::new(size.height).unwrap_or(NonZeroU32::MIN),
        );
        #[cfg(target_os = "windows")]
        self.refresh_if_visible();
    }

    #[cfg(target_os = "windows")]
    pub(super) fn refresh_if_visible(&self) {
        if self.shown {
            self.gl.window.request_redraw();
        }
    }

    /// 画一帧。返回后当前 GL 上下文是本窗口的。
    pub(super) fn draw(&mut self, make_current: bool) {
        let now = Instant::now();
        let ease_out = |t: f32| 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3);
        let (files, progress, alpha, scale) = match self.mode {
            Mode::Hidden => return,
            Mode::Following { files, since } => {
                let t = ease_out(now.duration_since(since).as_secs_f32() / APPEAR.as_secs_f32());
                (files, -1.0, t, 0.7 + 0.3 * t)
            }
            Mode::Landing { files, .. } => (files, self.last_progress.unwrap_or(-1.0), 1.0, 1.0),
            Mode::Leaving {
                files,
                since,
                progress,
            } => {
                let t = ease_out(now.duration_since(since).as_secs_f32() / LEAVE.as_secs_f32());
                (files, progress, 1.0 - t, 1.0 - 0.45 * t)
            }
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
            gl.uniform_1_f32(self.u_s.as_ref(), s);
            gl.uniform_1_f32(self.u_count.as_ref(), files as f32);
            gl.uniform_1_f32(self.u_progress.as_ref(), progress);
            gl.uniform_1_f32(self.u_alpha.as_ref(), alpha);
            gl.uniform_1_f32(self.u_scale.as_ref(), scale);
            gl.bind_vertex_array(Some(self.program.vao));
            gl.draw_arrays(glow::TRIANGLES, 0, 6);
            gl.bind_vertex_array(None);
            gl.use_program(None);
        }
        #[cfg(target_os = "windows")]
        {
            let presented = self.gl.gl_surface.swap_buffers(&self.gl.gl_context).is_ok();
            self.landing_painted = presented && matches!(self.mode, Mode::Landing { .. });
        }
        #[cfg(not(target_os = "windows"))]
        let _ = self.gl.gl_surface.swap_buffers(&self.gl.gl_context);
        if !self.shown {
            show_native(&self.gl.window);
            self.shown = true;
        }
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::paint_landing;

    #[test]
    fn landing_repaints_first_changed_retry_and_exit_frames() {
        assert!(paint_landing(false, None, None, false));
        assert!(!paint_landing(true, None, None, false));
        assert!(paint_landing(true, None, Some(0.0), false));
        assert!(paint_landing(true, Some(0.0), Some(0.2), false));
        assert!(!paint_landing(true, Some(0.2), Some(0.2), false));
        assert!(paint_landing(false, Some(0.2), Some(0.2), false));
        assert!(paint_landing(true, Some(0.2), Some(0.2), true));
    }
}
