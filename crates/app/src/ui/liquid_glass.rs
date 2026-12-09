//! 原生 OpenGL (`glow`) 液态玻璃光学与弹性物理引擎。
//!
//! 移植自 `bilalgursen/liquid-glass` (MIT) 的 WebGL2 光学透镜着色器与阻尼弹簧系统：
//! - 实时从当前帧缓冲截取控件下方背景 (`glCopyTexImage2D` + 硬件 Mipmap 链)，零 DOM 抓取开销；
//! - 圆角矩形距离场 (SDF) + `melt` 平滑并集 (Metaball 水滴分离融合与相邻按钮液态粘连 Cohesion)；
//! - 真实边缘斜面高度场法线、Snell 折射偏移、中心放大、RGB 色散 (`dispersion`) 与黄金角螺旋毛玻璃模糊；
//! - 朝向光标偏转的 Fresnel 冷暖边缘高光、底部暖色焦散 (`caustic`)、按压白光 (`uLight`) 与双层玻璃投影；
//! - 静止零开销 (Free at Rest)：仅在弹簧运动或指针交互期间请求重绘，静止后完全停帧；
//! - 自动适配系统「减弱动态效果」并在旧版 OpenGL / 无头测试环境下无感回退至矢量玻璃样式。

use std::collections::{HashMap, HashSet};
use std::ops::RangeInclusive;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use egui::{
    Align2, Color32, CursorIcon, FontId, Id, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2,
};
use egui_glow::glow::{self, HasContext as _};

/// 一维二阶阻尼弹簧状态 (`omega` = 自然角频率, `zeta` = 阻尼比；`1.0` 为临界阻尼)。
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Spring {
    pub x: f32,
    pub v: f32,
}

impl Spring {
    pub const fn new(x: f32) -> Self {
        Self { x, v: 0.0 }
    }

    /// 推进弹簧状态；返回 `true` 表示仍在运动，返回 `false` 表示已收敛静止。
    pub fn step(&mut self, target: f32, omega: f32, zeta: f32, dt: f32) -> bool {
        if dt <= 0.0 || !dt.is_finite() {
            return (self.x - target).abs() > 1e-4;
        }
        let dt = dt.min(0.064);
        let d = self.x - target;
        if zeta > 0.9995 {
            let b = self.v + omega * d;
            let e = (-omega * dt).exp();
            self.x = target + (d + b * dt) * e;
            self.v = (self.v - omega * b * dt) * e;
        } else {
            let zeta = zeta.clamp(0.05, 0.9995);
            let wd = omega * (1.0 - zeta * zeta).sqrt();
            let b = (self.v + zeta * omega * d) / wd;
            let e = (-zeta * omega * dt).exp();
            let cos = (wd * dt).cos();
            let sin = (wd * dt).sin();
            let x = (d * cos + b * sin) * e;
            self.x = target + x;
            self.v = e * wd * (b * cos - d * sin) - zeta * omega * x;
        }
        let tol = 5e-4 * target.abs().max(1.0);
        let settled = (self.x - target).abs() < tol && self.v.abs() < 0.005;
        if settled {
            self.x = target;
            self.v = 0.0;
        }
        !settled
    }

    pub fn snap(&mut self, target: f32) {
        self.x = target;
        self.v = 0.0;
    }
}

// 套件标准弹簧参数（与 bilalgursen/liquid-glass SPRINGS 保持一致）
pub(super) const PRESS_OMEGA: f32 = 16.0;
pub(super) const PRESS_ZETA: f32 = 0.60;
/// 悬停宽高异相低阻尼弹簧：产生真实水滴微颤感。
pub(super) const HOVER_X_OMEGA: f32 = 17.0;
pub(super) const HOVER_X_ZETA: f32 = 0.42;
pub(super) const HOVER_Y_OMEGA: f32 = 12.0;
pub(super) const HOVER_Y_ZETA: f32 = 0.34;
pub(super) const DROPLET_OUT_OMEGA: f32 = 6.5;
pub(super) const DROPLET_OUT_ZETA: f32 = 0.72;
pub(super) const DROPLET_IN_OMEGA: f32 = 13.5;
pub(super) const DROPLET_IN_ZETA: f32 = 0.70;

/// 橡皮筋阻尼映射：短距离近似 1:1 跟随，长距离渐近 `limit` 永不越界。
pub(super) fn rubber_band(offset: f32, limit: f32, resistance: f32) -> f32 {
    if limit <= 0.0 {
        return 0.0;
    }
    offset.signum() * limit * (1.0 - 1.0 / ((offset.abs() * resistance) / limit + 1.0))
}

