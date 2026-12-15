//! 光标穿越提示浮层：光标穿过屏幕边界（被控端入屏 / 交还回本机）时，在落点那条屏幕
//! 边上播放约 1.3 秒的液态果冻「突破」动画，最后收成跟随光标的光圈，帮助用户一眼找到箭头。
//!
//! 浮层是独立的透明 GL 窗口：最高层级、鼠标完全穿透、从不激活（不抢焦点），
//! 首次穿越时创建并复用。系统「减弱动态效果」开启时只淡入淡出一个光圈。

use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use egui_glow::glow::{self, HasContext as _};
use glutin::config::GlConfig as _;
use glutin::context::{NotCurrentGlContext as _, PossiblyCurrentGlContext as _};
use glutin::display::{GetGlDisplay as _, GlDisplay as _};
use glutin::prelude::GlSurface as _;
use winit::event_loop::ActiveEventLoop;
use winit::raw_window_handle::HasWindowHandle as _;
use winit::window::{Window, WindowId, WindowLevel};

/// 浮层沿边方向的宽度（逻辑点）。
const ALONG: f64 = 320.0;
/// 浮层从边界向屏内的深度（逻辑点）。
const DEPTH: f64 = 260.0;
/// 完整动画时长（秒）。
const DURATION: f32 = 1.35;
/// 减弱动态效果时的时长（秒）。
const REDUCED_DURATION: f32 = 0.7;
/// 默认帧间隔（约 60 FPS）。自己定时、不依赖 SwapInterval：Windows 分层窗口上
/// 驱动常忽略垂直同步，不限速会变成每秒数百帧的重绘，拖慢 DWM 与光标。
const FRAME_INTERVAL: Duration = Duration::from_micros(16_667);

#[cfg(target_os = "windows")]
fn windows_interval(refresh_millihz: Option<u32>, reduced: bool) -> Duration {
    match refresh_millihz {
        Some(rate) if !reduced && rate >= 24_000 => {
            Duration::from_secs_f64(1000.0 / f64::from(rate.min(165_000)))
        }
        _ => FRAME_INTERVAL,
    }
}

/// 小幅晚醒仍沿原定节拍走；错过半帧以上就重新起算，不连续补画过期帧。
#[cfg(target_os = "windows")]
fn windows_next_frame(due: Instant, now: Instant, interval: Duration) -> Instant {
    if now.saturating_duration_since(due) > interval / 2 {
        now + interval
    } else {
        due + interval
    }
}

/// 平台全局坐标系中的矩形：macOS 为逻辑点，Windows 为物理像素（左上原点）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Area {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Area {
    fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    fn distance_sq(&self, x: f64, y: f64) -> f64 {
        let dx = (self.x - x).max(0.0).max(x - (self.x + self.w));
        let dy = (self.y - y).max(0.0).max(y - (self.y + self.h));
        dx * dx + dy * dy
    }
}

/// 光标穿过的屏幕边。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CrossedEdge {
    Left,
    Right,
    Top,
    Bottom,
}

/// 浮层摆放结果。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct OverlayPlacement {
    /// 浮层窗口（平台坐标）。
    pub window: Area,
    pub edge: CrossedEdge,
    /// 落点所在显示器的缩放（逻辑点 → 物理像素）。
    pub scale: f64,
}