/// 平滑最小距离场（Metaball 液态融合运算）。
#[cfg(test)]
pub(super) fn melt_sdf(a: f32, b: f32, k: f32) -> f32 {
    let k = k.max(1e-3);
    let h = (0.5 + 0.5 * (a - b) / k).clamp(0.0, 1.0);
    a * (1.0 - h) + b * h - k * h * (1.0 - h)
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn saturate(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

/// 光学透镜基础参数（对应 120 设计单位高度基准）。
#[derive(Clone, Copy, Debug)]
pub(super) struct GlassOptics {
    pub refraction: f32,
    pub rest_refraction: f32,
    pub bevel_width: f32,
    pub corner_radius: f32,
    pub magnification: f32,
    pub dispersion: f32,
    pub blur_center: f32,
    pub blur_edge: f32,
    pub frost_blur: f32,
    pub rim_intensity: f32,
    pub top_reflection: f32,
    pub inner_shading: f32,
    pub caustic_strength: f32,
    pub shadow_opacity: f32,
    pub shadow_softness: f32,
    pub shadow_offset: f32,
}

impl GlassOptics {
    pub const HERO_SLIDER: Self = Self {
        refraction: 37.0,
        rest_refraction: 6.0,
        bevel_width: 62.0,
        corner_radius: 126.0,
        magnification: 0.0,
        dispersion: 0.14,
        blur_center: 0.35,
        blur_edge: 2.2,
        frost_blur: 4.0,
        rim_intensity: 0.58,
        top_reflection: 0.30,
        inner_shading: 0.10,
        caustic_strength: 0.08,
        shadow_opacity: 0.12,
        shadow_softness: 34.0,
        shadow_offset: 22.0,
    };

    pub fn scaled(self, k: f32) -> Self {
        Self {
            refraction: self.refraction * k,
            rest_refraction: self.rest_refraction * k,
            bevel_width: self.bevel_width * k,
            shadow_softness: self.shadow_softness * k,
            shadow_offset: self.shadow_offset * k,
            ..self
        }
    }
}

/// 单帧传入 GPU 透镜着色器的完整几何与光学参数（设计单位 / 物理像素自动换算）。
#[derive(Clone, Copy, Debug)]
pub(super) struct LensDrawParams {
    /// 控件中心在 `canvas_rect` 内的逻辑坐标偏移（相对 `canvas_rect.min`，单位 pt）。
    pub center_pt: Vec2,
    /// 透镜半宽高（单位 pt）。
    pub half_pt: Vec2,
    /// 圆角半径（单位 pt）。
    pub radius_pt: f32,
    /// 斜面宽度（单位 pt）。
    pub bevel_pt: f32,
    /// 边缘折射偏移强度（单位 pt）。
    pub refract_pt: f32,
    /// 中心放大倍率 (`0.0` = 不放大，`0.22` = 放大镜效果)。
    pub mag: f32,
    /// RGB 色散分离系数。
    pub disp: f32,
    /// 中心与边缘 Mipmap 模糊层级。
    pub blur_c: f32,
    pub blur_e: f32,
    /// 黄金角螺旋毛玻璃高斯模糊半径（单位 pt，`0.0` = 关闭，弹窗/毛玻璃卡片开启）。
    pub blur_sigma_pt: f32,
    /// 磨砂/着色覆盖度 (`0.0` = 纯透明清澈玻璃，`1.0` = 完全磨砂实心)。
    pub frost: f32,
    pub frost_center: [f32; 3],
    pub frost_edge: [f32; 3],
    pub surface_rgb: [f32; 3],
    pub rim: f32,
    pub caustic: f32,
    pub inner: f32,
    pub top_refl: f32,
    pub shadow_opacity: f32,
    pub shadow_soft_pt: f32,
    pub shadow_off_pt: f32,
    pub stretch: Vec2,
    pub shift_pt: Vec2,
    /// 光标相对透镜中心的方向向量与混合权重。
    pub light_dir: Vec2,
    pub light_mix: f32,
    /// 按压点光源 `(offset_x_pt, offset_y_pt, radius_pt, intensity)`。
    pub press_light: [f32; 4],
    /// 主体水平回缩偏移（用于分离水滴时主体微让，单位 pt）。
    pub body_x_pt: f32,
    /// 可选分离/融合水滴 `(offset_x_pt, radius_pt, bridge_k_pt)`，`y <= 0` 表示无水滴。
    pub droplet_pt: [f32; 3],
    /// 相邻按钮液态粘连 (Cohesion)：最多记录 2 个邻近玻璃体 `(dx_pt, dy_pt, hx_pt, hy_pt)` 与 `(radius_pt, k_pt)`。
    pub near_count: usize,
    pub near_boxes_pt: [[f32; 4]; 2],
    pub near_shapes_pt: [[f32; 2]; 2],
    /// 整体可见透明度 (`0.0..=1.0`)。
    pub alpha: f32,
}

#[derive(Clone, Copy)]
struct MorphedOptics {
    half_pt: Vec2,
    radius_pt: f32,
    bevel_pt: f32,
    refract_pt: f32,
    mag: f32,
    disp: f32,
    blur_c: f32,
    blur_e: f32,
    frost: f32,
    rim: f32,
    caustic: f32,
    inner: f32,
    top_refl: f32,
    shadow_op: f32,
    shadow_soft_pt: f32,
    shadow_off_pt: f32,
}

/// 静止磨砂胶囊 → 按压/滑动清澈凸透镜的连续光学插值（对应 `pressedLens`）。
fn compute_morphed_optics(
    press: f32,
    rest_size_pt: Vec2,
    swollen_size_pt: Vec2,
    frost_at_rest: f32,
    optics: GlassOptics,
    unit_pt: f32,
) -> MorphedOptics {
    let p = press.clamp(-0.12, 1.15);
    let pc = saturate(press);
    let hx = lerp(rest_size_pt.x * 0.5, swollen_size_pt.x * 0.5, p).max(2.0);
    let hy = lerp(rest_size_pt.y * 0.5, swollen_size_pt.y * 0.5, p).max(2.0);
    let frost = (frost_at_rest * (1.0 - pc)).clamp(0.0, 1.0);
    let clear = 1.0 - frost;
    let max_r = hx.min(hy) - 0.5;
    MorphedOptics {
        half_pt: Vec2::new(hx, hy),
        radius_pt: lerp(rest_size_pt.y * 0.5, optics.corner_radius * unit_pt, pc)
            .min(max_r.max(1.0)),
        bevel_pt: lerp(rest_size_pt.y * 0.42, optics.bevel_width * unit_pt, pc).max(2.0 * unit_pt),
        refract_pt: lerp(optics.rest_refraction, optics.refraction, pc)
            * unit_pt
            * lerp(0.08, 1.0, clear),
        mag: optics.magnification * pc,
        disp: optics.dispersion * clear,
        blur_c: lerp(optics.blur_center, optics.frost_blur, frost),
        blur_e: lerp(optics.blur_edge, optics.frost_blur, frost),
        frost,
        rim: optics.rim_intensity * lerp(0.18, 1.0, clear),
        caustic: optics.caustic_strength * clear,
        inner: optics.inner_shading * lerp(0.15, 1.0, clear),
        top_refl: optics.top_reflection * lerp(0.15, 1.0, clear),
        shadow_op: optics.shadow_opacity * lerp(0.55, 1.0, pc) * lerp(0.35, 1.0, clear),
        shadow_soft_pt: (optics.shadow_softness * unit_pt * lerp(0.6, 1.0, pc)).max(1.5),
        shadow_off_pt: optics.shadow_offset * unit_pt * lerp(0.5, 1.0, pc),
    }
}

// ===================== OpenGL (`glow`) 渲染后端 =====================

const VERT_BODY: &str = r#"
in vec2 aPos;
in vec2 aUv;
out vec2 vUv;
void main() {
    vUv = aUv;
    gl_Position = vec4(aPos, 0.0, 1.0);
}
"#;

const FRAG_BODY: &str = r#"
uniform vec2 uSize;
uniform float uDevicePx;
uniform vec2 uCenter;
uniform vec2 uHalf;
uniform float uRadius;
uniform float uBevel;
uniform float uRefract;
uniform float uMag;
uniform float uDisp;
uniform float uBlurC;
uniform float uBlurE;
uniform float uBlurSigma;
uniform float uFrost;
uniform vec3 uFrostCenter;
uniform vec3 uFrostEdge;
uniform vec3 uSurface;
uniform float uRim;
uniform float uCaustic;
uniform float uInner;
uniform float uTopRefl;
uniform float uShOp;
uniform float uShSoft;
uniform float uShOff;
uniform vec2 uStretch;
uniform vec2 uShift;
uniform vec2 uLightDir;
uniform float uLightMix;
uniform vec4 uLight;
uniform float uBodyX;
uniform vec3 uDrop;
uniform int uNearCount;
uniform vec4 uNear0;
uniform vec4 uNear1;
uniform vec2 uNearShape0;
uniform vec2 uNearShape1;
uniform float uAlpha;
uniform sampler2D uBack;

in vec2 vUv;
out vec4 outColor;

float roundBox(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + vec2(r);
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

float melt(float a, float b, float k) {
    float kk = max(k, 0.001);
    float h = clamp(0.5 + 0.5 * (a - b) / kk, 0.0, 1.0);
    return mix(a, b, h) - kk * h * (1.0 - h);
}

float sceneSdf(vec2 pFromCenter) {
    vec2 local = pFromCenter / max(uStretch, vec2(0.05));
    float d = roundBox(local - vec2(uBodyX, 0.0), uHalf, uRadius);
    if (uDrop.y > 0.0) {
        float dd = length(local - vec2(uDrop.x, 0.0)) - uDrop.y;
        d = melt(dd, d, uDrop.z);
    }
    if (uNearCount > 0) {
        float dn0 = roundBox(pFromCenter - uNear0.xy, uNear0.zw, uNearShape0.x);
        d = melt(dn0, d, uNearShape0.y);
    }
    if (uNearCount > 1) {
        float dn1 = roundBox(pFromCenter - uNear1.xy, uNear1.zw, uNearShape1.x);
        d = melt(dn1, d, uNearShape1.y);
    }
    return d;
}

float bevelHeight(float d, float bevel) {
    float t = pow(clamp(-d / max(bevel, 0.5), 0.0, 1.0), 0.71428571);
    return sqrt(max(1.0 - (1.0 - t) * (1.0 - t), 0.0));
}

vec2 toTexUv(vec2 pxTopDown) {
    return clamp(
        vec2(pxTopDown.x / uSize.x, 1.0 - pxTopDown.y / uSize.y),
        vec2(0.001),
        vec2(0.999)
    );
}

vec3 sampleBack(vec2 pxTopDown, float lod) {
    vec4 c = textureLod(uBack, toTexUv(pxTopDown), max(lod, 0.0));
    return c.rgb + (1.0 - c.a) * uSurface;
}

vec3 sampleFrosted(vec2 pxTopDown, float sigma, float baseLod) {
    if (sigma <= 0.4) {
        return sampleBack(pxTopDown, baseLod);
    }
    float lod = max(log2(sigma * 0.65), baseLod);
    vec3 sum = vec3(0.0);
    float total = 0.0;
    for (int i = 0; i < 16; i++) {
        float f = float(i) + 0.5;
        float r = sqrt(f / 16.0) * 2.2 * sigma;
        float a = f * 2.39996323;
        float w = exp(-0.5 * (r * r) / (sigma * sigma));
        sum += sampleBack(pxTopDown + r * vec2(cos(a), sin(a)), lod) * w;
        total += w;
    }
    return sum / max(total, 0.0001);
}

void main() {
    vec2 px = vec2(vUv.x, 1.0 - vUv.y) * uSize;
    vec4 base = texture(uBack, vUv);

    vec2 rel = px - uCenter;
    float dist = sceneSdf(rel);
    float eps = max(uDevicePx * 0.85, 0.75);
    float dx = sceneSdf(rel + vec2(eps, 0.0)) - dist;
    float dy = sceneSdf(rel + vec2(0.0, eps)) - dist;
    vec2 sdfDir = normalize(vec2(dx, dy) + vec2(1e-6, 0.0));

    float h = bevelHeight(dist, uBevel);
    float hx = bevelHeight(dist + dx, uBevel);
    float hy = bevelHeight(dist + dy, uBevel);
    vec3 normal = normalize(vec3(-((vec2(hx - h, hy - h) / eps) * 26.0), 1.0));
    float depth = clamp(1.0 - h, 0.0, 1.0);
    float edge = smoothstep(uBevel * 0.42, 0.0, -dist);

    // Snell 边缘折射 + 中心放大 + RGB 色散
    vec2 refr = -sdfDir * uRefract * pow(edge, 1.6);
    vec2 origin = uCenter + uShift;
    vec2 magnified = rel / (uMag * h + 1.0);
    float disp = uDisp * 0.35;
    float lod = max(mix(uBlurC, uBlurE, pow(edge, 1.3)), 0.0);

    vec2 atR = origin + magnified + refr * (1.0 + disp);
    vec2 atG = origin + magnified + refr;
    vec2 atB = origin + magnified + refr * (1.0 - disp);

    vec3 glass;
    if (uBlurSigma > 0.4) {
        vec3 blurredG = sampleFrosted(atG, uBlurSigma, lod);
        vec3 sharpR = sampleBack(atR, lod + 0.6);
        vec3 sharpB = sampleBack(atB, lod + 0.6);
        glass = vec3(
            mix(blurredG.r, sharpR.r, edge * 0.55),
            blurredG.g,
            mix(blurredG.b, sharpB.b, edge * 0.55)
        );
    } else {
        glass = vec3(
            sampleBack(atR, lod).r,
            sampleBack(atG, lod).g,
            sampleBack(atB, lod).b
        );
    }

    // 顶部柔和环境反光微压暗
    float nx = clamp(rel.x / max(uHalf.x, 1.0), -1.0, 1.0);
    float ny = clamp(rel.y / max(uHalf.y, 1.0), -1.0, 1.0);
    vec3 topFactor = clamp(
        vec3(1.0) - vec3(1.0, 1.0, 0.74) * (((smoothstep(0.75, -0.05, ny) * (nx * -0.12 + 1.0)) * uTopRefl * 0.55) + 0.015),
        vec3(0.0),
        vec3(1.0)
    );
    glass *= pow(topFactor, vec3(0.45454545));

    // 静止磨砂/着色层混合
    glass = mix(glass, mix(uFrostCenter, uFrostEdge, pow(depth, 1.6)), uFrost);

    // 三段式斜面内阴影
    float up = clamp(-sdfDir.y, 0.0, 1.0);
    float left = clamp(-sdfDir.x, 0.0, 1.0);
    float right = clamp(sdfDir.x, 0.0, 1.0);
    float down = clamp(sdfDir.y, 0.0, 1.0);
    glass *= pow(clamp(1.0 - smoothstep(uBevel * -0.19, uBevel * -0.024, dist) * (up + left * 0.6 + right * 0.3 + down * 0.15) * uInner * 2.1, 0.0, 1.0), 0.45454545);
    glass *= pow(clamp(1.0 - smoothstep(uBevel * -0.73, uBevel * -0.13, dist) * left * uInner * 1.8, 0.0, 1.0), 0.45454545);
    float bandExp = exp(-pow((dist + uBevel * 0.45) / max(uBevel * 0.26, 0.5), 2.0));
    glass *= pow(clamp(1.0 - bandExp * (right * 0.9 + up * 0.5 + left * 0.4 + down * 0.3) * uInner * 1.4, 0.0, 1.0), 0.45454545);

    // 朝向光标微倾 (0.4) 的冷暖 Fresnel 边缘高光
    float lightCos = dot(sdfDir, uLightDir);
    float facing = clamp(lightCos, 0.0, 1.0);
    float away = clamp(-lightCos, 0.0, 1.0);
    float lean = uLightMix * 0.4;
    vec3 rimCol = mix(
        vec3(1.0),
        mix(vec3(0.84, 0.91, 1.08), vec3(1.16, 0.96, 0.80), smoothstep(0.1, -0.5, nx)),
        down * 0.55
    );
    rimCol = mix(rimCol, vec3(0.24, 0.62, 1.18), mix(left, away, lean) * 0.72);
    float rimW = max(uDevicePx * 1.15, 1.0);
    float studioRim = pow(right, 2.0) * exp(-pow(ny * 1.1, 2.0)) * 0.88 + pow(down, 2.0) * 0.22 + pow(left, 2.0) * 0.55 + pow(up, 2.0) * 0.38;
    float cursorRim = pow(facing, 2.0) * 0.92 + pow(away, 2.0) * 0.52;
    float rimLine = smoothstep(rimW * 1.65, 0.0, abs(dist + rimW * 1.55)) * mix(studioRim, cursorRim, lean) * uRim;
    float fresnel = pow(clamp(1.0 - normal.z, 0.0, 1.0), 5.0) * mix(right + up * 0.5, facing, lean) * 0.035;
    glass += rimCol * (rimLine + fresnel);

    // 底部暖色焦散
    glass += vec3(1.0, 0.93, 0.87) * (smoothstep(0.70, 0.98, depth) * down * uCaustic);

    // 按压白光点光源
    if (uLight.w > 0.001) {
        float lightFalloff = max(1.0 - length(rel - uLight.xy) / max(uLight.z, 1.0), 0.0);
        glass = mix(glass, vec3(1.0), uLight.w * lightFalloff * lightFalloff);
    }

    // 1px 抗锯齿边缘遮罩
    float aa = max(fwidth(dist), 0.65);
    float mask = smoothstep(aa, -aa, dist) * uAlpha;

    // 双层柔和玻璃投影（紧贴边缘 + 漫射），并在画布四周 12px 内平滑归零以彻底消除接缝
    float dNear = sceneSdf(rel - vec2(0.0, uShOff));
    float dFar = sceneSdf(rel - vec2(0.0, uShOff * 1.6));
    float sh1 = (1.0 - smoothstep(-4.0 * uDevicePx, uShSoft, dNear)) * uShOp;
    float sh2 = (1.0 - smoothstep(-8.0 * uDevicePx, uShSoft * 1.55, dFar)) * uShOp;
    float shDir = smoothstep(-0.15, 0.9, ny) * 0.90 + 0.10;
    float shOutside = smoothstep(-3.0 * uDevicePx, 10.0 * uDevicePx, dist);
    float borderDist = min(min(px.x, px.y), min(uSize.x - px.x, uSize.y - px.y));
    float borderFade = smoothstep(0.0, 12.0 * uDevicePx, borderDist);
    float shadowAmt = clamp((sh1 + sh2) * shDir * shOutside, 0.0, 0.82) * borderFade * uAlpha;
    float keep = pow(clamp(1.0 - shadowAmt, 0.0, 1.0), 0.45454545);

    vec3 shadowedBase = base.rgb * keep;
    vec3 finalRgb = mix(shadowedBase, clamp(glass, vec3(0.0), vec3(1.0)), mask);
    outColor = vec4(finalRgb, 1.0);
}
"#;

struct GlUniforms {
    size: Option<glow::UniformLocation>,
    device_px: Option<glow::UniformLocation>,
    center: Option<glow::UniformLocation>,
    half: Option<glow::UniformLocation>,
    radius: Option<glow::UniformLocation>,
    bevel: Option<glow::UniformLocation>,
    refract: Option<glow::UniformLocation>,
    mag: Option<glow::UniformLocation>,
    disp: Option<glow::UniformLocation>,
    blur_c: Option<glow::UniformLocation>,
    blur_e: Option<glow::UniformLocation>,
    blur_sigma: Option<glow::UniformLocation>,
    frost: Option<glow::UniformLocation>,
    frost_center: Option<glow::UniformLocation>,
    frost_edge: Option<glow::UniformLocation>,
    surface: Option<glow::UniformLocation>,
    rim: Option<glow::UniformLocation>,
    caustic: Option<glow::UniformLocation>,
    inner: Option<glow::UniformLocation>,
    top_refl: Option<glow::UniformLocation>,
    sh_op: Option<glow::UniformLocation>,
    sh_soft: Option<glow::UniformLocation>,
    sh_off: Option<glow::UniformLocation>,
    stretch: Option<glow::UniformLocation>,
    shift: Option<glow::UniformLocation>,
    light_dir: Option<glow::UniformLocation>,
    light_mix: Option<glow::UniformLocation>,
    light: Option<glow::UniformLocation>,
    body_x: Option<glow::UniformLocation>,
    drop: Option<glow::UniformLocation>,
    near_count: Option<glow::UniformLocation>,
    near_0: Option<glow::UniformLocation>,
    near_1: Option<glow::UniformLocation>,
    near_shape_0: Option<glow::UniformLocation>,
    near_shape_1: Option<glow::UniformLocation>,
    alpha: Option<glow::UniformLocation>,
    back: Option<glow::UniformLocation>,
}

struct GlPipeline {
    program: glow::Program,
    vao: glow::VertexArray,
    _vbo: glow::Buffer,
    backdrop_tex: glow::Texture,
    is_embedded: bool,
    u: GlUniforms,
}

enum GpuCache {
    Uninit,
    Ready(Box<GlPipeline>),
    Unsupported,
}

impl GpuCache {
    fn get_or_init(
        &mut self,
        gl: &glow::Context,
        supported_flag: &AtomicBool,
    ) -> Option<&GlPipeline> {
        if matches!(self, Self::Uninit) {
            *self = match init_pipeline(gl) {
                Ok(pipe) => {
                    supported_flag.store(true, Ordering::Relaxed);
                    Self::Ready(Box::new(pipe))
                }
                Err(err) => {
                    supported_flag.store(false, Ordering::Relaxed);
                    tracing::warn!(
                        target: "mouseshare::ui::glass",
                        error = %err,
                        "液态玻璃 GLSL 初始化失败，回退至矢量样式"
                    );
                    Self::Unsupported
                }
            };
        }
        match &*self {
            Self::Ready(pipe) => Some(pipe),
            Self::Uninit | Self::Unsupported => None,
        }
    }
}

fn compile_gl_shader(gl: &glow::Context, kind: u32, source: &str) -> Result<glow::Shader, String> {
    // SAFETY: 在有效当前 OpenGL 上下文内创建并编译着色器，失败时立即回收句柄。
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

fn init_pipeline(gl: &glow::Context) -> Result<GlPipeline, String> {
    let shader_ver = egui_glow::ShaderVersion::get(gl);
    if !shader_ver.is_new_shader_interface() {
        return Err(format!("OpenGL GLSL 版本过低: {shader_ver:?}"));
    }
    let is_embedded = shader_ver.is_embedded();
    let header = if is_embedded {
        "#version 300 es\nprecision highp float;\nprecision highp int;\nprecision highp sampler2D;\n"
    } else {
        "#version 140\n"
    };
    let vert_src = format!("{header}{VERT_BODY}");
    let frag_src = format!("{header}{FRAG_BODY}");

    let vert = compile_gl_shader(gl, glow::VERTEX_SHADER, &vert_src)?;
    let frag = match compile_gl_shader(gl, glow::FRAGMENT_SHADER, &frag_src) {
        Ok(s) => s,
        Err(e) => {
            // SAFETY: vert 刚由本函数创建，链接前失败须释放。
            unsafe { gl.delete_shader(vert) };
            return Err(e);
        }
    };

    // SAFETY: 在活跃的 egui_glow 上下文中链接着色器程序、配置单矩形 VAO/VBO 与复用的背景采样纹理。
    unsafe {
        let program = match gl.create_program() {
            Ok(p) => p,
            Err(e) => {
                gl.delete_shader(vert);
                gl.delete_shader(frag);
                return Err(e);
            }
        };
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

        let vao = match gl.create_vertex_array() {
            Ok(v) => v,
            Err(e) => {
                gl.delete_program(program);
                return Err(e);
            }
        };
        let vbo = match gl.create_buffer() {
            Ok(b) => b,
            Err(e) => {
                gl.delete_vertex_array(vao);
                gl.delete_program(program);
                return Err(e);
            }
        };
        let backdrop_tex = match gl.create_texture() {
            Ok(t) => t,
            Err(e) => {
                gl.delete_buffer(vbo);
                gl.delete_vertex_array(vao);
                gl.delete_program(program);
                return Err(e);
            }
        };

        // 与 runtime.ts 完全一致的双三角形全屏矩形：顶部 vUv.y = 1，底部 vUv.y = 0
        let quad: [f32; 24] = [
            -1.0, 1.0, 0.0, 1.0, -1.0, -1.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, -1.0, -1.0, 0.0, 0.0,
            1.0, -1.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0,
        ];
        let quad_bytes: &[u8] =
            std::slice::from_raw_parts(quad.as_ptr().cast::<u8>(), std::mem::size_of_val(&quad));

        gl.bind_vertex_array(Some(vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, quad_bytes, glow::STATIC_DRAW);

        let stride = (4 * std::mem::size_of::<f32>()) as i32;
        if let Some(pos_loc) = gl.get_attrib_location(program, "aPos") {
            gl.enable_vertex_attrib_array(pos_loc);
            gl.vertex_attrib_pointer_f32(pos_loc, 2, glow::FLOAT, false, stride, 0);
        }
        if let Some(uv_loc) = gl.get_attrib_location(program, "aUv") {
            gl.enable_vertex_attrib_array(uv_loc);
            gl.vertex_attrib_pointer_f32(
                uv_loc,
                2,
                glow::FLOAT,
                false,
                stride,
                (2 * std::mem::size_of::<f32>()) as i32,
            );
        }
        gl.bind_vertex_array(None);
        gl.bind_buffer(glow::ARRAY_BUFFER, None);

        gl.bind_texture(glow::TEXTURE_2D, Some(backdrop_tex));
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MIN_FILTER,
            glow::LINEAR_MIPMAP_LINEAR as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MAG_FILTER,
            glow::LINEAR as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_S,
            glow::CLAMP_TO_EDGE as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_T,
            glow::CLAMP_TO_EDGE as i32,
        );
        gl.bind_texture(glow::TEXTURE_2D, None);

        let loc = |name: &str| gl.get_uniform_location(program, name);
        let u = GlUniforms {
            size: loc("uSize"),
            device_px: loc("uDevicePx"),
            center: loc("uCenter"),
            half: loc("uHalf"),
            radius: loc("uRadius"),
            bevel: loc("uBevel"),
            refract: loc("uRefract"),
            mag: loc("uMag"),
            disp: loc("uDisp"),
            blur_c: loc("uBlurC"),
            blur_e: loc("uBlurE"),
            blur_sigma: loc("uBlurSigma"),
            frost: loc("uFrost"),
            frost_center: loc("uFrostCenter"),
            frost_edge: loc("uFrostEdge"),
            surface: loc("uSurface"),
            rim: loc("uRim"),
            caustic: loc("uCaustic"),
            inner: loc("uInner"),
            top_refl: loc("uTopRefl"),
            sh_op: loc("uShOp"),
            sh_soft: loc("uShSoft"),
            sh_off: loc("uShOff"),
            stretch: loc("uStretch"),
            shift: loc("uShift"),
            light_dir: loc("uLightDir"),
            light_mix: loc("uLightMix"),
            light: loc("uLight"),
            body_x: loc("uBodyX"),
            drop: loc("uDrop"),
            near_count: loc("uNearCount"),
            near_0: loc("uNear0"),
            near_1: loc("uNear1"),
            near_shape_0: loc("uNearShape0"),
            near_shape_1: loc("uNearShape1"),
            alpha: loc("uAlpha"),
            back: loc("uBack"),
        };

        Ok(GlPipeline {
            program,
            vao,
            _vbo: vbo,
            backdrop_tex,
            is_embedded,
            u,
        })
    }
}

fn paint_lens_gl(
    gl: &glow::Context,
    pipe: &GlPipeline,
    info: &egui::PaintCallbackInfo,
    params: &LensDrawParams,
) {
    let ppp = info.pixels_per_point.max(0.5);
    let vp = info.viewport_in_pixels();
    let screen_w = info.screen_size_px[0] as i32;
    let screen_h = info.screen_size_px[1] as i32;
    if screen_w <= 2 || screen_h <= 2 || vp.width_px <= 2 || vp.height_px <= 2 {
        return;
    }

    // 严格裁剪到帧缓冲物理边界，防止窗口边缘滚动时越界拷贝产生 GL_INVALID_VALUE
    let x0 = vp.left_px.clamp(0, screen_w);
    let y0 = vp.from_bottom_px.clamp(0, screen_h);
    let x1 = (vp.left_px + vp.width_px).clamp(0, screen_w);
    let y1 = (vp.from_bottom_px + vp.height_px).clamp(0, screen_h);
    let copy_w = x1 - x0;
    let copy_h = y1 - y0;
    if copy_w <= 2 || copy_h <= 2 {
        return;
    }

    // 计算由于顶部或左侧超出窗口而被截断的像素偏移，保证透镜在屏幕上的亚像素绝对位置纹丝不动
    let clipped_left_px = (x0 - vp.left_px) as f32;
    let orig_top_from_bottom = vp.from_bottom_px + vp.height_px;
    let clipped_top_px = (orig_top_from_bottom - y1) as f32;

    let center_px = Vec2::new(
        params.center_pt.x * ppp - clipped_left_px,
        params.center_pt.y * ppp - clipped_top_px,
    );

    let internal_fmt = if pipe.is_embedded {
        glow::RGBA
    } else {
        glow::RGBA8
    };

    // SAFETY: 拷贝当前活跃帧缓冲内的合法裁剪区到私有纹理，生成 Mipmap 后在同区域绘制单矩形，egui_glow 随后会自动恢复自身状态。
    unsafe {
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(pipe.backdrop_tex));
        gl.copy_tex_image_2d(glow::TEXTURE_2D, 0, internal_fmt, x0, y0, copy_w, copy_h, 0);
        gl.generate_mipmap(glow::TEXTURE_2D);

        gl.viewport(x0, y0, copy_w, copy_h);
        gl.use_program(Some(pipe.program));

        gl.uniform_2_f32(pipe.u.size.as_ref(), copy_w as f32, copy_h as f32);
        gl.uniform_1_f32(pipe.u.device_px.as_ref(), ppp);
        gl.uniform_2_f32(pipe.u.center.as_ref(), center_px.x, center_px.y);
        gl.uniform_2_f32(
            pipe.u.half.as_ref(),
            (params.half_pt.x * ppp).max(1.0),
            (params.half_pt.y * ppp).max(1.0),
        );
        gl.uniform_1_f32(pipe.u.radius.as_ref(), (params.radius_pt * ppp).max(0.5));
        gl.uniform_1_f32(pipe.u.bevel.as_ref(), (params.bevel_pt * ppp).max(1.0));
        gl.uniform_1_f32(pipe.u.refract.as_ref(), params.refract_pt * ppp);
        gl.uniform_1_f32(pipe.u.mag.as_ref(), params.mag);
        gl.uniform_1_f32(pipe.u.disp.as_ref(), params.disp);
        gl.uniform_1_f32(pipe.u.blur_c.as_ref(), params.blur_c);
        gl.uniform_1_f32(pipe.u.blur_e.as_ref(), params.blur_e);
        gl.uniform_1_f32(pipe.u.blur_sigma.as_ref(), params.blur_sigma_pt * ppp);
        gl.uniform_1_f32(pipe.u.frost.as_ref(), params.frost.clamp(0.0, 1.0));
        gl.uniform_3_f32(
            pipe.u.frost_center.as_ref(),
            params.frost_center[0],
            params.frost_center[1],
            params.frost_center[2],
        );
        gl.uniform_3_f32(
            pipe.u.frost_edge.as_ref(),
            params.frost_edge[0],
            params.frost_edge[1],
            params.frost_edge[2],
        );
        gl.uniform_3_f32(
            pipe.u.surface.as_ref(),
            params.surface_rgb[0],
            params.surface_rgb[1],
            params.surface_rgb[2],
        );
        gl.uniform_1_f32(pipe.u.rim.as_ref(), params.rim);
        gl.uniform_1_f32(pipe.u.caustic.as_ref(), params.caustic);
        gl.uniform_1_f32(pipe.u.inner.as_ref(), params.inner);
        gl.uniform_1_f32(pipe.u.top_refl.as_ref(), params.top_refl);
        gl.uniform_1_f32(pipe.u.sh_op.as_ref(), params.shadow_opacity);
        gl.uniform_1_f32(
            pipe.u.sh_soft.as_ref(),
            (params.shadow_soft_pt * ppp).max(1.0),
        );
        gl.uniform_1_f32(pipe.u.sh_off.as_ref(), params.shadow_off_pt * ppp);
        gl.uniform_2_f32(pipe.u.stretch.as_ref(), params.stretch.x, params.stretch.y);
        gl.uniform_2_f32(
            pipe.u.shift.as_ref(),
            params.shift_pt.x * ppp,
            params.shift_pt.y * ppp,
        );
        gl.uniform_2_f32(
            pipe.u.light_dir.as_ref(),
            params.light_dir.x,
            params.light_dir.y,
        );
        gl.uniform_1_f32(pipe.u.light_mix.as_ref(), params.light_mix);
        gl.uniform_4_f32(
            pipe.u.light.as_ref(),
            params.press_light[0] * ppp,
            params.press_light[1] * ppp,
            (params.press_light[2] * ppp).max(1.0),
            params.press_light[3],
        );
        gl.uniform_1_f32(pipe.u.body_x.as_ref(), params.body_x_pt * ppp);
        gl.uniform_3_f32(
            pipe.u.drop.as_ref(),
            params.droplet_pt[0] * ppp,
            params.droplet_pt[1] * ppp,
            params.droplet_pt[2] * ppp,
        );

        let near_count = params.near_count.min(2) as i32;
        gl.uniform_1_i32(pipe.u.near_count.as_ref(), near_count);
        if near_count > 0 {
            let b0 = params.near_boxes_pt[0];
            let s0 = params.near_shapes_pt[0];
            gl.uniform_4_f32(
                pipe.u.near_0.as_ref(),
                b0[0] * ppp,
                b0[1] * ppp,
                b0[2] * ppp,
                b0[3] * ppp,
            );
            gl.uniform_2_f32(pipe.u.near_shape_0.as_ref(), s0[0] * ppp, s0[1] * ppp);
        }
        if near_count > 1 {
            let b1 = params.near_boxes_pt[1];
            let s1 = params.near_shapes_pt[1];
            gl.uniform_4_f32(
                pipe.u.near_1.as_ref(),
                b1[0] * ppp,
                b1[1] * ppp,
                b1[2] * ppp,
                b1[3] * ppp,
            );
            gl.uniform_2_f32(pipe.u.near_shape_1.as_ref(), s1[0] * ppp, s1[1] * ppp);
        }
        gl.uniform_1_f32(pipe.u.alpha.as_ref(), params.alpha.clamp(0.0, 1.0));
        gl.uniform_1_i32(pipe.u.back.as_ref(), 0);

        gl.bind_vertex_array(Some(pipe.vao));
        gl.draw_arrays(glow::TRIANGLES, 0, 6);
        gl.bind_vertex_array(None);
        gl.bind_texture(glow::TEXTURE_2D, None);
    }
}

// ===================== 组件级仿真状态与调度器 =====================

#[derive(Clone, Debug)]
struct ButtonSim {
    hover_x: Spring,
    hover_y: Spring,
    press: Spring,
    pull_x: Spring,
    pull_y: Spring,
    glow: Spring,
    droplet_sep: Spring,
    press_origin: Option<Pos2>,
    light_offset: Vec2,
    initialized: bool,
}

impl Default for ButtonSim {
    fn default() -> Self {
        Self {
            hover_x: Spring::new(0.0),
            hover_y: Spring::new(0.0),
            press: Spring::new(0.0),
            pull_x: Spring::new(0.0),
            pull_y: Spring::new(0.0),
            glow: Spring::new(0.0),
            droplet_sep: Spring::new(1.0),
            press_origin: None,
            light_offset: Vec2::ZERO,
            initialized: false,
        }
    }
}

#[derive(Clone, Debug)]
struct SwitchSim {
    pos: Spring,
    press: Spring,
    drag_start_x: Option<(f32, f32)>,
    initialized: bool,
}

#[derive(Clone, Debug)]
struct SliderSim {
    frac: Spring,
    press: Spring,
    stretch: f32,
    initialized: bool,
}

#[derive(Clone, Copy, Debug)]
struct RegisteredButton {
    id: Id,
    rect: Rect,
    radius: f32,
}

/// 液态玻璃按钮材质类别。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GlassButtonStyle {
    /// 深色靛青宝石着色玻璃（主操作按钮）。
    Primary,
    /// 带右侧液态分离水滴的主操作按钮（连接控制主角按钮，`merged = true` 时水滴融回主体）。
    ActionDroplet { merged: bool },
    /// 清澈透明折射玻璃（次级操作按钮）。
    Clear,
    /// 紧凑清澈折射胶囊（卡片右上角与列表内操作）。
    CompactClear,
    /// 绯红着色玻璃（危险/移除操作）。
    Danger,
    /// 靛紫文字清澈外链胶囊。
    Link,
}

/// 保存在 `MotionState` 内的全局液态玻璃引擎状态（静止零开销）。
pub(super) struct LiquidGlassEngine {
    gpu: Arc<Mutex<GpuCache>>,
    gpu_supported: Arc<AtomicBool>,
    last_time: Option<f64>,
    dt: f32,
    reduced_motion: bool,
    pointer_pos: Option<Pos2>,
    buttons: HashMap<Id, ButtonSim>,
    switches: HashMap<Id, SwitchSim>,
    sliders: HashMap<Id, SliderSim>,
    tab_swell: HashMap<Id, Spring>,
    seen_ids: HashSet<Id>,
    prev_buttons: Vec<RegisteredButton>,
    curr_buttons: Vec<RegisteredButton>,
    frame_animating: bool,
}

const CTX_GLASS_KEY: &str = "fesilent_liquid_glass_engine";

/// 将共享引擎句柄绑定到当前 `egui::Context`，供 `theme.rs` 无签名侵入式调用。
pub(super) fn bind_context_glass(ctx: &egui::Context, handle: &Arc<Mutex<LiquidGlassEngine>>) {
    let cloned = Arc::clone(handle);
    ctx.data_mut(|d| d.insert_temp(Id::new(CTX_GLASS_KEY), cloned));
}

/// 从 `egui::Context` 获取当前液态玻璃引擎（单测无头环境自动按需初始化）。
pub(super) fn context_glass(ctx: &egui::Context) -> Arc<Mutex<LiquidGlassEngine>> {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_insert_with(Id::new(CTX_GLASS_KEY), || {
            Arc::new(Mutex::new(LiquidGlassEngine::new()))
        })
        .clone()
    })
}

impl LiquidGlassEngine {
    pub fn new() -> Self {
        Self {
            gpu: Arc::new(Mutex::new(GpuCache::Uninit)),
            gpu_supported: Arc::new(AtomicBool::new(true)),
            last_time: None,
            dt: 1.0 / 60.0,
            reduced_motion: false,
            pointer_pos: None,
            buttons: HashMap::new(),
            switches: HashMap::new(),
            sliders: HashMap::new(),
            tab_swell: HashMap::new(),
            seen_ids: HashSet::new(),
            prev_buttons: Vec::new(),
            curr_buttons: Vec::new(),
            frame_animating: false,
        }
    }

    /// 每帧开始时调用，同步时间步长、光标位置与上一帧的按钮空间索引（用于 Cohesion 粘连检测）。
    pub fn begin_frame(&mut self, ctx: &egui::Context, now: f64, reduced_motion: bool) {
        let raw_dt = self
            .last_time
            .map(|prev| (now - prev).clamp(0.0, 0.064) as f32)
            .unwrap_or(1.0 / 60.0);
        self.last_time = Some(now);
        self.dt = if raw_dt <= 0.0001 {
            1.0 / 120.0
        } else {
            raw_dt
        };
        self.reduced_motion = reduced_motion;
        self.pointer_pos = ctx.input(|input| input.pointer.latest_pos());
        self.seen_ids.clear();
        std::mem::swap(&mut self.prev_buttons, &mut self.curr_buttons);
        self.curr_buttons.clear();
        self.frame_animating = false;
    }