/// 纯函数：按落点找所在显示器（不在任何显示器内时取最近的），以离落点最近的
/// 屏幕边为穿越边，把浮层贴着这条边、沿边以落点居中并收在该显示器内。
/// `monitors` 每项为（区域，缩放）；`along`/`depth` 为逻辑点。
pub(super) fn place_overlay(
    x: f64,
    y: f64,
    monitors: &[(Area, f64)],
    along: f64,
    depth: f64,
    physical_coords: bool,
) -> Option<OverlayPlacement> {
    let (area, scale) = monitors
        .iter()
        .find(|(area, _)| area.contains(x, y))
        .or_else(|| {
            monitors.iter().min_by(|a, b| {
                a.0.distance_sq(x, y)
                    .partial_cmp(&b.0.distance_sq(x, y))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
        })
        .copied()?;
    let unit = if physical_coords { scale } else { 1.0 };
    let along = (along * unit).min(area.w.max(area.h));
    let depth = depth * unit;
    let distances = [
        (x - area.x, CrossedEdge::Left),
        (area.x + area.w - x, CrossedEdge::Right),
        (y - area.y, CrossedEdge::Top),
        (area.y + area.h - y, CrossedEdge::Bottom),
    ];
    let edge = distances
        .iter()
        .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(_, edge)| *edge)?;
    let clamp_span = |center: f64, span: f64, lo: f64, len: f64| {
        let span = span.min(len);
        (center - span / 2.0).clamp(lo, lo + len - span)
    };
    let window = match edge {
        CrossedEdge::Left | CrossedEdge::Right => {
            let w = depth.min(area.w);
            let h = along.min(area.h);
            let wx = if edge == CrossedEdge::Left {
                area.x
            } else {
                area.x + area.w - w
            };
            Area {
                x: wx,
                y: clamp_span(y, h, area.y, area.h),
                w,
                h,
            }
        }
        CrossedEdge::Top | CrossedEdge::Bottom => {
            let w = along.min(area.w);
            let h = depth.min(area.h);
            let wy = if edge == CrossedEdge::Top {
                area.y
            } else {
                area.y + area.h - h
            };
            Area {
                x: clamp_span(x, w, area.x, area.w),
                y: wy,
                w,
                h,
            }
        }
    };
    Some(OverlayPlacement {
        window,
        edge,
        scale,
    })
}

const VERT_BODY: &str = r#"
in vec2 aPos;
void main() {
    gl_Position = vec4(aPos, 0.0, 1.0);
}
"#;

/// 片元着色器：全部量以物理像素计、GL 坐标（左下原点）。输出预乘 alpha。
const FRAG_BODY: &str = r#"
uniform vec2 uRes;
uniform vec2 uAnchor;
uniform vec2 uCursor;
uniform vec2 uNormal;
uniform float uEdgeD;
uniform float uTime;
uniform float uS;
uniform float uReduced;
uniform float uTension;
out vec4 outColor;

float gauss(float x, float w) { return exp(-(x * x) / (w * w)); }
float easeOutBack(float x) {
    float c1 = 1.70158;
    float c3 = c1 + 1.0;
    // pow 的底数为负时 GLSL 结果未定义（部分驱动返回 NaN），这里 x−1 ≤ 0，改用乘法。
    float k = x - 1.0;
    return 1.0 + c3 * k * k * k + c1 * k * k;
}

void main() {
    vec2 p = gl_FragCoord.xy;
    vec2 n = uNormal;
    vec2 tg = vec2(-n.y, n.x);
    float t = uTime;
    float depth = dot(p, n) - uEdgeD;
    vec3 tintA = vec3(0.39, 0.40, 0.96);
    vec3 tintB = vec3(0.24, 0.76, 0.98);
    vec3 rgb = vec3(0.0);
    float a = 0.0;

    if (uTension > 0.001) {
        // Phase 3：边缘推挤蓄力液态光弧（随推挤比例 0..1 向屏内优雅拱起并点亮镜面折射边）。
        float tq = clamp(uTension, 0.0, 1.0);
        float anchorDepth = max(dot(uAnchor, n) - uEdgeD, 0.0);
        vec2 edgeP = uAnchor - n * anchorDepth;
        float along = dot(p - edgeP, tg);
        float span = (36.0 + 58.0 * tq) * uS;
        float bulge = (4.0 + 24.0 * tq * tq) * uS * gauss(along, span);
        float d = depth - bulge;
        float inside = (1.0 - smoothstep(-1.5 * uS, 1.5 * uS, d)) * step(-0.5 * uS, depth);
        float rim = gauss(d, 2.0 * uS) * gauss(along, span * 1.12);
        float outerShadow = gauss(d - 2.6 * uS, 3.2 * uS)
            * gauss(along, span * 1.05) * 0.24 * tq;
        vec3 arcTint = mix(tintA, tintB, clamp(tq * 0.85, 0.0, 1.0));
        vec3 specCol = mix(arcTint, vec3(1.0), 0.55 + 0.35 * tq);
        float bodyA = inside * (0.18 + 0.24 * tq) * gauss(along, span * 1.2);
        float rimA = rim * (0.42 + 0.56 * tq);
        rgb = arcTint * bodyA + specCol * rimA;
        a = bodyA + rimA + outerShadow;
    } else if (uReduced > 0.5) {
        // 减弱动态效果：只在光标处淡入淡出一个光圈。
        float th = smoothstep(0.0, 0.15, t) * (1.0 - smoothstep(0.45, 0.7, t));
        float hd = length(p - uCursor) - 22.0 * uS;
        float halo = exp(-pow(hd / (2.2 * uS), 2.0)) * th;
        float shadow = exp(-pow((hd - 3.0 * uS) / (3.0 * uS), 2.0)) * th * 0.22;
        rgb = mix(tintA, vec3(1.0), 0.35) * halo;
        a = halo + shadow;
    } else {
        // 1. 突破：水滴自边界冲入屏内（回弹缓动），边界膜随之隆起并在 ~0.3s 处断开。
        float tp = clamp(t / 0.30, 0.0, 1.0);
        float punch = easeOutBack(tp);
        float anchorDepth = max(dot(uAnchor, n) - uEdgeD, 0.0);
        vec2 edgeP = uAnchor - n * anchorDepth;
        vec2 c0 = edgeP + n * ((anchorDepth + 24.0 * uS) * punch);
        // 2. 断开后水滴滑向光标并带衰减抖动（果冻感）。
        vec2 c = mix(c0, uCursor, smoothstep(0.30, 0.70, t));
        float ts = max(t - 0.28, 0.0);
        float wob = exp(-6.5 * ts) * sin(24.0 * ts) * step(0.28, t);
        float stretch = mix(1.6, 1.0, tp) * (1.0 + 0.24 * wob);
        float r = (17.0 + 4.0 * (1.0 - tp)) * uS;
        vec2 q = p - c;
        float qn = dot(q, n) / stretch;
        float qt = dot(q, tg) * stretch;
        float fDrop = (r * r) / (qn * qn + qt * qt + 1.0);
        float memA = 2.3 * (1.0 - smoothstep(0.14, 0.34, t));
        float fMem = memA * gauss(dot(p - edgeP, tg), 26.0 * uS)
            * exp(-max(depth, 0.0) / (10.0 * uS)) * step(-0.5 * uS, depth);
        float f = fDrop + fMem;

        float bodyFade = 1.0 - smoothstep(0.55, 0.85, t);
        float cover = smoothstep(0.9, 1.1, f);
        float rim = cover * (1.0 - smoothstep(1.0, 1.9, f));
        vec3 tint = mix(tintA, tintB, clamp(dot(q, n) / (r * 2.0) + 0.5, 0.0, 1.0));
        vec2 hl = c + (tg * 0.35 - n * 0.35) * r;
        float spec = exp(-pow(length(p - hl) / (r * 0.32), 2.0)) * cover;
        float interior = cover * 0.30 * bodyFade;
        rgb += tint * interior + vec3(1.0) * (rim * 0.75 + spec * 0.55) * bodyFade;
        a += interior + (rim * 0.75 + spec * 0.40) * bodyFade;
        // 浅色背景上的轮廓对比：边界外一圈淡阴影。
        a += (1.0 - cover) * smoothstep(0.5, 0.95, f) * 0.22 * bodyFade;

        // 3. 断开瞬间的涟漪。
        float tr = t - 0.30;
        if (tr > 0.0) {
            float rr = (14.0 + 150.0 * pow(tr, 0.75)) * uS;
            float rd = length(p - c0) - rr;
            float ra = 0.55 * (1.0 - smoothstep(0.0, 0.65, tr));
            float ring = exp(-pow(rd / (2.0 * uS), 2.0)) * ra * step(-2.0 * uS, depth);
            rgb += mix(tintB, vec3(1.0), 0.5) * ring;
            a += ring;
        }

        // 4. 边界膜回弹的衰减波纹光带。
        float wt = max(t - 0.2, 0.0);
        float along = dot(p - edgeP, tg);
        float wave = 5.0 * uS * exp(-5.0 * wt) * cos(along * 0.06 / uS - 16.0 * wt);
        float glowE = exp(-pow((depth - wave - 1.5 * uS) / (2.2 * uS), 2.0))
            * gauss(along, 110.0 * uS) * (1.0 - smoothstep(0.4, 1.0, t)) * 0.65;
        rgb += tintA * glowE * 0.8 + vec3(1.0) * glowE * 0.2;
        a += glowE;

        // 5. 收束为跟随光标的定位光圈，随后淡出。
        float th = smoothstep(0.45, 0.70, t) * (1.0 - smoothstep(1.05, 1.35, t));
        float hr = mix(30.0, 15.0, smoothstep(0.5, 1.1, t)) * uS;
        float hd = length(p - uCursor) - hr;
        float halo = exp(-pow(hd / (2.0 * uS), 2.0)) * th;
        float haloShadow = exp(-pow((hd - 3.0 * uS) / (3.0 * uS), 2.0)) * th * 0.25;
        rgb += mix(tintA, vec3(1.0), 0.35) * halo;
        a += halo + haloShadow;
    }

    // 浮层除贴边一侧外的三条边平滑淡出，避免出现方形截断。
    float e0 = n.x > 0.5 ? 1.0e6 : p.x;
    float e1 = n.x < -0.5 ? 1.0e6 : uRes.x - p.x;
    float e2 = n.y > 0.5 ? 1.0e6 : p.y;
    float e3 = n.y < -0.5 ? 1.0e6 : uRes.y - p.y;
    float border = smoothstep(0.0, 24.0 * uS, min(min(e0, e1), min(e2, e3)));
    a = clamp(a * border, 0.0, 1.0);
    rgb = min(rgb * border, vec3(a));
    outColor = vec4(rgb, a);
}
"#;

struct Pipeline {
    program: glow::Program,
    vao: glow::VertexArray,
    _vbo: glow::Buffer,
    u_res: Option<glow::UniformLocation>,
    u_anchor: Option<glow::UniformLocation>,
    u_cursor: Option<glow::UniformLocation>,
    u_normal: Option<glow::UniformLocation>,
    u_edge_d: Option<glow::UniformLocation>,
    u_time: Option<glow::UniformLocation>,
    u_s: Option<glow::UniformLocation>,
    u_reduced: Option<glow::UniformLocation>,
    u_tension: Option<glow::UniformLocation>,
}

fn compile(gl: &glow::Context, kind: u32, source: &str) -> Result<glow::Shader, String> {
    // SAFETY: 在本浮层的当前 GL 上下文内创建并编译着色器，失败即回收。
    unsafe {
        let shader = gl.create_shader(kind)?;
        gl.shader_source(shader, source);
        gl.compile_shader(shader);
        if gl.get_shader_compile_status(shader) {
            Ok(shader)
        } else {
            let log = gl.get_shader_info_log(shader);
            gl.delete_shader(shader);
            Err(log)
        }
    }
}

fn build_pipeline(gl: &glow::Context) -> Result<Pipeline, String> {
    let quad = build_quad_program(gl, FRAG_BODY)?;
    let program = quad.program;
    // SAFETY: 在本浮层的当前 GL 上下文中查询刚链接程序的 uniform 位置。
    let u = |name: &str| unsafe { gl.get_uniform_location(program, name) };
    Ok(Pipeline {
        program,
        vao: quad.vao,
        _vbo: quad.vbo,
        u_res: u("uRes"),
        u_anchor: u("uAnchor"),
        u_cursor: u("uCursor"),
        u_normal: u("uNormal"),
        u_edge_d: u("uEdgeD"),
        u_time: u("uTime"),
        u_s: u("uS"),
        u_reduced: u("uReduced"),
        u_tension: u("uTension"),
    })
}

/// 画一个全屏矩形的程序（共用顶点着色器 + 给定片元着色器主体）。
pub(super) struct QuadProgram {
    pub(super) program: glow::Program,
    pub(super) vao: glow::VertexArray,
    pub(super) vbo: glow::Buffer,
}

pub(super) fn build_quad_program(
    gl: &glow::Context,
    frag_body: &str,
) -> Result<QuadProgram, String> {
    let version = egui_glow::ShaderVersion::get(gl);
    if !version.is_new_shader_interface() {
        return Err(format!("GLSL 版本过低：{version:?}"));
    }
    let header = if version.is_embedded() {
        "#version 300 es\nprecision highp float;\n"
    } else {
        "#version 140\n"
    };
    let vert = compile(gl, glow::VERTEX_SHADER, &format!("{header}{VERT_BODY}"))?;
    let frag = match compile(gl, glow::FRAGMENT_SHADER, &format!("{header}{frag_body}")) {
        Ok(frag) => frag,
        Err(error) => {
            // SAFETY: vert 刚由本函数创建，链接前失败须释放。
            unsafe { gl.delete_shader(vert) };
            return Err(error);
        }
    };
    // SAFETY: 在本浮层的当前 GL 上下文中链接程序并建立单个全屏三角形对的 VAO/VBO；
    // 每个失败分支都回收已创建的对象。
    unsafe {
        let program = gl.create_program().inspect_err(|_| {
            gl.delete_shader(vert);
            gl.delete_shader(frag);
        })?;
        gl.attach_shader(program, vert);
        gl.attach_shader(program, frag);
        gl.link_program(program);
        gl.detach_shader(program, vert);
        gl.detach_shader(program, frag);
        gl.delete_shader(vert);
        gl.delete_shader(frag);
        if !gl.get_program_link_status(program) {
            let log = gl.get_program_info_log(program);
            gl.delete_program(program);
            return Err(log);
        }
        let vao = gl
            .create_vertex_array()
            .inspect_err(|_| gl.delete_program(program))?;
        let vbo = gl.create_buffer().inspect_err(|_| {
            gl.delete_vertex_array(vao);
            gl.delete_program(program);
        })?;
        let quad: [f32; 12] = [
            -1.0, -1.0, 1.0, -1.0, -1.0, 1.0, -1.0, 1.0, 1.0, -1.0, 1.0, 1.0,
        ];
        let bytes: &[u8] =
            std::slice::from_raw_parts(quad.as_ptr().cast::<u8>(), std::mem::size_of_val(&quad));
        gl.bind_vertex_array(Some(vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STATIC_DRAW);
        if let Some(loc) = gl.get_attrib_location(program, "aPos") {
            gl.enable_vertex_attrib_array(loc);
            gl.vertex_attrib_pointer_f32(loc, 2, glow::FLOAT, false, 8, 0);
        }
        gl.bind_vertex_array(None);
        Ok(QuadProgram { program, vao, vbo })
    }
}

/// Windows 的透明窗口由 DWM 按帧缓冲 alpha 合成：WGL 往往不报告透明能力
/// （`supports_transparency()` 为 None），只要像素格式带 8 位 alpha 即可。
const COMPOSITOR_ALPHA: bool = cfg!(target_os = "windows");

/// GL 配置的透明可用度：2 = 明确支持透明；1 = 未报告/不报告但有 8 位 alpha 且由
/// 合成器按 alpha 合成（Windows），或未报告但有 alpha；0 = 不可用。
fn transparency_rank(supports: Option<bool>, alpha_bits: u8, compositor_alpha: bool) -> u8 {
    match supports {
        Some(true) => 2,
        _ if alpha_bits < 8 => 0,
        Some(false) if !compositor_alpha => 0,
        _ => 1,
    }
}

/// 平台坐标是否为物理像素（Windows）。macOS 为逻辑点。
const PHYSICAL_COORDS: bool = cfg!(target_os = "windows");

#[derive(Debug, Default, Clone, Copy)]
struct FrameStats {
    frames: u32,
    draw_total_ms: f64,
    draw_max_ms: f64,
}

pub(super) struct CrossingOverlay {
    window: Window,
    gl_context: glutin::context::PossiblyCurrentContext,
    gl_surface: glutin::surface::Surface<glutin::surface::WindowSurface>,
    gl: glow::Context,
    pipeline: Pipeline,
    started: Option<Instant>,
    placement: Option<OverlayPlacement>,
    /// 落点（平台坐标）。
    anchor: (f64, f64),
    reduced_motion: bool,
    /// Phase 3 边缘推挤蓄力目标值与平滑当前值（0.0 = 无蓄力）。
    tension_target: f32,
    tension_cur: f32,
    /// 下一帧到期时间；None 表示没有动画在播放。
    next_frame_at: Option<Instant>,
    #[cfg(target_os = "windows")]
    frame_interval: Duration,
    /// 已请求重绘、尚未收到 RedrawRequested：期间不再请求，也不让事件循环空转。
    redraw_pending: bool,
    /// 上次请求的窗口尺寸，尺寸不变时不再触发 resize。
    requested_size: Option<(f64, f64)>,
    /// 本次动画的帧统计（动画结束时写一行日志）。
    stats: FrameStats,
    /// 演示/截图用环境变量，启动时读一次。
    demo_freeze: Option<f32>,
    demo_cursor: bool,
}

impl CrossingOverlay {
    /// 创建隐藏的透明浮层窗口与它自己的 GL 上下文。
    ///
    /// # Safety
    /// 调用 glutin 的 GL 上下文/表面创建 FFI；入参均为本函数构造的合法句柄。
    /// 返回后当前 GL 上下文是浮层的，调用方须在绘制主窗口前切回主窗口上下文。
    pub(super) unsafe fn new(event_loop: &ActiveEventLoop) -> Result<Self, String> {
        // SAFETY: 见本函数约定。
        let GlWindow {
            window,
            gl_context,
            gl_surface,
            gl,
        } = unsafe { create_gl_window(event_loop, "Fesilent Mouse 穿越提示", (DEPTH, ALONG))? };
        let pipeline = build_pipeline(&gl)?;
        log_gl_renderer(&gl, "穿越提示浮层");
        Ok(Self {
            window,
            gl_context,
            gl_surface,
            gl,
            pipeline,
            started: None,
            placement: None,
            anchor: (0.0, 0.0),
            reduced_motion: false,
            tension_target: 0.0,
            tension_cur: 0.0,
            next_frame_at: None,
            #[cfg(target_os = "windows")]
            frame_interval: FRAME_INTERVAL,
            redraw_pending: false,
            requested_size: None,
            stats: FrameStats::default(),
            demo_freeze: std::env::var("FESILENT_DEMO_FREEZE")
                .ok()
                .and_then(|v| v.parse::<f32>().ok()),
            demo_cursor: std::env::var_os("FESILENT_DEMO_CROSSING").is_some(),
        })
    }

    pub(super) fn id(&self) -> WindowId {
        self.window.id()
    }

    /// 在落点 `(x, y)`（平台坐标）开始一次动画。
    pub(super) fn trigger(&mut self, x: f64, y: f64, reduced_motion: bool) {
        let monitors: Vec<(Area, f64)> = self
            .window
            .available_monitors()
            .map(|m| {
                let sf = m.scale_factor();
                let pos = m.position();
                let size = m.size();
                let unit = if PHYSICAL_COORDS { 1.0 } else { sf };
                (
                    Area {
                        x: f64::from(pos.x) / unit,
                        y: f64::from(pos.y) / unit,
                        w: f64::from(size.width) / unit,
                        h: f64::from(size.height) / unit,
                    },
                    sf,
                )
            })
            .collect();
        let Some(placement) = place_overlay(x, y, &monitors, ALONG, DEPTH, PHYSICAL_COORDS) else {
            return;
        };
        let rect = placement.window;
        // 尺寸只在换到不同缩放的显示器或贴边方向变化时才改，避免每次触发都走 resize。
        let resize = self.requested_size != Some((rect.w, rect.h));
        if PHYSICAL_COORDS {
            self.window
                .set_outer_position(winit::dpi::PhysicalPosition::new(rect.x, rect.y));
            if resize {
                let _ = self
                    .window
                    .request_inner_size(winit::dpi::PhysicalSize::new(rect.w, rect.h));
            }
        } else {
            self.window
                .set_outer_position(winit::dpi::LogicalPosition::new(rect.x, rect.y));
            if resize {
                let _ = self
                    .window
                    .request_inner_size(winit::dpi::LogicalSize::new(rect.w, rect.h));
            }
        }
        self.requested_size = Some((rect.w, rect.h));
        #[cfg(target_os = "windows")]
        {
            // 跨屏定位后只查询一次，避免每帧枚举显示模式。
            let rate = self
                .window
                .current_monitor()
                .and_then(|monitor| monitor.refresh_rate_millihertz());
            self.frame_interval = windows_interval(rate, reduced_motion);
        }
        if self.started.is_some() {
            // 上一次动画被新的穿越打断，先把它的统计写出来。
            self.log_stats("interrupted");
        }
        let now = Instant::now();
        self.placement = Some(placement);
        self.anchor = (x, y);
        self.reduced_motion = reduced_motion;
        self.tension_target = 0.0;
        self.tension_cur = 0.0;
        self.started = Some(now);
        self.stats = FrameStats::default();
        self.next_frame_at = Some(now);
        show_native(&self.window);
    }

    /// 更新边缘推挤蓄力光弧（Phase 3）；`tension <= 0.01` 时弹性回缩隐藏。
    pub(super) fn set_tension(&mut self, x: f64, y: f64, tension: f32, reduced_motion: bool) {
        if self.started.is_some() {
            // 突破动画播放中时不打断，蓄力自然交棒给突破动画。
            return;
        }
        let target = tension.clamp(0.0, 1.0);
        self.reduced_motion = reduced_motion;
        if target <= 0.01 {
            self.tension_target = 0.0;
            if self.tension_cur > 0.01 {
                self.next_frame_at = Some(Instant::now());
            }
            return;
        }
        let monitors: Vec<(Area, f64)> = self
            .window
            .available_monitors()
            .map(|m| {
                let sf = m.scale_factor();
                let pos = m.position();
                let size = m.size();
                let unit = if PHYSICAL_COORDS { 1.0 } else { sf };
                (
                    Area {
                        x: f64::from(pos.x) / unit,
                        y: f64::from(pos.y) / unit,
                        w: f64::from(size.width) / unit,
                        h: f64::from(size.height) / unit,
                    },
                    sf,
                )
            })
            .collect();
        let Some(placement) = place_overlay(x, y, &monitors, ALONG, DEPTH, PHYSICAL_COORDS) else {
            return;
        };
        let rect = placement.window;
        let resize = self.requested_size != Some((rect.w, rect.h));
        let need_move = self.placement.map(|p| p.window) != Some(rect);
        if need_move {
            if PHYSICAL_COORDS {
                self.window
                    .set_outer_position(winit::dpi::PhysicalPosition::new(rect.x, rect.y));
                if resize {
                    let _ = self
                        .window
                        .request_inner_size(winit::dpi::PhysicalSize::new(rect.w, rect.h));
                }
            } else {
                self.window
                    .set_outer_position(winit::dpi::LogicalPosition::new(rect.x, rect.y));
                if resize {
                    let _ = self
                        .window
                        .request_inner_size(winit::dpi::LogicalSize::new(rect.w, rect.h));
                }
            }
            self.requested_size = Some((rect.w, rect.h));
        }
        let was_idle = self.tension_cur <= 0.01 && self.tension_target <= 0.01;
        self.placement = Some(placement);
        self.anchor = (x, y);
        self.tension_target = target;
        self.next_frame_at = Some(Instant::now());
        if was_idle {
            show_native(&self.window);
        }
    }

    /// 下一帧已到期且尚未请求重绘。
    pub(super) fn frame_due(&self, now: Instant) -> bool {
        !self.redraw_pending && self.next_frame_at.is_some_and(|due| now >= due)
    }

    /// 请求一次重绘（到期时由事件循环调用）。
    #[cfg(not(target_os = "windows"))]
    pub(super) fn request_frame(&mut self) {
        self.redraw_pending = true;
        self.window.request_redraw();
    }

    /// 事件循环应在何时醒来画下一帧；已请求重绘或没有动画时为 None。
    pub(super) fn next_wake(&self) -> Option<Instant> {
        if self.redraw_pending {
            None
        } else {
            self.next_frame_at
        }
    }

    fn log_stats(&self, outcome: &str) {
        let Some(started) = self.started else {
            return;
        };
        let s = self.stats;
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        let frames = s.frames.max(1);
        tracing::info!(
            target: "mouseshare::ui",
            outcome,
            frames = s.frames,
            elapsed_ms = format_args!("{elapsed_ms:.0}"),
            avg_interval_ms = format_args!("{:.1}", elapsed_ms / f64::from(frames)),
            avg_draw_ms = format_args!("{:.2}", s.draw_total_ms / f64::from(frames)),
            max_draw_ms = format_args!("{:.2}", s.draw_max_ms),
            "穿越提示动画帧统计"
        );
    }

    pub(super) fn resized(&self, size: winit::dpi::PhysicalSize<u32>) {
        self.gl_surface.resize(
            &self.gl_context,
            NonZeroU32::new(size.width).unwrap_or(NonZeroU32::MIN),
            NonZeroU32::new(size.height).unwrap_or(NonZeroU32::MIN),
        );
    }

    /// 绘制一帧；动画结束时隐藏浮层。`make_current` 为 false 时调用方保证浮层上下文
    /// 已是当前上下文。返回后当前 GL 上下文是浮层的。
    pub(super) fn draw(&mut self, make_current: bool) {
        self.redraw_pending = false;
        let tension_mode = self.started.is_none();
        let Some(placement) = self.placement else {
            self.next_frame_at = None;
            return;
        };
        let frame_start = Instant::now();
        let (t, u_tension) = if tension_mode {
            // 蓄力光弧平滑追帧与松手弹性回缩
            let speed = if self.tension_target > self.tension_cur {
                0.42
            } else {
                0.28
            };
            self.tension_cur += (self.tension_target - self.tension_cur) * speed;
            if self.tension_target <= 0.01 && self.tension_cur <= 0.015 {
                self.tension_cur = 0.0;
                self.next_frame_at = None;
                hide_native(&self.window);
                return;
            }
            (0.0_f32, self.tension_cur)
        } else {
            let Some(started) = self.started else {
                self.next_frame_at = None;
                return;
            };
            // 演示/截图用：FESILENT_DEMO_FREEZE=秒 把动画定格在该时刻（发布环境无此变量）。
            let t = self
                .demo_freeze
                .unwrap_or_else(|| started.elapsed().as_secs_f32());
            let duration = if self.reduced_motion {
                REDUCED_DURATION
            } else {
                DURATION
            };
            if t >= duration {
                self.log_stats("finished");
                self.started = None;
                self.next_frame_at = None;
                hide_native(&self.window);
                return;
            }
            (t, 0.0_f32)
        };
        #[cfg(target_os = "windows")]
        {
            if !(tension_mode
                && (self.tension_target - self.tension_cur).abs() < 0.008
                && self.tension_target > 0.01)
            {
                self.next_frame_at = Some(windows_next_frame(
                    self.next_frame_at.unwrap_or(frame_start),
                    frame_start,
                    self.frame_interval,
                ));
            }
        }
        if make_current && self.gl_context.make_current(&self.gl_surface).is_err() {
            #[cfg(not(target_os = "windows"))]
            {
                self.next_frame_at = Some(frame_start + FRAME_INTERVAL);
            }
            return;
        }
        let size = self.window.inner_size();
        let (w, h) = (size.width as f32, size.height as f32);
        let scale = self.window.scale_factor();
        let rect = placement.window;
        // 平台坐标 → 窗口内 GL 坐标（物理像素、左下原点）。
        let to_gl = |px: f64, py: f64| {
            let unit = if PHYSICAL_COORDS { 1.0 } else { scale };
            let lx = ((px - rect.x) * unit) as f32;
            let ly = ((py - rect.y) * unit) as f32;
            [lx, h - ly]
        };
        let anchor = to_gl(self.anchor.0, self.anchor.1);
        // 演示模式下真实光标不在落点，固定为落点稍向屏内处，便于单机查看效果。
        let cursor = if self.demo_cursor {
            let inward = 30.0 * scale as f32;
            match placement.edge {
                CrossedEdge::Left => [anchor[0] + inward, anchor[1]],
                CrossedEdge::Right => [anchor[0] - inward, anchor[1]],
                CrossedEdge::Top => [anchor[0], anchor[1] - inward],
                CrossedEdge::Bottom => [anchor[0], anchor[1] + inward],
            }
        } else {
            platform_cursor()
                .map(|(cx, cy)| to_gl(cx, cy))
                .unwrap_or(anchor)
        };
        let (normal, edge_d) = match placement.edge {
            CrossedEdge::Left => ([1.0, 0.0], 0.0),
            CrossedEdge::Right => ([-1.0, 0.0], -w),
            CrossedEdge::Top => ([0.0, -1.0], -h),
            CrossedEdge::Bottom => ([0.0, 1.0], 0.0),
        };
        let gl = &self.gl;
        let pipe = &self.pipeline;
        // SAFETY: 浮层上下文已设为当前；只设置视口、清屏并用本浮层的程序/VAO 画一个全屏矩形。
        unsafe {
            gl.viewport(0, 0, size.width as i32, size.height as i32);
            gl.disable(glow::BLEND);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.use_program(Some(pipe.program));
            gl.uniform_2_f32(pipe.u_res.as_ref(), w, h);
            gl.uniform_2_f32(pipe.u_anchor.as_ref(), anchor[0], anchor[1]);
            gl.uniform_2_f32(pipe.u_cursor.as_ref(), cursor[0], cursor[1]);
            gl.uniform_2_f32(pipe.u_normal.as_ref(), normal[0], normal[1]);
            gl.uniform_1_f32(pipe.u_edge_d.as_ref(), edge_d);
            gl.uniform_1_f32(pipe.u_time.as_ref(), t);
            gl.uniform_1_f32(pipe.u_s.as_ref(), scale as f32);
            gl.uniform_1_f32(
                pipe.u_reduced.as_ref(),
                if self.reduced_motion { 1.0 } else { 0.0 },
            );
            gl.uniform_1_f32(pipe.u_tension.as_ref(), u_tension);
            gl.bind_vertex_array(Some(pipe.vao));
            gl.draw_arrays(glow::TRIANGLES, 0, 6);
            gl.bind_vertex_array(None);
            gl.use_program(None);
        }
        let _ = self.gl_surface.swap_buffers(&self.gl_context);
        let draw_ms = frame_start.elapsed().as_secs_f64() * 1000.0;
        if !tension_mode {
            self.stats.frames += 1;
            self.stats.draw_total_ms += draw_ms;
            self.stats.draw_max_ms = self.stats.draw_max_ms.max(draw_ms);
        }
        // 下一帧按本帧开始时间排期；蓄力静止时停止空转，松手或移动时自动继续动画。
        if tension_mode
            && (self.tension_target - self.tension_cur).abs() < 0.008
            && self.tension_target > 0.01
        {
            self.next_frame_at = None;
        } else {
            #[cfg(not(target_os = "windows"))]
            {
                self.next_frame_at = Some(frame_start + FRAME_INTERVAL);
            }
        }
    }
}

/// 一个透明、置顶、鼠标穿透、不激活的 GL 窗口及其上下文（穿越提示与拖放图标共用）。
pub(super) struct GlWindow {
    pub(super) window: Window,
    pub(super) gl_context: glutin::context::PossiblyCurrentContext,
    pub(super) gl_surface: glutin::surface::Surface<glutin::surface::WindowSurface>,
    pub(super) gl: glow::Context,
}

/// 创建隐藏的透明浮层窗口与它自己的 GL 上下文（鼠标穿透，用于穿越提示与拖放图标）。
///
/// # Safety
/// 调用 glutin 的 GL 上下文/表面创建 FFI；入参均为本函数构造的合法句柄。
/// 返回后当前 GL 上下文是新窗口的。
pub(super) unsafe fn create_gl_window(
    event_loop: &ActiveEventLoop,
    title: &str,
    size: (f64, f64),
) -> Result<GlWindow, String> {
    // SAFETY: 转发给内部实现，所有句柄合法性约定一致。
    unsafe { create_gl_window_inner(event_loop, title, size, false) }
}

/// 创建隐藏的可交互透明胶囊窗口与它自己的 GL 上下文（接受悬停与点击，用于顶部状态胶囊）。
///
/// # Safety
/// 同 [`create_gl_window`]。
pub(super) unsafe fn create_capsule_gl_window(
    event_loop: &ActiveEventLoop,
    title: &str,
    size: (f64, f64),
) -> Result<GlWindow, String> {
    // SAFETY: 转发给内部实现，所有句柄合法性约定一致。
    unsafe { create_gl_window_inner(event_loop, title, size, true) }
}

unsafe fn create_gl_window_inner(
    event_loop: &ActiveEventLoop,
    title: &str,
    size: (f64, f64),
    interactive: bool,
) -> Result<GlWindow, String> {
    let attrs = Window::default_attributes()
        .with_title(title)
        .with_decorations(false)
        .with_resizable(false)
        .with_transparent(true)
        .with_visible(false)
        .with_active(false)
        .with_window_level(WindowLevel::AlwaysOnTop)
        .with_inner_size(winit::dpi::LogicalSize::new(size.0, size.1));
    #[cfg(target_os = "windows")]
    let attrs = {
        use winit::platform::windows::WindowAttributesExtWindows as _;
        attrs.with_skip_taskbar(true)
    };
    let template = glutin::config::ConfigTemplateBuilder::new()
        .with_alpha_size(8)
        .with_depth_size(0)
        .with_stencil_size(0)
        .with_transparency(true);
    let (window, config) = glutin_winit::DisplayBuilder::new()
        .with_preference(glutin_winit::ApiPreference::FallbackEgl)
        .with_window_attributes(Some(attrs.clone()))
        .build(event_loop, template, |configs| {
            // 选透明能力最好的配置；并列时保持 glutin 给出的顺序（max_by_key 取最后一个，故用 rev）。
            let configs: Vec<_> = configs.collect();
            configs
                .into_iter()
                .rev()
                .max_by_key(|c| {
                    transparency_rank(c.supports_transparency(), c.alpha_size(), COMPOSITOR_ALPHA)
                })
                .unwrap_or_else(|| unreachable!("glutin 保证候选非空"))
        })
        .map_err(|e| format!("浮层 GL 配置失败：{e}"))?;
    if transparency_rank(
        config.supports_transparency(),
        config.alpha_size(),
        COMPOSITOR_ALPHA,
    ) == 0
    {
        return Err(format!(
            "无可用的透明 GL 配置（transparency={:?}, alpha={}）",
            config.supports_transparency(),
            config.alpha_size()
        ));
    }
    let display = config.display();
    let window = match window {
        Some(window) => window,
        None => glutin_winit::finalize_window(event_loop, attrs, &config)
            .map_err(|e| format!("创建浮层窗口失败：{e}"))?,
    };
    let raw = window
        .window_handle()
        .map_err(|e| format!("取浮层句柄失败：{e}"))?
        .as_raw();
    let ctx_attrs = glutin::context::ContextAttributesBuilder::new().build(Some(raw));
    let fallback = glutin::context::ContextAttributesBuilder::new()
        .with_context_api(glutin::context::ContextApi::Gles(None))
        .build(Some(raw));
    // SAFETY: config/raw 句柄由上方合法构造；失败回退 GLES。
    let not_current = unsafe {
        display
            .create_context(&config, &ctx_attrs)
            .or_else(|_| display.create_context(&config, &fallback))
            .map_err(|e| format!("创建浮层 GL 上下文失败：{e}"))?
    };
    let (w, h): (u32, u32) = window.inner_size().into();
    let surf_attrs =
        glutin::surface::SurfaceAttributesBuilder::<glutin::surface::WindowSurface>::new().build(
            raw,
            NonZeroU32::new(w).unwrap_or(NonZeroU32::MIN),
            NonZeroU32::new(h).unwrap_or(NonZeroU32::MIN),
        );
    // SAFETY: surf_attrs 引用 window 的合法句柄，window 与 surface 同生命周期（同属本结构）。
    let gl_surface = unsafe {
        display
            .create_window_surface(&config, &surf_attrs)
            .map_err(|e| format!("创建浮层 GL 表面失败：{e}"))?
    };
    let gl_context = not_current
        .make_current(&gl_surface)
        .map_err(|e| format!("激活浮层 GL 上下文失败：{e}"))?;
    // Windows 由浮层自己定时，交换缓冲不再等垂直同步，避免阻塞 UI 线程；
    // macOS 保持垂直同步。
    let interval = if cfg!(target_os = "windows") {
        glutin::surface::SwapInterval::DontWait
    } else {
        glutin::surface::SwapInterval::Wait(NonZeroU32::MIN)
    };
    let _ = gl_surface.set_swap_interval(&gl_context, interval);
    // SAFETY: 用本浮层 glutin display 的 proc 加载器构造 glow 上下文（当前上下文即本浮层）。
    let gl = unsafe {
        glow::Context::from_loader_function(|s| {
            std::ffi::CString::new(s)
                .map(|c| display.get_proc_address(&c))
                .unwrap_or(std::ptr::null())
        })
    };
    if interactive {
        configure_capsule_native(&window);
    } else {
        let _ = window.set_cursor_hittest(false);
        configure_native(&window);
    }
    Ok(GlWindow {
        window,
        gl_context,
        gl_surface,
        gl,
    })
}

fn configure_capsule_native(window: &Window) {
    #[cfg(target_os = "macos")]
    {
        use winit::raw_window_handle::RawWindowHandle;
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::AppKit(appkit) = handle.as_raw()
        {
            ms_platform_macos::window::configure_capsule(appkit.ns_view.as_ptr());
        }
    }
    #[cfg(target_os = "windows")]
    {
        use winit::raw_window_handle::RawWindowHandle;
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::Win32(win32) = handle.as_raw()
        {
            ms_platform_windows::window::configure_capsule(win32.hwnd.get());
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = window;
    }
}

/// 记录 GL 上下文所在显卡，排查双显卡机器上的跨显卡拷贝。
pub(super) fn log_gl_renderer(gl: &glow::Context, which: &str) {
    // SAFETY: 调用方保证 gl 对应的上下文是当前上下文；只读取驱动字符串。
    let (vendor, renderer) = unsafe {
        (
            gl.get_parameter_string(glow::VENDOR),
            gl.get_parameter_string(glow::RENDERER),
        )
    };
    tracing::info!(target: "mouseshare::ui", which, %vendor, %renderer, "GL 显卡");
}

pub(super) fn platform_cursor() -> Option<(f64, f64)> {
    #[cfg(target_os = "macos")]
    {
        ms_platform_macos::window::cursor_position()
    }
    #[cfg(target_os = "windows")]
    {
        ms_platform_windows::window::cursor_position()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

pub(super) fn configure_native(window: &Window) {
    use winit::raw_window_handle::RawWindowHandle;
    let Ok(handle) = window.window_handle() else {
        return;
    };
    match handle.as_raw() {
        #[cfg(target_os = "macos")]
        RawWindowHandle::AppKit(appkit) => {
            ms_platform_macos::window::configure_overlay(appkit.ns_view.as_ptr());
        }
        #[cfg(target_os = "windows")]
        RawWindowHandle::Win32(win) => {
            ms_platform_windows::window::configure_overlay(win.hwnd.get());
        }
        _ => {}
    }
}

/// 显示但不激活：mac 用 orderFrontRegardless，Windows 用 SW_SHOWNOACTIVATE。
pub(super) fn show_native(window: &Window) {
    use winit::raw_window_handle::RawWindowHandle;
    let Ok(handle) = window.window_handle() else {
        return;
    };
    match handle.as_raw() {
        #[cfg(target_os = "macos")]
        RawWindowHandle::AppKit(appkit) => {
            ms_platform_macos::window::order_front_without_focus(appkit.ns_view.as_ptr());
        }
        #[cfg(target_os = "windows")]
        RawWindowHandle::Win32(win) => {
            ms_platform_windows::window::show_overlay(win.hwnd.get());
        }
        _ => window.set_visible(true),
    }
}

pub(super) fn hide_native(window: &Window) {
    use winit::raw_window_handle::RawWindowHandle;
    let Ok(handle) = window.window_handle() else {
        return;
    };
    match handle.as_raw() {
        #[cfg(target_os = "macos")]
        RawWindowHandle::AppKit(appkit) => {
            ms_platform_macos::window::order_out(appkit.ns_view.as_ptr());
        }
        #[cfg(target_os = "windows")]
        RawWindowHandle::Win32(win) => {
            ms_platform_windows::window::hide_overlay(win.hwnd.get());
        }
        _ => window.set_visible(false),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn screens() -> Vec<(Area, f64)> {
        vec![
            (
                Area {
                    x: 0.0,
                    y: 0.0,
                    w: 1920.0,
                    h: 1080.0,
                },
                1.0,
            ),
            (
                Area {
                    x: 1920.0,
                    y: 0.0,
                    w: 1280.0,
                    h: 800.0,
                },
                2.0,
            ),
        ]
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_crossing_refresh_and_fallback() {
        assert_eq!(windows_interval(None, false), FRAME_INTERVAL);
        assert_eq!(windows_interval(Some(0), false), FRAME_INTERVAL);
        assert_eq!(windows_interval(Some(120_000), true), FRAME_INTERVAL);
        assert_eq!(windows_interval(Some(60_000), false).as_micros(), 16_666);
        assert_eq!(windows_interval(Some(120_000), false).as_micros(), 8_333);
        assert_eq!(windows_interval(Some(240_000), false).as_micros(), 6_060);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_crossing_does_not_drift_or_burst() {
        let interval = windows_interval(Some(120_000), false);
        let start = Instant::now();
        let mut due = start;
        for _ in 0..162 {
            let now = due + Duration::from_micros(450);
            due = windows_next_frame(due, now, interval);
        }
        assert_eq!(due, start + interval * 162);
        let late = due + Duration::from_millis(100);
        assert_eq!(windows_next_frame(due, late, interval), late + interval);
    }

    #[test]
    fn 左边入屏_浮层贴左边且沿边以落点居中() {
        let p = place_overlay(4.0, 540.0, &screens(), 320.0, 260.0, false).unwrap();
        assert_eq!(p.edge, CrossedEdge::Left);
        assert_eq!(p.window.x, 0.0);
        assert_eq!(p.window.w, 260.0);
        assert_eq!(p.window.y, 540.0 - 160.0);
    }

    #[test]
    fn 靠角落时浮层收在显示器内() {
        let p = place_overlay(1915.0, 10.0, &screens(), 320.0, 260.0, false).unwrap();
        assert_eq!(p.edge, CrossedEdge::Right);
        assert_eq!(p.window.x, 1920.0 - 260.0);
        assert_eq!(p.window.y, 0.0, "顶端不越出显示器");
    }

    #[test]
    fn 上下边按最近的边判断() {
        let top = place_overlay(2500.0, 3.0, &screens(), 320.0, 260.0, false).unwrap();
        assert_eq!(top.edge, CrossedEdge::Top);
        assert_eq!((top.window.y, top.window.h), (0.0, 260.0));
        let bottom = place_overlay(900.0, 1078.0, &screens(), 320.0, 260.0, false).unwrap();
        assert_eq!(bottom.edge, CrossedEdge::Bottom);
        assert_eq!(bottom.window.y, 1080.0 - 260.0);
    }

    #[test]
    fn 物理像素坐标按显示器缩放放大尺寸() {
        let p = place_overlay(3199.0, 400.0, &screens(), 320.0, 260.0, true).unwrap();
        assert_eq!(p.edge, CrossedEdge::Right);
        assert_eq!(p.window.w, 520.0);
        assert_eq!(p.scale, 2.0);
    }

    #[test]
    fn 透明配置判定_wgl未报告但有alpha时可用() {
        // 明确支持透明的配置最优先
        assert_eq!(transparency_rank(Some(true), 0, false), 2);
        // WGL：不报告透明能力，但 8 位 alpha + DWM 合成 → 可用
        assert_eq!(transparency_rank(None, 8, true), 1);
        assert_eq!(transparency_rank(Some(false), 8, true), 1);
        // 没有 alpha 通道一定不可用
        assert_eq!(transparency_rank(None, 0, true), 0);
        // 非合成器平台明确不支持透明 → 不可用；未报告但有 alpha → 可尝试
        assert_eq!(transparency_rank(Some(false), 8, false), 0);
        assert_eq!(transparency_rank(None, 8, false), 1);
    }

    #[test]
    fn 落点不在任何显示器时取最近的() {
        let p = place_overlay(-30.0, 500.0, &screens(), 320.0, 260.0, false).unwrap();
        assert_eq!(p.edge, CrossedEdge::Left);
        assert!(place_overlay(0.0, 0.0, &[], 320.0, 260.0, false).is_none());
    }
}