    /// 每帧结束时调用，回收已不在屏幕上的组件弹簧状态并返回是否需要继续推进下一帧动画。
    pub fn end_frame(&mut self) -> bool {
        let seen = &self.seen_ids;
        self.buttons.retain(|id, _| seen.contains(id));
        self.switches.retain(|id, _| seen.contains(id));
        self.sliders.retain(|id, _| seen.contains(id));
        self.tab_swell.retain(|id, _| seen.contains(id));
        self.frame_animating
    }

    fn cursor_light(&self, center: Pos2) -> (Vec2, f32) {
        if let Some(pos) = self.pointer_pos {
            let delta = pos - center;
            let len = delta.length();
            if len > 1.0 {
                let mix = (1.0 - (len / 420.0)).clamp(0.25, 1.0);
                return (delta / len, mix);
            }
        }
        (Vec2::new(0.45, -0.89), 0.0)
    }

    /// 向指定 `egui::Painter`（或已预留的 `ShapeIdx`）提交 GPU 液态玻璃绘制回调；若驱动不支持 GLSL 1.40+ 则自动回退矢量圆角矩形。
    pub fn make_lens_shape(&self, canvas_rect: Rect, params: LensDrawParams) -> egui::Shape {
        if !self.gpu_supported.load(Ordering::Relaxed) {
            let body_center = canvas_rect.min + params.center_pt;
            let body_rect = Rect::from_center_size(body_center, params.half_pt * 2.0);
            let fc = params.frost_center;
            let fill = Color32::from_rgba_unmultiplied(
                (fc[0].clamp(0.0, 1.0) * 255.0) as u8,
                (fc[1].clamp(0.0, 1.0) * 255.0) as u8,
                (fc[2].clamp(0.0, 1.0) * 255.0) as u8,
                (params.alpha.clamp(0.0, 1.0) * 235.0) as u8,
            );
            return egui::Shape::rect_filled(body_rect, params.radius_pt, fill);
        }
        let gpu = Arc::clone(&self.gpu);
        let supported = Arc::clone(&self.gpu_supported);
        let cb = egui_glow::CallbackFn::new(move |info, painter| {
            let Ok(mut guard) = gpu.lock() else {
                return;
            };
            if let Some(pipe) = guard.get_or_init(painter.gl(), &supported) {
                paint_lens_gl(painter.gl(), pipe, &info, &params);
            }
        });
        egui::Shape::Callback(egui::epaint::PaintCallback {
            rect: canvas_rect,
            callback: Arc::new(cb),
        })
    }

    /// 分段标签栏 / 顶栏导航的滑动放大镜胶囊 (`GlassTabs` / `GlassLens`)：
    /// 静止时为高清晰胶囊底座，切换滑动或长按期间膨胀 (`+12% × +30%`) 为清澈折射放大镜，弯曲并放大下方的真实文字与轨道。
    pub fn update_tab_lens(
        &mut self,
        id: Id,
        pill_rect: Rect,
        pill_moving: bool,
        pointer_held_on_bar: bool,
        dark_tinted_at_rest: bool,
        alpha: f32,
    ) -> (egui::Shape, f32) {
        self.seen_ids.insert(id);
        let target_swell = if pill_moving || pointer_held_on_bar {
            1.0
        } else {
            0.0
        };
        let dt = self.dt;
        let reduced = self.reduced_motion;
        let swell_spring = self.tab_swell.entry(id).or_insert_with(|| Spring::new(0.0));
        if reduced {
            swell_spring.snap(0.0);
        } else if swell_spring.step(target_swell, PRESS_OMEGA, PRESS_ZETA, dt) {
            self.frame_animating = true;
        }
        let travel = saturate(swell_spring.x);
        let rest_size = pill_rect.size();
        let swollen_size = Vec2::new(rest_size.x * 1.12, rest_size.y * 1.32);
        let unit_pt = (rest_size.y * 1.32) / 120.0;
        let mut optics = GlassOptics::HERO_SLIDER;
        optics.magnification = 0.20;
        optics.refraction = 30.0;
        optics.rest_refraction = 7.0;

        let frost_at_rest = if dark_tinted_at_rest { 0.88 } else { 0.90 };
        let morphed = compute_morphed_optics(
            swell_spring.x,
            rest_size,
            swollen_size,
            frost_at_rest,
            optics,
            unit_pt,
        );
        let (frost_center, frost_edge) = if dark_tinted_at_rest {
            ([0.14, 0.15, 0.22], [0.22, 0.24, 0.36])
        } else {
            ([1.0, 1.0, 1.0], [0.92, 0.93, 0.96])
        };

        let pad = Vec2::new(16.0, 18.0);
        let canvas_rect = Rect::from_min_max(pill_rect.min - pad, pill_rect.max + pad);
        let (light_dir, light_mix) = self.cursor_light(pill_rect.center());
        let params = LensDrawParams {
            center_pt: pill_rect.center() - canvas_rect.min,
            half_pt: morphed.half_pt,
            radius_pt: morphed.radius_pt,
            bevel_pt: morphed.bevel_pt,
            refract_pt: morphed.refract_pt,
            mag: morphed.mag,
            disp: morphed.disp,
            blur_c: morphed.blur_c,
            blur_e: morphed.blur_e,
            blur_sigma_pt: 0.0,
            frost: morphed.frost,
            frost_center,
            frost_edge,
            surface_rgb: [0.91, 0.92, 0.95],
            rim: if dark_tinted_at_rest {
                morphed.rim.max(0.45)
            } else {
                morphed.rim.max(0.32)
            },
            caustic: morphed.caustic,
            inner: morphed.inner,
            top_refl: morphed.top_refl,
            shadow_opacity: morphed.shadow_op.max(0.08),
            shadow_soft_pt: morphed.shadow_soft_pt,
            shadow_off_pt: morphed.shadow_off_pt,
            stretch: Vec2::splat(1.0),
            shift_pt: Vec2::ZERO,
            light_dir,
            light_mix,
            press_light: [0.0; 4],
            body_x_pt: 0.0,
            droplet_pt: [0.0; 3],
            near_count: 0,
            near_boxes_pt: [[0.0; 4]; 2],
            near_shapes_pt: [[0.0; 2]; 2],
            alpha,
        };
        (self.make_lens_shape(canvas_rect, params), travel)
    }

    /// 液态玻璃按钮 (`GlassButton` / `GlassActionButton`)：
    /// 悬停水滴异相微颤、按压点光源、橡皮筋指针拖拽 (`PULL`)、水滴融合 (`ActionDroplet`) 与相邻按钮液态粘连 (`COHESION`)。
    #[allow(clippy::too_many_arguments)]
    pub fn button(
        &mut self,
        ui: &mut Ui,
        id: Id,
        label: &str,
        style: GlassButtonStyle,
        min_size: Vec2,
        font: FontId,
        text_color: Color32,
    ) -> Response {
        self.seen_ids.insert(id);
        let enabled = ui.is_enabled();
        let pad = match style {
            GlassButtonStyle::CompactClear | GlassButtonStyle::Danger | GlassButtonStyle::Link => {
                Vec2::new(13.0, 5.0)
            }
            GlassButtonStyle::Primary | GlassButtonStyle::Clear => Vec2::new(16.0, 8.0),
            GlassButtonStyle::ActionDroplet { .. } => Vec2::new(18.0, 8.0),
        };
        let galley = ui
            .painter()
            .layout_no_wrap(label.to_owned(), font.clone(), text_color);

        let has_droplet = matches!(style, GlassButtonStyle::ActionDroplet { .. });
        let droplet_extra_w = if has_droplet { 24.0 } else { 0.0 };
        let desired = Vec2::new(
            (galley.size().x + pad.x * 2.0 + droplet_extra_w).max(min_size.x),
            (galley.size().y + pad.y * 2.0).max(min_size.y),
        );
        let sense = if enabled {
            Sense::click_and_drag()
        } else {
            Sense::hover()
        };
        let (rect, mut response) = ui.allocate_exact_size(desired, sense);
        // 支持拖拽微移后在按钮范围内松手依然正常触发点击
        if enabled && response.drag_stopped() {
            let released_inside = ui
                .ctx()
                .input(|i| i.pointer.latest_pos())
                .is_some_and(|pos| rect.expand(8.0).contains(pos));
            if released_inside {
                response.flags.insert(egui::response::Flags::CLICKED);
            }
        }

        let dt = self.dt;
        let reduced = self.reduced_motion;
        let pointer_pos = self.pointer_pos;
        let hovered = enabled && (response.hovered() || response.has_focus());
        let held = enabled && (response.is_pointer_button_down_on() || response.dragged());

        let droplet_apart_target = match style {
            GlassButtonStyle::ActionDroplet { merged } => {
                if merged || held {
                    0.0
                } else {
                    1.0
                }
            }
            _ => 0.0,
        };

        let (scale_x, scale_y, pull_vec, stretch_vec, press_val, glow_val, light_off, sep_val) = {
            let sim = self.buttons.entry(id).or_default();
            if !sim.initialized {
                sim.droplet_sep.snap(droplet_apart_target);
                sim.initialized = true;
            }
            if held {
                if sim.press_origin.is_none() {
                    sim.press_origin = pointer_pos.or(Some(rect.center()));
                }
                if let Some(pos) = pointer_pos {
                    sim.light_offset = pos - rect.center();
                }
            } else {
                sim.press_origin = None;
            }

            let mut pull_target = Vec2::ZERO;
            if held
                && !reduced
                && let (Some(origin), Some(pos)) = (sim.press_origin, pointer_pos)
            {
                let longer = rect.width().max(rect.height());
                let limit = (3.5 + 0.06 * longer).min(9.0);
                let delta = pos - origin;
                pull_target.x = rubber_band(delta.x, limit, 0.55);
                pull_target.y = rubber_band(delta.y, limit, 0.55);
            }

            let mut moving = false;
            let hover_target = if hovered { 1.0 } else { 0.0 };
            let press_target = if held { 1.0 } else { 0.0 };
            if reduced {
                sim.hover_x.snap(hover_target);
                sim.hover_y.snap(hover_target);
                sim.press.snap(press_target);
                sim.pull_x.snap(0.0);
                sim.pull_y.snap(0.0);
                sim.glow.snap(press_target);
                sim.droplet_sep.snap(droplet_apart_target);
            } else {
                moving |= sim
                    .hover_x
                    .step(hover_target, HOVER_X_OMEGA, HOVER_X_ZETA, dt);
                moving |= sim
                    .hover_y
                    .step(hover_target, HOVER_Y_OMEGA, HOVER_Y_ZETA, dt);
                moving |= sim.press.step(press_target, PRESS_OMEGA, PRESS_ZETA, dt);
                let (p_omega, p_zeta) = if held { (24.0, 1.0) } else { (12.5, 0.58) };
                moving |= sim.pull_x.step(pull_target.x, p_omega, p_zeta, dt);
                moving |= sim.pull_y.step(pull_target.y, p_omega, p_zeta, dt);
                moving |= sim.glow.step(press_target, 18.0, 0.85, dt);
                let (d_omega, d_zeta) = if droplet_apart_target < 0.5 {
                    (DROPLET_IN_OMEGA, DROPLET_IN_ZETA)
                } else {
                    (DROPLET_OUT_OMEGA, DROPLET_OUT_ZETA)
                };
                moving |= sim
                    .droplet_sep
                    .step(droplet_apart_target, d_omega, d_zeta, dt);
            }
            if moving {
                self.frame_animating = true;
            }

            let sx = 1.0 + 0.032 * sim.hover_x.x + 0.042 * sim.press.x;
            let sy = 1.0 + 0.038 * sim.hover_y.x + 0.042 * sim.press.x;
            let pull = Vec2::new(sim.pull_x.x, sim.pull_y.x);
            let stretch_amt_x = (0.45 * pull.x.abs() / rect.width().max(24.0)).min(0.14);
            let stretch_amt_y = (0.45 * pull.y.abs() / rect.height().max(20.0)).min(0.14);
            let stretch = Vec2::new(
                1.0 + stretch_amt_x - stretch_amt_y * 0.35,
                1.0 + stretch_amt_y - stretch_amt_x * 0.35,
            );
            (
                sx,
                sy,
                pull,
                stretch,
                sim.press.x,
                saturate(sim.glow.x),
                sim.light_offset,
                sim.droplet_sep.x.clamp(0.0, 1.15),
            )
        };

        let center = rect.center() + pull_vec;
        let radius = rect.height() * 0.5;
        let active_rect = Rect::from_center_size(
            center,
            Vec2::new(rect.width() * scale_x, rect.height() * scale_y),
        );
        self.curr_buttons.push(RegisteredButton {
            id,
            rect: active_rect,
            radius,
        });

        if ui.is_rect_visible(rect.expand(20.0)) {
            // Cohesion 检测：与同行或紧邻的其它液态玻璃按钮距离 < 7pt 时产生平滑液态桥接
            let mut near_count = 0usize;
            let mut near_boxes = [[0.0f32; 4]; 2];
            let mut near_shapes = [[0.0f32; 2]; 2];
            if !has_droplet {
                let reach = (rect.height() * 0.22).clamp(3.0, 7.5);
                for other in &self.prev_buttons {
                    if other.id == id || near_count >= 2 {
                        continue;
                    }
                    let gap_x = (other.rect.center().x - center.x).abs()
                        - (other.rect.width() + active_rect.width()) * 0.5;
                    let gap_y = (other.rect.center().y - center.y).abs()
                        - (other.rect.height() + active_rect.height()) * 0.5;
                    let gap = gap_x.max(gap_y);
                    if gap < reach && gap > -active_rect.height() * 0.4 {
                        let k = ((1.0 - (gap / reach).clamp(0.0, 1.0)) * reach * 1.15).max(0.5);
                        let d = other.rect.center() - center;
                        near_boxes[near_count] = [
                            d.x,
                            d.y,
                            other.rect.width() * 0.5,
                            other.rect.height() * 0.5,
                        ];
                        near_shapes[near_count] = [other.radius, k];
                        near_count += 1;
                    }
                }
            }

            // 计算分离水滴几何（GlassActionButton 专属液态水滴）
            let (half_w, body_x, droplet_pt, text_shift_x) = if has_droplet {
                let drop_r = (rect.height() * 0.34).clamp(9.0, 14.0);
                let main_half_w = (rect.width() - sep_val * (drop_r * 1.65)) * 0.5 * scale_x;
                let bx = -sep_val * drop_r * 0.78;
                let drop_cx = rect.width() * 0.5 - drop_r * 1.02 + sep_val * 2.5;
                let bridge_k = lerp(
                    rect.height() * 0.45,
                    rect.height() * 0.19,
                    saturate(sep_val),
                );
                (
                    main_half_w.max(drop_r),
                    bx,
                    [drop_cx, drop_r * scale_y, bridge_k],
                    bx * 0.55,
                )
            } else {
                (active_rect.width() * 0.5, 0.0, [0.0; 3], 0.0)
            };

            let alpha = if enabled { 1.0 } else { 0.48 };
            let (frost, frost_center, frost_edge, rim, refract_pt) = match style {
                GlassButtonStyle::Primary => (
                    (0.80 - 0.14 * saturate(press_val)).clamp(0.55, 0.85),
                    [0.14, 0.15, 0.23],
                    [0.24, 0.25, 0.39],
                    0.78,
                    16.0,
                ),
                GlassButtonStyle::ActionDroplet { merged } => {
                    let (fc, fe) = if merged {
                        ([0.11, 0.13, 0.20], [0.20, 0.24, 0.36])
                    } else {
                        ([0.26, 0.24, 0.78], [0.38, 0.36, 0.92])
                    };
                    (
                        (0.78 - 0.16 * saturate(press_val)).clamp(0.52, 0.84),
                        fc,
                        fe,
                        0.85,
                        18.0,
                    )
                }
                GlassButtonStyle::Clear => (
                    (0.46 - 0.24 * saturate(press_val + if hovered { 0.25 } else { 0.0 }))
                        .clamp(0.14, 0.52),
                    [0.99, 0.995, 1.0],
                    [0.89, 0.91, 0.95],
                    0.68,
                    20.0,
                ),
                GlassButtonStyle::CompactClear => (
                    (0.52 - 0.26 * saturate(press_val + if hovered { 0.25 } else { 0.0 }))
                        .clamp(0.16, 0.56),
                    [1.0, 1.0, 1.0],
                    [0.90, 0.92, 0.96],
                    0.64,
                    17.0,
                ),
                GlassButtonStyle::Danger => (
                    (0.52 - 0.18 * saturate(press_val)).clamp(0.28, 0.58),
                    [1.0, 0.94, 0.95],
                    [0.98, 0.84, 0.86],
                    0.68,
                    17.0,
                ),
                GlassButtonStyle::Link => (
                    (0.42 - 0.22 * saturate(press_val + if hovered { 0.25 } else { 0.0 }))
                        .clamp(0.14, 0.48),
                    [0.97, 0.98, 1.0],
                    [0.88, 0.90, 0.98],
                    0.68,
                    18.0,
                ),
            };

            let pad_canvas = Vec2::new(18.0, 20.0);
            let canvas_rect =
                Rect::from_min_max(active_rect.min - pad_canvas, active_rect.max + pad_canvas);
            let (light_dir, light_mix) = self.cursor_light(center);
            let params = LensDrawParams {
                center_pt: center - canvas_rect.min,
                half_pt: Vec2::new(half_w, active_rect.height() * 0.5),
                radius_pt: (active_rect.height() * 0.5).min(half_w),
                bevel_pt: (active_rect.height() * 0.46).max(6.0),
                refract_pt,
                mag: 0.05 * saturate(press_val),
                disp: 0.14,
                blur_c: 0.45,
                blur_e: 2.3,
                blur_sigma_pt: 0.0,
                frost,
                frost_center,
                frost_edge,
                surface_rgb: [0.95, 0.955, 0.97],
                rim,
                caustic: 0.09,
                inner: 0.09,
                top_refl: 0.24,
                shadow_opacity: 0.11 + 0.04 * saturate(press_val),
                shadow_soft_pt: 9.0,
                shadow_off_pt: 3.5,
                stretch: stretch_vec,
                shift_pt: Vec2::ZERO,
                light_dir,
                light_mix,
                press_light: [
                    light_off.x,
                    light_off.y,
                    rect.width().max(rect.height()) * 0.85,
                    glow_val * 0.28,
                ],
                body_x_pt: body_x,
                droplet_pt,
                near_count,
                near_boxes_pt: near_boxes,
                near_shapes_pt: near_shapes,
                alpha,
            };
            ui.painter().add(self.make_lens_shape(canvas_rect, params));

            // 玻璃表层清晰文字（随橡皮筋拖拽与水滴让位同步微移）
            let final_text_color = if enabled {
                text_color
            } else {
                text_color.gamma_multiply(0.55)
            };
            let text_center = center + Vec2::new(text_shift_x, 0.0);
            ui.painter().text(
                text_center,
                Align2::CENTER_CENTER,
                label,
                font,
                final_text_color,
            );

            // 若为带液态分离水滴的主操作按钮，在水滴中心绘制精致箭头/对勾微标
            if let GlassButtonStyle::ActionDroplet { merged } = style {
                let drop_center = center + Vec2::new(droplet_pt[0], 0.0);
                let icon_col = Color32::WHITE.gamma_multiply(alpha);
                let stroke = Stroke::new(1.6_f32, icon_col);
                if merged {
                    ui.painter().line_segment(
                        [
                            drop_center + Vec2::new(-3.8, 0.2),
                            drop_center + Vec2::new(-1.0, 3.0),
                        ],
                        stroke,
                    );
                    ui.painter().line_segment(
                        [
                            drop_center + Vec2::new(-1.0, 3.0),
                            drop_center + Vec2::new(4.2, -2.6),
                        ],
                        stroke,
                    );
                } else {
                    ui.painter().line_segment(
                        [
                            drop_center + Vec2::new(-3.8, 0.0),
                            drop_center + Vec2::new(3.4, 0.0),
                        ],
                        stroke,
                    );
                    ui.painter().line_segment(
                        [
                            drop_center + Vec2::new(0.6, -3.0),
                            drop_center + Vec2::new(3.6, 0.0),
                        ],
                        stroke,
                    );
                    ui.painter().line_segment(
                        [
                            drop_center + Vec2::new(0.6, 3.0),
                            drop_center + Vec2::new(3.6, 0.0),
                        ],
                        stroke,
                    );
                }
            }
        }

        if enabled {
            response.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            response
        }
    }

    /// 液态玻璃开关 (`Switch.tsx` iOS 宽胶囊比例)：
    /// 静止为纯白磨砂圆胶囊，切换跨越轨道或按住拖拽期间膨胀 `1.52×` 为清澈折射水滴透镜，实时折射下方双色轨道交界线。
    pub fn switch(&mut self, ui: &mut Ui, id: Id, on: &mut bool) -> Response {
        self.seen_ids.insert(id);
        let enabled = ui.is_enabled();
        // 严格按 Switch.tsx 137:60 比例缩放到 48×22 pt
        let desired = Vec2::new(48.0, 22.0);
        let sense = if enabled {
            Sense::click_and_drag()
        } else {
            Sense::hover()
        };
        let (rect, mut response) = ui.allocate_exact_size(desired, sense);

        let knob_rest = Vec2::new(28.0, 18.0);
        let pad = (desired.y - knob_rest.y) * 0.5;
        let travel = desired.x - knob_rest.x - pad * 2.0;

        let dt = self.dt;
        let reduced = self.reduced_motion;
        let pointer_pos = self.pointer_pos;

        let (pos_val, press_val) = {
            let sim = self.switches.entry(id).or_insert_with(|| SwitchSim {
                pos: Spring::new(if *on { 1.0 } else { 0.0 }),
                press: Spring::new(0.0),
                drag_start_x: None,
                initialized: true,
            });
            if !sim.initialized {
                sim.pos.snap(if *on { 1.0 } else { 0.0 });
                sim.initialized = true;
            }

            if enabled && response.clicked() {
                *on = !*on;
                response.mark_changed();
            }

            let mut drag_target = None;
            if enabled
                && response.drag_started()
                && let Some(p) = pointer_pos
            {
                sim.drag_start_x = Some((p.x, if *on { 1.0 } else { 0.0 }));
            }
            if enabled
                && response.dragged()
                && let (Some((start_x, start_pos)), Some(p)) = (sim.drag_start_x, pointer_pos)
            {
                let dx = p.x - start_x;
                drag_target = Some(saturate(start_pos + dx / travel.max(8.0)));
            }
            if enabled
                && response.drag_stopped()
                && let (Some((start_x, start_pos)), Some(p)) =
                    (sim.drag_start_x.take(), pointer_pos)
            {
                let dx = p.x - start_x;
                let next = if dx.abs() < 3.0 {
                    !*on
                } else {
                    saturate(start_pos + dx / travel.max(8.0)) > 0.5
                };
                if next != *on {
                    *on = next;
                    response.mark_changed();
                }
            }

            let target = drag_target.unwrap_or(if *on { 1.0 } else { 0.0 });
            let held = enabled && (response.is_pointer_button_down_on() || response.dragged());
            let travelling = drag_target.is_none() && (sim.pos.x - target).abs() > 0.08;
            let press_target = if held || travelling { 1.0 } else { 0.0 };

            if reduced {
                sim.pos.snap(target);
                sim.press.snap(if held { 1.0 } else { 0.0 });
            } else {
                let a = if drag_target.is_some() {
                    sim.pos.step(target, 40.0, 1.0, dt)
                } else {
                    sim.pos.step(target, 15.0, 0.70, dt)
                };
                let b = sim.press.step(press_target, PRESS_OMEGA, PRESS_ZETA, dt);
                if a || b {
                    self.frame_animating = true;
                }
            }
            (sim.pos.x, sim.press.x)
        };

        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Checkbox, enabled, *on, "")
        });

        if ui.is_rect_visible(rect.expand(18.0)) {
            let alpha = if enabled { 1.0 } else { 0.50 };
            let track_r = rect.height() * 0.5;
            // 1. 先向帧缓冲绘制双色轨道（未激活银灰底 + 激活液态靛蓝填充），供上方清澈玻璃滑块实时折射
            ui.painter().rect_filled(
                rect,
                track_r,
                Color32::from_rgb(202, 206, 216).gamma_multiply(alpha),
            );
            let fill_op = saturate(pos_val) * alpha;
            if fill_op > 0.01 {
                ui.painter().rect_filled(
                    rect,
                    track_r,
                    Color32::from_rgb(79, 70, 229).gamma_multiply(fill_op),
                );
            }

            // 2. 在轨道上方提交膨胀清澈玻璃透镜着色器回调
            let lens_scale = 1.52;
            let swollen = knob_rest * lens_scale;
            let unit_pt = swollen.y / 120.0;
            let mut optics = GlassOptics::HERO_SLIDER.scaled((51.0 * lens_scale) / 120.0);
            optics.refraction = 28.0;
            optics.corner_radius = 999.0;
            optics.magnification = 0.14;
            let morphed =
                compute_morphed_optics(press_val, knob_rest, swollen, 1.0, optics, unit_pt);

            let knob_cx = rect.left() + pad + knob_rest.x * 0.5 + pos_val * travel;
            let knob_center = Pos2::new(knob_cx, rect.center().y);
            let pad_canvas = Vec2::new(20.0, 22.0);
            let canvas_rect = Rect::from_min_max(rect.min - pad_canvas, rect.max + pad_canvas);
            let (light_dir, light_mix) = self.cursor_light(knob_center);

            let params = LensDrawParams {
                center_pt: knob_center - canvas_rect.min,
                half_pt: morphed.half_pt,
                radius_pt: morphed.radius_pt,
                bevel_pt: morphed.bevel_pt,
                refract_pt: morphed.refract_pt,
                mag: morphed.mag,
                disp: morphed.disp,
                blur_c: morphed.blur_c,
                blur_e: morphed.blur_e,
                blur_sigma_pt: 0.0,
                frost: morphed.frost,
                frost_center: [1.0, 1.0, 1.0],
                frost_edge: [0.91, 0.92, 0.95],
                surface_rgb: [0.95, 0.955, 0.97],
                rim: morphed.rim.max(0.28),
                caustic: morphed.caustic,
                inner: morphed.inner,
                top_refl: morphed.top_refl,
                shadow_opacity: morphed.shadow_op.max(0.09),
                shadow_soft_pt: morphed.shadow_soft_pt,
                shadow_off_pt: morphed.shadow_off_pt,
                stretch: Vec2::splat(1.0),
                shift_pt: Vec2::ZERO,
                light_dir,
                light_mix,
                press_light: [0.0; 4],
                body_x_pt: 0.0,
                droplet_pt: [0.0; 3],
                near_count: 0,
                near_boxes_pt: [[0.0; 4]; 2],
                near_shapes_pt: [[0.0; 2]; 2],
                alpha,
            };
            ui.painter().add(self.make_lens_shape(canvas_rect, params));
        }

        if enabled {
            response.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            response
        }
    }

    /// 液态玻璃范围滑块 (`RangeSlider.tsx`)：
    /// 静止为精致白瓷胶囊滑块，按住拖动期间膨胀为大尺寸清澈凸透镜，随速度弹性拉伸并实时折射轨道刻度线。
    pub fn slider(
        &mut self,
        ui: &mut Ui,
        id: Id,
        value: &mut f64,
        range: RangeInclusive<f64>,
        step: Option<f64>,
        width: f32,
    ) -> Response {
        self.seen_ids.insert(id);
        let enabled = ui.is_enabled();
        let min_v = *range.start();
        let max_v = *range.end();
        let span = (max_v - min_v).max(1e-6);

        let track_h = 10.0;
        let rest_thumb = Vec2::new(28.0, 16.5);
        let swollen_thumb = Vec2::new(50.0, 26.0);
        let desired = Vec2::new(width.max(120.0), 28.0);
        let sense = if enabled {
            Sense::click_and_drag()
        } else {
            Sense::hover()
        };
        let (rect, mut response) = ui.allocate_exact_size(desired, sense);

        let usable_left = rect.left() + rest_thumb.x * 0.5;
        let usable_w = (rect.width() - rest_thumb.x).max(12.0);

        if enabled
            && (response.clicked() || response.dragged() || response.is_pointer_button_down_on())
            && let Some(pos) = self.pointer_pos
        {
            let raw_f = f64::from(saturate((pos.x - usable_left) / usable_w));
            let mut next = min_v + raw_f * span;
            if let Some(s) = step.filter(|s| *s > 0.0) {
                next = ((next - min_v) / s).round() * s + min_v;
            }
            next = next.clamp(min_v, max_v);
            if (next - *value).abs() > 1e-6 {
                *value = next;
                response.mark_changed();
            }
        }

        let target_frac = saturate(((*value - min_v) / span) as f32);
        let held = enabled && (response.is_pointer_button_down_on() || response.dragged());
        let dt = self.dt;
        let reduced = self.reduced_motion;

        let (frac_val, press_val, stretch_val) = {
            let sim = self.sliders.entry(id).or_insert_with(|| SliderSim {
                frac: Spring::new(target_frac),
                press: Spring::new(0.0),
                stretch: 0.0,
                initialized: true,
            });
            if !sim.initialized {
                sim.frac.snap(target_frac);
                sim.initialized = true;
            }
            let press_target = if held { 1.0 } else { 0.0 };
            if reduced {
                sim.frac.snap(target_frac);
                sim.press.snap(press_target);
                sim.stretch = 0.0;
            } else {
                let moving = sim.frac.step(target_frac, 30.0, 1.0, dt);
                let speed = sim.frac.v * usable_w;
                let target_stretch = (speed * 9e-5).clamp(-0.05, 0.05);
                sim.stretch += (target_stretch - sim.stretch) * (dt * 18.0).min(1.0);
                let pressing = sim.press.step(press_target, PRESS_OMEGA, PRESS_ZETA, dt);
                if moving || pressing || sim.stretch.abs() > 1e-4 {
                    self.frame_animating = true;
                }
            }
            (sim.frac.x, sim.press.x, sim.stretch)
        };

        response.widget_info(|| egui::WidgetInfo::slider(enabled, *value, ""));

        if ui.is_rect_visible(rect.expand(22.0)) {
            let alpha = if enabled { 1.0 } else { 0.50 };
            let track_rect =
                Rect::from_center_size(rect.center(), Vec2::new(rect.width(), track_h));
            let track_r = track_h * 0.5;
            ui.painter().rect_filled(
                track_rect,
                track_r,
                Color32::from_rgb(205, 209, 220).gamma_multiply(alpha),
            );

            let thumb_cx = usable_left + saturate(frac_val) * usable_w;
            let fill_w = (thumb_cx - track_rect.left()).clamp(track_h, track_rect.width());
            if frac_val > 0.002 {
                let fill_rect = Rect::from_min_size(track_rect.min, Vec2::new(fill_w, track_h));
                ui.painter().rect_filled(
                    fill_rect,
                    track_r,
                    Color32::from_rgb(79, 70, 229).gamma_multiply(alpha),
                );
            }

            let unit_pt = swollen_thumb.y / 120.0;
            let mut optics = GlassOptics::HERO_SLIDER;
            optics.magnification = 0.12;
            let morphed =
                compute_morphed_optics(press_val, rest_thumb, swollen_thumb, 1.0, optics, unit_pt);
            let thumb_center = Pos2::new(thumb_cx, rect.center().y);
            let pad_canvas = Vec2::new(28.0, 24.0);
            let canvas_rect = Rect::from_min_max(rect.min - pad_canvas, rect.max + pad_canvas);
            let (light_dir, light_mix) = self.cursor_light(thumb_center);

            let params = LensDrawParams {
                center_pt: thumb_center - canvas_rect.min,
                half_pt: morphed.half_pt,
                radius_pt: morphed.radius_pt,
                bevel_pt: morphed.bevel_pt,
                refract_pt: morphed.refract_pt,
                mag: morphed.mag,
                disp: morphed.disp,
                blur_c: morphed.blur_c,
                blur_e: morphed.blur_e,
                blur_sigma_pt: 0.0,
                frost: morphed.frost,
                frost_center: [1.0, 1.0, 1.0],
                frost_edge: [0.91, 0.92, 0.95],
                surface_rgb: [0.95, 0.955, 0.97],
                rim: morphed.rim.max(0.28),
                caustic: morphed.caustic,
                inner: morphed.inner,
                top_refl: morphed.top_refl,
                shadow_opacity: morphed.shadow_op.max(0.09),
                shadow_soft_pt: morphed.shadow_soft_pt,
                shadow_off_pt: morphed.shadow_off_pt,
                stretch: Vec2::new(1.0 + stretch_val.abs(), 1.0 - stretch_val.abs() * 0.45),
                shift_pt: Vec2::new(stretch_val * -12.0, 0.0),
                light_dir,
                light_mix,
                press_light: [0.0; 4],
                body_x_pt: 0.0,
                droplet_pt: [0.0; 3],
                near_count: 0,
                near_boxes_pt: [[0.0; 4]; 2],
                near_shapes_pt: [[0.0; 2]; 2],
                alpha,
            };
            ui.painter().add(self.make_lens_shape(canvas_rect, params));
        }

        if enabled {
            response.on_hover_cursor(CursorIcon::Grab)
        } else {
            response
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 阻尼弹簧在有限步内欠阻尼振荡并收敛到目标值() {
        let mut s = Spring::new(0.0);
        let mut overshot = false;
        let mut settled = false;
        for _ in 0..120 {
            let moving = s.step(1.0, HOVER_X_OMEGA, HOVER_X_ZETA, 1.0 / 60.0);
            if s.x > 1.02 {
                overshot = true;
            }
            if !moving {
                settled = true;
                break;
            }
        }
        assert!(overshot, "低阻尼悬停弹簧应当产生水滴微回弹过冲");
        assert!(settled, "弹簧必须在有限帧内静止以保证静止零开销");
        assert!((s.x - 1.0).abs() < 1e-5);
        assert_eq!(s.v, 0.0);
    }

    #[test]
    fn 橡皮筋阻尼在任意拖拽距离下严格有界且单调() {
        let a = rubber_band(4.0, 8.0, 0.55);
        let b = rubber_band(40.0, 8.0, 0.55);
        let c = rubber_band(10_000.0, 8.0, 0.55);
        assert!(a > 0.0 && a < b && b < c && c <= 8.0);
        assert!((rubber_band(-40.0, 8.0, 0.55) + b).abs() < 1e-6);
    }

    #[test]
    fn 平滑并集在两水滴交界处比单独距离场更饱满() {
        let d_union = melt_sdf(1.2, 1.2, 4.0);
        assert!(
            d_union < 1.2,
            "Metaball 平滑并集应在桥接中心向内融合形成液态细颈"
        );
        assert!(d_union < 0.5);
    }

    #[test]
    fn 透镜按压插值从静止磨砂平滑过渡至清澈高折射状态() {
        let unit = 26.0 / 120.0;
        let rest = compute_morphed_optics(
            0.0,
            Vec2::new(28.0, 16.0),
            Vec2::new(50.0, 26.0),
            1.0,
            GlassOptics::HERO_SLIDER,
            unit,
        );
        let pressed = compute_morphed_optics(
            1.0,
            Vec2::new(28.0, 16.0),
            Vec2::new(50.0, 26.0),
            1.0,
            GlassOptics::HERO_SLIDER,
            unit,
        );
        assert!((rest.frost - 1.0).abs() < 1e-5);
        assert!(pressed.frost < 1e-5);
        assert!(pressed.half_pt.x > rest.half_pt.x);
        assert!(pressed.refract_pt > rest.refract_pt * 3.0);
    }
}
