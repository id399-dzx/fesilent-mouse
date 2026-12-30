//! 主窗口「手机屏」页（F-1104）：左边是设置，右边一盏手机形状的大灯就是总开关。
//! 整页是深色的；墙上、地上的光铺在窗口最底下（`Room`），隔着顶栏、底栏也看得见。
//! 尺寸照设计稿（窗口 1180×820）：窗口矮了收紧上下间距，再矮就滚动；窄了灯躺到最上面。

use std::sync::Arc;

use super::super::anim_stats::AnimStats;
use super::super::lamp_paint::{along, gradient_rect, halo, power_icon, ramp, rgb};
use super::super::phone_ui::{
    FieldColors, Fix, Glow, MAX_ZOOM, ModelPicker, Mood, PhoneAction, Picked, Status, glow,
    interact, listening, preview_picker, prompt, search_field, semibold_font, status, zoom_text,
};
use super::*;
use crate::phone_models::Model;
use crate::phone_screen::{Phase as PhonePhase, Resolution, Settings, Snapshot, Toggle};
use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{Align2, Galley, Mesh, Pos2, Rect, Sense, StrokeKind, lerp, remap_clamp};

const LAMP: &str = "phone_lamp";
const ZOOM_RAIL: &str = "phone_zoom_rail";
const WIDTH_RAIL: &str = "phone_width_rail";

/// 灯开、关、换色用多久（秒）。
const LAMP_TIME: f32 = 0.4;
/// 设置第一次问到时淡入用多久（秒）。
const KNOWN_TIME: f32 = 0.22;
/// 滑块、开关走到位，名单淡入，都用这么久（秒）。
const SLIDE_TIME: f32 = 0.12;
/// 松手后组件多久没照办就不等了（秒）。
const PATIENCE: f64 = 2.0;

/// 内容离顶栏、底栏最近多少。
const EDGE: f32 = 18.0;
/// 内容不到这么宽就排不下两列，灯躺到设置上面。
const TWO_COLUMNS: f32 = 740.0;
/// 躺着的灯多高，和下面隔多少。
const LYING: f32 = 108.0;
const LYING_GAP: f32 = 26.0;
/// 立着的灯照设计稿的大小，窗口矮了照比例缩。
const STANDING: Vec2 = Vec2::new(250.0, 544.0);
/// 滑块多大；滑杆能点的地方比滑块走的范围大出多少。
const THUMB: f32 = 26.0;
const REACH: Vec2 = Vec2::new(22.0, 20.0);

/// 白底上的字。
const NIGHT: Color32 = rgb(0x12151F);
/// 说明文字。
const SOFT: Color32 = rgb(0xC9CDF2);
/// 还差一步的提醒。
const NOTICE: Color32 = rgb(0xFCD9A0);
/// 右边的读数。
const VALUE: Color32 = rgb(0xDADCF6);
/// 还没走到的刻度。
const AHEAD: Color32 = rgb(0x7D80AE);

/// 白色，`alpha` 是有多实（0 到 255）。
const fn white(alpha: u8) -> Color32 {
    Color32::from_rgba_premultiplied(alpha, alpha, alpha, alpha)
}

/// 灯亮着时的一套颜色。
struct Light {
    /// 灯面，从上往下
    face: &'static [(f32, Color32)],
    /// 灯面四周往里泛的白光：多宽、多亮
    rim: (f32, f32),
    line: Color32,
    /// 字、图标底下的圆、图标
    ink: Color32,
    disc: Color32,
    sign: Color32,
    /// 墙，从灯心往外；最外一圈离灯心多远
    wall: &'static [(f32, Color32)],
    reach: Vec2,
    /// 灯四周的光晕，远的在前、近的叠在上面：多宽、什么颜色、多亮
    halos: [(f32, Color32, f32); 2],
    /// 地上的光
    pool: (Color32, f32),
}

const COOL: Light = Light {
    face: &[
        (0.0, Color32::WHITE),
        (0.22, rgb(0xD9D5FF)),
        (0.46, rgb(0xAFB2FF)),
        (0.72, rgb(0x9CD6FA)),
        (1.0, rgb(0xF6C6EC)),
    ],
    rim: (50.0, 0.55),
    line: white(230),
    ink: rgb(0x1B1A4A),
    disc: white(240),
    sign: rgb(0x4038CC),
    wall: &[
        (0.0, rgb(0x6059DE)),
        (0.32, rgb(0x3A369A)),
        (0.62, rgb(0x1F1F58)),
        (1.0, rgb(0x101130)),
    ],
    reach: Vec2::new(660.0, 640.0),
    halos: [(170.0, rgb(0x8C88FF), 0.6), (60.0, rgb(0xB0ACFF), 0.75)],
    pool: (rgb(0xBAB4FF), 0.62),
};

/// 有一件事要用户做时换成暖色。
const WARM: Light = Light {
    face: &[
        (0.0, rgb(0xFFF1D9)),
        (0.44, rgb(0xFBCB86)),
        (1.0, rgb(0xE39A5C)),
    ],
    rim: (44.0, 0.4),
    line: white(179),
    ink: rgb(0x3A2208),
    disc: white(230),
    sign: rgb(0x8A4B0C),
    wall: &[
        (0.0, rgb(0x8A5C33)),
        (0.34, rgb(0x4E3947)),
        (0.68, rgb(0x1F1D36)),
        (1.0, rgb(0x101124)),
    ],
    reach: Vec2::new(620.0, 600.0),
    halos: [(130.0, rgb(0xFBAA50), 0.28), (46.0, rgb(0xFBBF60), 0.4)],
    pool: (rgb(0xFBB460), 0.35),
};

/// 灯关着时的墙。
const DARK_WALL: [(f32, Color32); 3] = [
    (0.0, rgb(0x24273F)),
    (0.48, rgb(0x191B2F)),
    (1.0, rgb(0x10111F)),
];
const DARK_REACH: Vec2 = Vec2::new(700.0, 640.0);

/// 灯在哪、多亮：墙上和地上的光照它来画。
#[derive(Debug, Clone, Copy, PartialEq)]
struct Scene {
    window: Rect,
    lamp: Rect,
    glow: Glow,
}

impl Scene {
    /// 墙上这一点的颜色。
    fn wall(&self, at: Pos2) -> Color32 {
        let Glow { lit, warm, .. } = self.glow;
        let away = at - self.lamp.center();
        let ring = |stops: &[(f32, Color32)], reach: Vec2| ramp(stops, (away / reach).length());
        let mut color = ring(&DARK_WALL, DARK_REACH);
        if lit > 0.0 {
            let cool = ring(COOL.wall, COOL.reach);
            let lamplight = cool.lerp_to_gamma(ring(WARM.wall, WARM.reach), warm);
            color = color.lerp_to_gamma(lamplight, lit);
            for (cool, warmer) in COOL.halos.iter().zip(&WARM.halos) {
                let blur = lerp(cool.0..=warmer.0, warm);
                let light = cool.1.lerp_to_gamma(warmer.1, warm);
                let strength = lerp(cool.2..=warmer.2, warm) * lit;
                color = color.blend(light.gamma_multiply(strength * halo(self.lamp, blur, at)));
            }
        }
        Color32::from_rgb(color.r(), color.g(), color.b())
    }
}

/// 墙上、地上的光，铺在窗口最底下。窗口和灯都没变就接着用上次算好的。
#[derive(Default)]
struct Room(Option<(Scene, Arc<Mesh>)>);

impl Room {
    fn mesh(&mut self, scene: Scene) -> Arc<Mesh> {
        if let Some((last, mesh)) = &self.0
            && *last == scene
        {
            return Arc::clone(mesh);
        }
        let mut mesh = wall_mesh(&scene);
        // 躺着的灯底下就是设置，不画地上的光
        if scene.lamp.height() > scene.lamp.width() {
            mesh.append(pool_mesh(&scene));
        }
        let mesh = Arc::new(mesh);
        self.0 = Some((scene, Arc::clone(&mesh)));
        mesh
    }
}

/// 整面墙：灯附近的格子密，光晕才圆润，远处疏一些省事。
fn wall_mesh(scene: &Scene) -> Mesh {
    let lines = |across: egui::Rangef, lamp: egui::Rangef| {
        let mut lines = vec![across.min];
        let mut at = across.min;
        while at < across.max {
            let step = if lamp.expand(110.0).contains(at) {
                10.0
            } else {
                32.0
            };
            at = (at + step).min(across.max);
            lines.push(at);
        }
        lines
    };
    let columns = lines(scene.window.x_range(), scene.lamp.x_range());
    let rows = lines(scene.window.y_range(), scene.lamp.y_range());
    let mut mesh = Mesh::default();
    for &y in &rows {
        for &x in &columns {
            let at = Pos2::new(x, y);
            mesh.colored_vertex(at, scene.wall(at));
        }
    }
    let width = columns.len() as u32;
    for row in 1..rows.len() as u32 {
        for column in 1..width {
            let below = row * width + column;
            let above = below - width;
            mesh.add_triangle(above - 1, above, below - 1);
            mesh.add_triangle(above, below, below - 1);
        }
    }
    mesh
}

/// 灯照在地上的一片光：一个扁圆，中间亮、边上没有。
fn pool_mesh(scene: &Scene) -> Mesh {
    const AROUND: u32 = 64;
    let Glow { lit, warm, .. } = scene.glow;
    let color = COOL.pool.0.lerp_to_gamma(WARM.pool.0, warm);
    let strength = lerp(COOL.pool.1..=WARM.pool.1, warm) * lit;
    let center = scene.lamp.center_bottom() + Vec2::new(0.0, 17.0);
    let size = Vec2::new(scene.lamp.width() * 0.96, 37.0);
    let mut mesh = Mesh::default();
    mesh.colored_vertex(center, color.gamma_multiply(strength));
    for i in 0..AROUND {
        let angle = std::f32::consts::TAU * i as f32 / AROUND as f32;
        mesh.colored_vertex(center + Vec2::angled(angle) * size, Color32::TRANSPARENT);
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % AROUND);
    }
    mesh
}

/// 这一页记着的东西。
pub(in crate::ui) struct PhonePage {
    /// 展开着的型号名单
    picker: Option<ModelPicker>,
    room: Room,
    /// 灯最近一次的样子：切走以后，墙照着它慢慢退去
    scene: Option<Scene>,
    /// 灯和墙的动画在真实窗口里几毫秒一帧
    stats: AnimStats,
    moving: bool,
}

impl PhonePage {
    pub(in crate::ui) fn new(ui_preview: bool) -> Self {
        Self {
            picker: ui_preview.then(preview_picker).flatten(),
            room: Room::default(),
            scene: None,
            stats: AnimStats::default(),
            moving: false,
        }
    }

    /// 主窗口画完了一帧，`started` 是几时开始画的。一段动画放完就把统计写进日志。
    pub(in crate::ui) fn frame_done(&mut self, started: std::time::Instant) {
        let moving = std::mem::take(&mut self.moving);
        if let Some(report) = self.stats.frame(started, started.elapsed(), moving) {
            report.log("手机屏页");
        }
    }

    /// 主窗口收起来了，没放完的动画不算进统计。
    pub(in crate::ui) fn hidden(&mut self) {
        self.stats.drop_run();
    }
}

impl App {
    /// 墙盖住了窗口多少（0 到 1）：切到这一页时慢慢盖上，切走时慢慢退去。
    pub(super) fn phone_shade(&mut self, ctx: &egui::Context, reduced_motion: bool) -> f32 {
        let here = self.section == Section::Phone;
        let time = if reduced_motion {
            motion::REDUCED_FADE_DURATION
        } else {
            motion::CONTENT_DURATION
        };
        let id = egui::Id::new("phone_shade");
        let shade = ctx.animate_bool_with_time(id, here, time as f32);
        let page = &mut self.phone_page;
        page.moving = shade > 0.0 && shade < 1.0;
        if !here {
            page.picker = None;
        }
        if shade == 0.0 {
            (page.scene, page.room) = (None, Room::default());
        }
        shade
    }

    pub(super) fn draw_phone_page(&mut self, ui: &mut egui::Ui, frame: &motion::ContentFrame) {
        self.perform_phone_action(PhoneAction::Peek);
        let snapshot = self.phone_snapshot();
        let error = self.form_error.clone();
        // 中间面板的裁剪范围就是顶栏、底栏之间的整块地方，连边距也在内
        let area = ui.clip_rect();
        let page = &mut self.phone_page;
        let slide = egui::emath::TSTransform::from_translation(frame.offset);
        let drawn = ui.with_visual_transform(slide, |ui| {
            ui.multiply_opacity(frame.alpha);
            draw_page(ui, area, &snapshot, &mut page.picker, error.as_deref())
        });
        let drawn = drawn.inner;
        page.moving |= drawn.glow.moving;
        page.scene = Some(Scene {
            window: ui.ctx().screen_rect(),
            lamp: drawn.lamp.translate(frame.offset),
            glow: drawn.glow,
        });
        if let Some(action) = drawn.action {
            self.perform_phone_action(action);
        }
    }

    /// 灯画好以后，把墙填进窗口最底下留好的位置。
    pub(super) fn paint_phone_wall(
        &mut self,
        ctx: &egui::Context,
        slot: egui::layers::ShapeIdx,
        shade: f32,
    ) {
        let page = &mut self.phone_page;
        let Some(scene) = page.scene.filter(|_| shade > 0.0) else {
            return;
        };
        let scene = Scene {
            window: ctx.screen_rect(),
            ..scene
        };
        let mut painter = ctx.layer_painter(egui::LayerId::background());
        painter.set_opacity(shade);
        painter.set(slot, page.room.mesh(scene));
    }
}

/// 灯上写什么、是什么气氛、底下那个按钮做什么。
struct Face {
    mood: Mood,
    name: String,
    hint: String,
    fix: Option<Fix>,
}

impl Face {
    fn new(snapshot: &Snapshot) -> Self {
        let (name, hint) = match &snapshot.phase {
            PhonePhase::Off => ("关着", "点一下打开"),
            PhonePhase::Unsupported => ("用不了", "需要 macOS 14 或更新"),
            PhonePhase::Starting => ("正在打开…", "几秒就好"),
            PhonePhase::Waiting | PhonePhase::Connected | PhonePhase::Reconnecting => {
                ("开着", "点一下关掉")
            }
            PhonePhase::NeedsPermission if snapshot.windows => {
                ("还没装驱动", "只装一次，Windows 会问两次")
            }
            PhonePhase::Installing => ("正在安装驱动", "先选「是」，再选「安装」"),
            PhonePhase::NeedsPermission => ("还没授权", "给了「辅助功能」权限，窗口才能铺满手机屏"),
            PhonePhase::Clearing(other) => (&*format!("正在关掉 {other}"), "它和手机屏不能一起用"),
            PhonePhase::Conflict(other) => (&*format!("{other} 关不掉"), "它和手机屏不能一起用"),
            PhonePhase::Failed(reason) => ("没开起来", &**reason),
        };
        let (name, hint) = (name.to_owned(), hint.to_owned());
        let Status { mood, fix, .. } = status(snapshot);
        // 远控在不在由胶囊说，这里只说手机屏自己开没开起来
        let (mood, fix) = if snapshot.phase == PhonePhase::Waiting {
            (Mood::On, None)
        } else {
            (mood, fix)
        };
        Self {
            mood,
            name,
            hint,
            fix,
        }
    }
}

/// 顶栏右边那一小块：在这一页上说手机，不说和另一台电脑连没连着。
pub(super) fn draw_pill(ui: &mut egui::Ui, snapshot: &Snapshot) {
    const PAD: f32 = 15.0;
    let (dot, text) = pill(snapshot);
    let text = ui
        .painter()
        .layout_no_wrap(text.to_owned(), medium_font(14.0), Color32::WHITE);
    let size = Vec2::new(PAD + text.size().x + 9.0 + 8.0 + PAD, 32.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 16.0, Color32::from_white_alpha(26));
    let dot_at = Pos2::new(rect.right() - PAD - 4.0, rect.center().y);
    painter.circle_filled(dot_at, 4.0, dot);
    let text_at = Pos2::new(rect.left() + PAD, rect.center().y - text.size().y / 2.0);
    painter.galley(text_at, text, Color32::WHITE);
}

/// 点的颜色和那句话。
fn pill(snapshot: &Snapshot) -> (Color32, &'static str) {
    const QUIET: Color32 = rgb(0x7E849E);
    const READY: Color32 = rgb(0xB9BEF0);
    const IN_USE: Color32 = rgb(0x4ADE80);
    match &snapshot.phase {
        PhonePhase::Off => (QUIET, "手机屏关着"),
        PhonePhase::Unsupported => (QUIET, "手机屏用不了"),
        PhonePhase::Starting | PhonePhase::Clearing(_) => (READY, "正在打开"),
        PhonePhase::Installing => (READY, "正在安装"),
        // 还认不出手机连没连着
        PhonePhase::Waiting if snapshot.windows => (READY, "手机屏开着"),
        PhonePhase::Waiting | PhonePhase::Reconnecting => (READY, "手机未连接"),
        PhonePhase::Connected if snapshot.watching => (IN_USE, "手机正在使用"),
        PhonePhase::Connected => (IN_USE, "手机连进来了"),
        PhonePhase::NeedsPermission | PhonePhase::Conflict(_) | PhonePhase::Failed(_) => {
            (rgb(0xFBBF24), "没开起来")
        }
    }
}

/// 设置那一列里每一块离列顶多远；标题、滑杆记的是中线，`(顶, 高)` 是一整块。
/// 有哪几段可调，决定设置那一列多高。
#[derive(Debug, Clone, Copy)]
struct Parts {
    resolution: bool,
    /// 下面的方片有几排
    tiles: usize,
}

impl Parts {
    /// 还没问到设置时照最常见的留地方。
    fn new(snapshot: &Snapshot) -> Self {
        let settings = snapshot.settings.as_ref();
        if snapshot.windows {
            return Self {
                resolution: false,
                tiles: usize::from(settings.is_none_or(|settings| settings.driver)),
            };
        }
        Self {
            resolution: settings.is_none_or(|settings| resolution(settings).is_some()),
            tiles: 2,
        }
    }
}

struct Rows {
    label: f32,
    name: (f32, f32),
    card: f32,
    text_title: f32,
    strip: (f32, f32),
    zoom: f32,
    split: f32,
    width_title: f32,
    width: f32,
    width_notes: f32,
    card_bottom: f32,
    tiles: [f32; 2],
    tile: f32,
    bottom: f32,
}

impl Rows {
    /// `roomy` 是上下间距有多宽松（0 到 1），1 就是设计稿的样子。
    fn new(roomy: f32, parts: Parts) -> Self {
        let m = |tight: f32, loose: f32| lerp(tight..=loose, roomy);
        let name = (m(20.0, 22.0), m(50.0, 60.0));
        let card = name.0 + name.1 + m(14.0, 22.0);
        let text_title = card + m(27.0, 31.0);
        let strip = (text_title + m(22.0, 25.0), m(46.0, 54.0));
        let zoom = strip.0 + strip.1 + m(23.0, 28.0);
        let split = zoom + m(25.0, 32.0);
        let width_title = split + m(27.0, 32.0);
        let width = width_title + m(30.0, 34.0);
        let width_notes = width + 26.0;
        let card_bottom = if parts.resolution {
            width_notes + m(20.0, 25.0)
        } else {
            split
        };
        let (gap, tile) = (m(10.0, 12.0), m(86.0, 98.0));
        let tiles = [card_bottom + gap, card_bottom + 2.0 * gap + tile];
        Self {
            label: m(10.0, 11.0),
            name,
            card,
            text_title,
            strip,
            zoom,
            split,
            width_title,
            width,
            width_notes,
            card_bottom,
            tiles,
            tile,
            bottom: card_bottom + parts.tiles as f32 * (gap + tile),
        }
    }
}

/// 灯和设置各摆在哪。
struct Plan {
    /// 设置那一列的左边、宽，和第一行离顶栏多远
    left: f32,
    width: f32,
    top: f32,
    rows: Rows,
    /// 立着的灯；窗口窄时没有，灯躺在设置上面
    lamp: Option<Rect>,
}

impl Plan {
    /// `extra` 是设置上面还要让出多高（报错的那一行）。
    fn new(area: Rect, parts: Parts, extra: f32) -> Self {
        let (pad, span) = content_span(area.width());
        let left = area.left() + pad;
        if span < TWO_COLUMNS {
            return Self {
                left,
                width: span,
                top: EDGE,
                rows: Rows::new(0.5, parts),
                lamp: None,
            };
        }
        // 窗口越宽，两边留得越多
        let inset = remap_clamp(span, 876.0..=CONTENT_MAX, 0.0..=46.0);
        let width = remap_clamp(span, TWO_COLUMNS..=CONTENT_MAX, 460.0..=572.0);
        let [tight, loose] = [0.0, 1.0].map(|roomy| Rows::new(roomy, parts).bottom + extra);
        let room = area.height() - 2.0 * EDGE;
        let rows = Rows::new(remap_clamp(room, tight..=loose, 0.0..=1.0), parts);
        let top = (area.height() - rows.bottom - extra) / 2.0 - 14.0;
        // 灯摆在设置右边那块地方的正中，上下至少留出一个按钮
        let from = left + inset + width;
        let to = left + span - inset * 0.83;
        let height = (area.height() - 136.0).clamp(300.0, STANDING.y);
        let center = Pos2::new((from + to) / 2.0, area.center().y);
        Self {
            left: left + inset,
            width,
            top: top.max(EDGE),
            rows,
            lamp: Some(Rect::from_center_size(
                center,
                STANDING * height / STANDING.y,
            )),
        }
    }
}

/// 画完一页，用户做了什么、灯在哪。
struct Drawn {
    action: Option<PhoneAction>,
    lamp: Rect,
    glow: Glow,
}

/// 画出整页。`area` 是顶栏和底栏之间的整块地方。
fn draw_page(
    ui: &mut egui::Ui,
    area: Rect,
    snapshot: &Snapshot,
    picker: &mut Option<ModelPicker>,
    error: Option<&str>,
) -> Drawn {
    let face = Face::new(snapshot);
    let glow = glow(ui.ctx(), egui::Id::new(LAMP), face.mood, LAMP_TIME);
    let settings = snapshot.settings.as_ref();
    let error = error.map(|text| paragraph(ui, text, 13.5, rgb(0xFCA5A5), 440.0, Align::Min));
    let extra = error.as_ref().map_or(0.0, |text| text.size().y + 14.0);
    let mut plan = Plan::new(area, Parts::new(snapshot), extra);
    let supported = snapshot.phase != PhonePhase::Unsupported;
    if !supported && let Some(lamp) = &mut plan.lamp {
        *lamp = Rect::from_center_size(area.center(), lamp.size());
    }

    let ctx = ui.ctx().clone();
    let known = egui::Id::new("phone_known");
    let known = ctx.animate_bool_with_time(known, settings.is_some(), KNOWN_TIME);

    let mut did = None;
    let mut lamp = plan.lamp;
    let mut name = Rect::NOTHING;
    // 右边多留一条给滚动条，不压着卡片
    let column = Rect::from_x_y_ranges(
        plan.left - 16.0..=plan.left + plan.width + 14.0,
        area.y_range(),
    );
    let mut column = ui.new_child(egui::UiBuilder::new().max_rect(column));
    egui::ScrollArea::vertical()
        .id_salt("phone_page")
        .auto_shrink(false)
        .show(&mut column, |ui| {
            let above = if lamp.is_none() {
                LYING + LYING_GAP
            } else {
                0.0
            };
            let height = plan.top + above + extra + plan.rows.bottom + EDGE;
            let (_, page) = ui.allocate_space(Vec2::new(plan.width, height));
            let mut top = page.top() + plan.top;
            if lamp.is_none() {
                let lying =
                    Rect::from_min_size(Pos2::new(plan.left, top), Vec2::new(plan.width, LYING));
                did = draw_lamp(ui, lying, &face, glow, supported);
                lamp = Some(lying);
                top += above;
            }
            if let Some(error) = error {
                let at = Pos2::new(plan.left, top);
                ui.painter().galley(at, error, Color32::WHITE);
                top += extra;
            }
            let Some(settings) = settings else { return };
            let column = Rect::from_min_size(
                Pos2::new(plan.left, top),
                Vec2::new(plan.width, plan.rows.bottom),
            );
            ui.multiply_opacity(known);
            let (row, clicked) = draw_name(ui, column, &plan.rows, &settings.device);
            name = row;
            if clicked {
                *picker = Some(ModelPicker::open());
            }
            did = did
                .take()
                .or(draw_text_size(
                    ui,
                    column,
                    &plan.rows,
                    settings,
                    snapshot.windows,
                ))
                .or(draw_resolution(ui, column, &plan.rows, settings))
                .or(if snapshot.windows {
                    draw_driver(ui, column, &plan.rows, settings, snapshot)
                } else {
                    draw_tiles(ui, column, &plan.rows, settings, snapshot)
                });
        });
    if let Some(standing) = plan.lamp {
        did = did.or(draw_lamp(ui, standing, &face, glow, supported));
    }

    let shown =
        ctx.animate_bool_with_time(egui::Id::new("phone_picker"), picker.is_some(), SLIDE_TIME);
    if let Some(open) = picker {
        let current = settings.map_or("", |settings| settings.device.as_str());
        match draw_picker(&ctx, name, open, current, shown) {
            Some(Picked::Model(full)) => {
                *picker = None;
                did = Some(PhoneAction::SetModel(full));
            }
            Some(Picked::Nothing) => *picker = None,
            None => {}
        }
    }
    Drawn {
        action: did,
        lamp: lamp.unwrap_or(area),
        glow,
    }
}

/// 会折行的小字。`align` 是每一行往哪边靠：居中时，画的位置就是正中。
fn paragraph(
    ui: &egui::Ui,
    text: &str,
    size: f32,
    ink: Color32,
    width: f32,
    align: Align,
) -> Arc<Galley> {
    let format = TextFormat {
        line_height: Some(size + 6.0),
        ..TextFormat::simple(FontId::proportional(size), ink)
    };
    let mut job = LayoutJob::single_section(text.to_owned(), format);
    job.wrap = TextWrapping::wrap_at_width(width);
    job.halign = align;
    ui.painter().layout_job(job)
}

/// 只占一行的字，放不下就用省略号。
fn one_line(ui: &egui::Ui, text: &str, font: FontId, ink: Color32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, ink);
    job.wrap = TextWrapping::truncate_at_width(width);
    ui.painter().layout_job(job)
}

/// 总开关：一盏手机形状的灯，整块都能点。横着放时图标在左、字在右，按钮在灯里面。
fn draw_lamp(
    ui: &mut egui::Ui,
    lamp: Rect,
    face: &Face,
    glow: Glow,
    can_switch: bool,
) -> Option<PhoneAction> {
    let resp = interact(ui, lamp, egui::Id::new(LAMP), can_switch);
    let hovered = can_switch && resp.hovered();
    let switched = resp.clicked();
    if face.mood == Mood::Todo {
        // 这时灯上写的是原因，没写点了会怎样
        resp.on_hover_text("点一下关掉");
    }
    let Glow { lit, warm, .. } = glow;
    let mix = |pick: fn(&Light) -> Color32| pick(&COOL).lerp_to_gamma(pick(&WARM), warm);
    let lying = lamp.width() > lamp.height();
    let scale = if lying {
        0.75
    } else {
        lamp.height() / STANDING.y
    };
    let radius = 50.0 * scale;
    let painter = ui.painter().clone();
    if lit < 1.0 {
        let body = white(if hovered { 24 } else { 11 }).gamma_multiply(1.0 - lit);
        let line = Stroke::new(1.5_f32, white(77).gamma_multiply(1.0 - lit));
        painter.rect(lamp, radius, body, line, StrokeKind::Inside);
    }
    if lit > 0.0 {
        let degrees = if lying { 78.0 } else { 168.0 };
        let blur = lerp(COOL.rim.0..=WARM.rim.0, warm);
        let bright = lerp(COOL.rim.1..=WARM.rim.1, warm);
        gradient_rect(&painter, lamp, radius, |at| {
            let down = along(lamp, degrees, at);
            let color = ramp(COOL.face, down).lerp_to_gamma(ramp(WARM.face, down), warm);
            let rim = Color32::WHITE.gamma_multiply((1.0 - halo(lamp, blur, at)) * bright);
            color.blend(rim).gamma_multiply(lit)
        });
        let line = Stroke::new(1.5_f32, mix(|l| l.line).gamma_multiply(lit));
        let shine = white(if hovered { 30 } else { 0 }).gamma_multiply(lit);
        painter.rect(lamp, radius, shine, line, StrokeKind::Inside);
    }

    let ink = rgb(0xE6E8F6).lerp_to_gamma(mix(|l| l.ink), lit);
    let disc = 96.0 * scale;
    let draw_disc = |center: Pos2| {
        let fill = white(33).lerp_to_gamma(mix(|l| l.disc), lit);
        painter.circle_filled(center, disc / 2.0, fill);
        let sign = Color32::WHITE.lerp_to_gamma(mix(|l| l.sign), lit);
        power_icon(&painter, center, 42.0 * scale, sign);
    };
    let fix = face.fix.as_ref();
    // 正在办：收成淡淡一块，不再像能点的样子。横着时它在灯里面，跟着灯上的字走
    let (fill, label_ink) = match fix {
        Some(Fix { action: None, .. }) if lying => (ink.gamma_multiply(0.14), ink),
        Some(Fix { action: None, .. }) => (white(36), VALUE),
        _ => (Color32::WHITE, NIGHT),
    };
    let label = fix.map(|fix| one_line(ui, &fix.label, semibold_font(16.0), label_ink, 260.0));
    let button = |width: f32| {
        let text = label.as_ref().map_or(0.0, |label| label.size().x);
        Vec2::new((text + 52.0).max(width), 46.0)
    };
    let button = if lying {
        let size = button(0.0);
        draw_disc(lamp.left_center() + Vec2::new(18.0 + disc / 2.0, 0.0));
        let left = lamp.left() + disc + 36.0;
        let button = Rect::from_center_size(
            lamp.right_center() - Vec2::new(31.0 + size.x / 2.0, 0.0),
            size,
        );
        let end = if fix.is_some() {
            button.left() - 16.0
        } else {
            lamp.right() - 24.0
        };
        let name = one_line(ui, &face.name, semibold_font(20.0), ink, end - left);
        let hint = paragraph(ui, &face.hint, 14.0, ink, end - left, Align::Min);
        let height = name.size().y + 2.0 + hint.size().y;
        let mut at = Pos2::new(left, lamp.center().y - height / 2.0);
        let below = name.size().y + 2.0;
        painter.galley(at, name, ink);
        at.y += below;
        painter.galley(at, hint, ink);
        button
    } else {
        // 字号取整，拖着窗口改大小时不会每个像素都多存一份字
        let name_font = semibold_font((21.0 * scale).round().max(17.0));
        let hint_size = (14.0 * scale).round().max(13.0);
        let name = one_line(ui, &face.name, name_font, ink, lamp.width() - 20.0);
        let hint = paragraph(
            ui,
            &face.hint,
            hint_size,
            ink,
            lamp.width() - 36.0,
            Align::Center,
        );
        let gap = 20.0 * scale;
        let height = disc + gap + name.size().y + 4.0 + hint.size().y;
        let mut at = Pos2::new(lamp.center().x, lamp.center().y - height / 2.0);
        draw_disc(at + Vec2::new(0.0, disc / 2.0));
        at.y += disc + gap;
        let below = name.size().y + 4.0;
        painter.galley(at - Vec2::new(name.size().x / 2.0, 0.0), name, ink);
        at.y += below;
        painter.galley(at, hint, ink);
        Rect::from_center_size(
            lamp.center_bottom() + Vec2::new(0.0, 14.0 + 23.0),
            button(180.0 * scale.max(0.8)),
        )
    };
    let switched = switched.then_some(PhoneAction::Enable(face.mood == Mood::Off));
    let (Some(fix), Some(label)) = (fix, label) else {
        return switched;
    };
    let mut resp = ui.interact(button, egui::Id::new("phone_fix"), Sense::click());
    if fix.action.is_some() {
        resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    let fill = if resp.hovered() && fix.action.is_some() {
        rgb(0xE6E8F8)
    } else {
        fill
    };
    painter.rect_filled(button, button.height() / 2.0, fill);
    painter.galley(button.center() - label.size() / 2.0, label, label_ink);
    // 正在办也接住这一下，不能漏到灯上把手机屏关掉
    if resp.clicked() {
        return fix.action.clone();
    }
    switched
}

/// 能调的分辨率；只有一档就等于不能调。
fn resolution(settings: &Settings) -> Option<&Resolution> {
    settings.resolution.as_ref().filter(|r| r.stops.len() > 1)
}

/// 型号那一行：大字是现在这一台，点一下展开名单。返回它占的地方、点没点。
fn draw_name(ui: &egui::Ui, column: Rect, rows: &Rows, device: &str) -> (Rect, bool) {
    let painter = ui.painter();
    let label = column.min + Vec2::new(0.0, rows.label);
    let font = FontId::proportional(15.0);
    painter.text(label, Align2::LEFT_CENTER, "手机型号", font, SOFT);

    let (top, height) = rows.name;
    let room = column.width() - 40.0;
    // 名字长了先缩小，缩到头还放不下才用省略号
    let full = (height * 0.74).round();
    let wide = painter.layout_no_wrap(device.to_owned(), semibold_font(full), Color32::WHITE);
    let size = (full * (room / wide.size().x).min(1.0)).floor().max(26.0);
    let name = one_line(ui, device, semibold_font(size), Color32::WHITE, room);
    let row = Rect::from_min_size(
        column.min + Vec2::new(-12.0, top),
        Vec2::new(name.size().x + 64.0, height),
    );
    let resp = interact(ui, row, egui::Id::new("phone_name"), true);
    if resp.hovered() {
        painter.rect_filled(row, 16.0, white(16));
    }
    let middle = row.center().y;
    let tip = Pos2::new(column.left() + name.size().x + 27.0, middle + 3.0);
    let at = Pos2::new(column.left(), middle - name.size().y / 2.0);
    painter.galley(at, name, Color32::WHITE);
    let arrow = [(-9.0, -4.5), (0.0, 4.5), (9.0, -4.5)];
    painter.add(egui::Shape::line(
        arrow.map(|(x, y)| tip + Vec2::new(x, y)).to_vec(),
        Stroke::new(3.0_f32, Color32::WHITE),
    ));
    (row, resp.clicked())
}

/// 正按着的滑杆拖到了哪一档；松手以后，组件照办之前先停在选好的那一档。
#[derive(Debug, Clone, Copy, Default)]
struct Hold {
    dragging: Option<usize>,
    /// 选了哪一档、什么时候选的
    chosen: Option<(usize, f64)>,
}

/// 一根滑杆：从左到右 `stops` 档，现在在第 `current` 档。
struct Slider {
    id: &'static str,
    /// 滑块走的那条线，两头是第一档和最后一档
    rail: Rect,
    stops: usize,
    current: usize,
}

impl Slider {
    /// 滑块该停在第几档，和刚刚换到的那一档。`jump` 是点别处要直接去的那一档。
    fn drive(&self, ui: &egui::Ui, jump: Option<usize>) -> (usize, Option<usize>) {
        let id = egui::Id::new(self.id);
        let resp = ui
            .interact(self.rail.expand2(REACH), id, Sense::click_and_drag())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let last = (self.stops - 1) as f32;
        let under = resp
            .interact_pointer_pos()
            .map(|at| remap_clamp(at.x, self.rail.x_range(), 0.0..=last).round() as usize);
        let now = ui.input(|input| input.time);
        let mut hold: Hold = ui.data(|data| data.get_temp(id)).unwrap_or_default();
        let mut picked = jump;
        if resp.is_pointer_button_down_on() {
            hold.dragging = under.or(hold.dragging);
        } else {
            // 按下和松开挤在同一帧里时没有「拖」，只有「点」
            let dragged = hold.dragging.take();
            if dragged.is_some() || resp.clicked() {
                picked = under.or(dragged);
            }
        }
        hold.chosen = hold
            .chosen
            .filter(|(stop, at)| *stop != self.current && now - at < PATIENCE);
        let target = hold.chosen.map_or(self.current, |(stop, _)| stop);
        let picked = picked.filter(|stop| *stop != target);
        if let Some(stop) = picked {
            hold.chosen = Some((stop, now));
            let wait = std::time::Duration::from_secs_f64(PATIENCE);
            ui.ctx().request_repaint_after(wait);
        }
        ui.data_mut(|data| data.insert_temp(id, hold));
        let at = hold.dragging.or(picked).unwrap_or(target);
        (at, picked)
    }

    /// 画杆和滑块。`past` 是杆两头比滑块走的线多出多少，`marks` 是杆上的刻度：第几档、多大。
    fn paint(&self, ui: &egui::Ui, at: usize, past: f32, marks: &[(usize, f32)]) {
        let painter = ui.painter();
        let part = |stop: usize| stop as f32 / (self.stops - 1) as f32;
        let slide = egui::Id::new(self.id).with("thumb");
        let part_now = ui
            .ctx()
            .animate_value_with_time(slide, part(at), SLIDE_TIME);
        let spot = |part: f32| Pos2::new(lerp(self.rail.x_range(), part), self.rail.center().y);
        let thumb = spot(part_now);
        let line = Rect::from_center_size(
            self.rail.center(),
            Vec2::new(self.rail.width() + 2.0 * past, 4.0),
        );
        painter.rect_filled(line, 2.0, white(66));
        painter.rect_filled(line.with_max_x(thumb.x), 2.0, Color32::WHITE);
        for &(stop, size) in marks {
            let spot = spot(part(stop));
            let color = if spot.x <= thumb.x + 1.0 {
                Color32::WHITE
            } else {
                AHEAD
            };
            painter.circle_filled(spot, size / 2.0, color);
        }
        let shadow = egui::epaint::Shadow {
            offset: [0, 4],
            blur: 12,
            spread: 0,
            color: rgb(0x040518).gamma_multiply(0.5),
        };
        let around = Rect::from_center_size(thumb, Vec2::splat(THUMB));
        painter.add(shadow.as_shape(around, THUMB / 2.0));
        painter.circle_filled(thumb, THUMB / 2.0, Color32::WHITE);
    }
}

/// 卡片里一段的标题，右边是读数。
fn section(ui: &egui::Ui, inner: Rect, y: f32, title: &str, value: &str) {
    let painter = ui.painter();
    let left = Pos2::new(inner.left(), y);
    painter.text(
        left,
        Align2::LEFT_CENTER,
        title,
        semibold_font(17.0),
        Color32::WHITE,
    );
    let right = Pos2::new(inner.right(), y);
    let font = FontId::proportional(15.0);
    painter.text(right, Align2::RIGHT_CENTER, value, font, VALUE);
}

/// 文字大小：上面照现在的大小写一行，下面一根滑杆。装着两段的那张卡片也在这里画。
fn draw_text_size(
    ui: &egui::Ui,
    column: Rect,
    rows: &Rows,
    settings: &Settings,
    windows: bool,
) -> Option<PhoneAction> {
    let y = |offset: f32| column.top() + offset;
    let card = Rect::from_x_y_ranges(column.x_range(), y(rows.card)..=y(rows.card_bottom));
    let painter = ui.painter();
    glass(painter, card, 26.0, false);
    let inner = card.shrink2(Vec2::new(26.0, 0.0));
    let zoom = y(rows.zoom);
    let slider = Slider {
        id: ZOOM_RAIL,
        rail: Rect::from_x_y_ranges(inner.left() + 55.0..=inner.right() - 59.0, zoom..=zoom),
        stops: usize::from(MAX_ZOOM) + 1,
        current: usize::from(settings.zoom.min(MAX_ZOOM)),
    };
    let (at, picked) = slider.drive(ui, None);
    let level = u8::try_from(at).unwrap_or(MAX_ZOOM);
    // Windows 上整块屏一起放大
    let value = if windows {
        zoom_text(level, true)
    } else {
        format!("终端和代码编辑器{}", zoom_text(level, false))
    };
    section(ui, inner, y(rows.text_title), "文字大小", &value);

    let (top, height) = rows.strip;
    let strip = Rect::from_x_y_ranges(inner.x_range(), y(top)..=y(top + height));
    painter.rect_filled(strip, 15.0, rgb(0x0B0C20));
    let size = 15.0 + 1.6 * f32::from(level);
    let mut line = LayoutJob::default();
    for (text, color) in [
        (prompt(windows), rgb(0x7CE3A1)),
        ("git status", rgb(0xE3E6FA)),
    ] {
        let format = TextFormat::simple(FontId::monospace(size), color);
        line.append(text, 0.0, format);
    }
    let line = painter.layout_job(line);
    let at_line = strip.left_center() + Vec2::new(20.0, -line.size().y / 2.0);
    let cursor = Rect::from_center_size(
        Pos2::new(at_line.x + line.size().x + 0.62 * size, strip.center().y),
        Vec2::new(0.58 * size, 1.15 * size),
    );
    painter.galley(at_line, line, Color32::WHITE);
    painter.rect_filled(cursor, 1.0, rgb(0xA6ABFF));

    for (x, align, size) in [
        (inner.left(), Align2::LEFT_CENTER, 14.0),
        (inner.right(), Align2::RIGHT_CENTER, 22.0),
    ] {
        let at = Pos2::new(x, zoom);
        painter.text(at, align, "A", semibold_font(size), Color32::WHITE);
    }
    let marks: Vec<(usize, f32)> = (0..slider.stops).map(|stop| (stop, 10.0)).collect();
    slider.paint(ui, at, 0.0, &marks);
    picked.map(|_| PhoneAction::SetZoom(level))
}

/// 分辨率：越往右装得越多，杆上的一点是最清晰的那一档。杆下面的字也能点。
fn draw_resolution(
    ui: &egui::Ui,
    column: Rect,
    rows: &Rows,
    settings: &Settings,
) -> Option<PhoneAction> {
    let resolution = resolution(settings)?;
    let y = |offset: f32| column.top() + offset;
    let painter = ui.painter();
    painter.hline(
        column.x_range(),
        y(rows.split),
        Stroke::new(1.0_f32, white(33)),
    );
    let inner = column.shrink2(Vec2::new(26.0, 0.0));
    let ends = inner.x_range().shrink(THUMB / 2.0);
    let last = resolution.stops.len() - 1;
    let stop_of = |width: u32| resolution.stops.iter().position(|(w, _)| *w == width);
    let sharpest = resolution.sharpest.and_then(stop_of);

    let mut notes = vec![
        (0, inner.left(), Align2::LEFT_CENTER, "默认"),
        (last, inner.right(), Align2::RIGHT_CENTER, "装得最多"),
    ];
    if let Some(stop) = sharpest {
        let x = lerp(ends, stop as f32 / last as f32);
        // 离两头太近就不写，字会叠在一起
        if x - inner.left() > 62.0 && inner.right() - x > 92.0 {
            notes.push((stop, x, Align2::CENTER_CENTER, "最清晰"));
        }
    }
    let mut jump = None;
    for (stop, x, align, text) in notes {
        let font = FontId::proportional(13.0);
        let text = painter.layout_no_wrap(text.to_owned(), font, SOFT);
        let place = align.anchor_size(Pos2::new(x, y(rows.width_notes)), text.size());
        let id = egui::Id::new(("phone_width_note", stop));
        let resp = interact(ui, place.expand2(Vec2::new(8.0, 4.0)), id, true);
        let ink = if resp.hovered() { Color32::WHITE } else { SOFT };
        painter.galley_with_override_text_color(place.min, text, ink);
        jump = jump.or(resp.clicked().then_some(stop));
    }

    let rail = y(rows.width);
    let slider = Slider {
        id: WIDTH_RAIL,
        rail: Rect::from_x_y_ranges(ends, rail..=rail),
        stops: last + 1,
        current: stop_of(resolution.width).unwrap_or(0),
    };
    let (at, picked) = slider.drive(ui, jump);
    let mark = sharpest.map(|stop| (stop, 8.0));
    slider.paint(ui, at, THUMB / 2.0, mark.as_slice());
    let (width, height) = resolution.stops[at.min(last)];
    let value = format!("{width} × {height} 点");
    section(ui, inner, y(rows.width_title), "分辨率", &value);
    picked.map(|_| PhoneAction::SetResolution(width))
}

/// 卡片、方片的底：一层半透明的白，带一圈细边。
fn glass(painter: &egui::Painter, rect: Rect, radius: f32, hovered: bool) {
    let line = Stroke::new(1.0_f32, white(41));
    let fill = white(if hovered { 33 } else { 23 });
    painter.rect(rect, radius, fill, line, StrokeKind::Inside);
}

/// 几个开关，两个一排；整张方片都能点。
fn draw_tiles(
    ui: &egui::Ui,
    column: Rect,
    rows: &Rows,
    settings: &Settings,
    snapshot: &Snapshot,
) -> Option<PhoneAction> {
    let host = &snapshot.host.name;
    let toolbar = format!("在 {host} 里隐藏了工具栏，就把它关掉");
    let can_ask = listening(&snapshot.phase);
    let mut tiles = vec![
        (
            Toggle::Gestures,
            settings.gestures,
            "触控手势",
            "单指滚动，长按选择，长按后松开是右键",
        ),
        (
            Toggle::Screenshot,
            settings.screenshot,
            "截图键",
            "小横条左边多一个相机，把当前窗口截到剪贴板",
        ),
    ];
    if let Some(on) = settings.toolbar_room {
        tiles.push((Toggle::ToolbarRoom, on, "给工具栏留位置", &toolbar));
    }
    tiles.push((
        Toggle::DockOff,
        settings.dock_off,
        "程序坞留在 Mac",
        "不让它跑到手机屏上",
    ));
    let gap = rows.tiles[1] - rows.tiles[0] - rows.tile;
    let half = (column.width() - gap) / 2.0;
    let count = tiles.len();
    let mut did = None;
    for (index, (option, on, title, hint)) in tiles.into_iter().enumerate() {
        // 最后剩一张单着的，占满一排
        let alone = index + 1 == count && index % 2 == 0;
        let width = if alone { column.width() } else { half };
        let left = (index % 2) as f32 * (half + gap);
        let tile = Rect::from_min_size(
            column.min + Vec2::new(left, rows.tiles[index / 2]),
            Vec2::new(width, rows.tile),
        );
        let missing = option == Toggle::Screenshot && on && !settings.recording_allowed;
        let resp = interact(ui, tile, egui::Id::new(("phone_tile", index)), true);
        let painter = ui.painter();
        glass(painter, tile, 22.0, resp.hovered());
        let roomy = remap_clamp(rows.tile, 86.0..=98.0, 0.0..=1.0);
        let title_y = tile.top() + lerp(25.0..=30.0, roomy);
        painter.text(
            Pos2::new(tile.left() + 20.0, title_y),
            Align2::LEFT_CENTER,
            title,
            semibold_font(16.0),
            Color32::WHITE,
        );
        draw_switch(ui, Pos2::new(tile.right() - 43.0, title_y), option, on);
        let hint_at = Pos2::new(tile.left() + 20.0, title_y + lerp(16.0..=18.0, roomy));
        if missing && can_ask {
            let font = FontId::proportional(13.0);
            let hint = one_line(ui, "还要允许录屏，才能截图", font, NOTICE, width - 116.0);
            let middle = hint_at.y + 13.0;
            painter.galley(
                Pos2::new(hint_at.x, middle - hint.size().y / 2.0),
                hint,
                Color32::WHITE,
            );
            let label = one_line(ui, "去允许", semibold_font(13.0), NIGHT, 80.0);
            let button = Rect::from_center_size(
                Pos2::new(tile.right() - 51.0, middle),
                Vec2::new(62.0, 26.0),
            );
            let allow = interact(ui, button, egui::Id::new("phone_allow"), true);
            let fill = if allow.hovered() {
                rgb(0xE6E8F8)
            } else {
                Color32::WHITE
            };
            painter.rect_filled(button, 13.0, fill);
            painter.galley(button.center() - label.size() / 2.0, label, NIGHT);
            if allow.clicked() {
                did = Some(PhoneAction::AllowRecording);
            }
        } else {
            let (hint, ink) = if missing {
                ("打开手机屏后，再来允许录屏", NOTICE)
            } else {
                (hint, SOFT)
            };
            let hint = paragraph(ui, hint, 13.0, ink, width - 40.0, Align::Min);
            painter.galley(hint_at, hint, ink);
        }
        if resp.clicked() {
            did = Some(PhoneAction::SetOption(option, !on));
        }
    }
    did
}

/// Windows 上的一张方片：手机屏的驱动，不用了从这里卸掉。
fn draw_driver(
    ui: &egui::Ui,
    column: Rect,
    rows: &Rows,
    settings: &Settings,
    snapshot: &Snapshot,
) -> Option<PhoneAction> {
    if !settings.driver {
        return None;
    }
    let tile = Rect::from_min_size(
        column.min + Vec2::new(0.0, rows.tiles[0]),
        Vec2::new(column.width(), rows.tile),
    );
    let painter = ui.painter();
    glass(painter, tile, 22.0, false);
    let off = snapshot.phase == PhonePhase::Off;
    let hint = if off {
        "卸掉以后，再打开手机屏要重新装一次"
    } else {
        "想卸掉它，先关掉手机屏"
    };
    let left = tile.left() + 26.0;
    let title = Pos2::new(left, tile.center().y - 12.0);
    let font = semibold_font(16.0);
    painter.text(title, Align2::LEFT_CENTER, "显示驱动", font, Color32::WHITE);
    let below = Pos2::new(left, tile.center().y + 13.0);
    let font = FontId::proportional(13.0);
    painter.text(below, Align2::LEFT_CENTER, hint, font, SOFT);
    if !off {
        return None;
    }
    let (label, fill, ink) = if snapshot.asked {
        ("正在卸载…", white(36), VALUE)
    } else {
        ("卸载", Color32::WHITE, NIGHT)
    };
    let label = one_line(ui, label, semibold_font(14.0), ink, 120.0);
    let size = Vec2::new(label.size().x + 36.0, 34.0);
    let button = Rect::from_center_size(
        tile.right_center() - Vec2::new(26.0 + size.x / 2.0, 0.0),
        size,
    );
    let resp = interact(ui, button, egui::Id::new("phone_driver"), !snapshot.asked);
    let fill = if resp.hovered() && !snapshot.asked {
        rgb(0xE6E8F8)
    } else {
        fill
    };
    painter.rect_filled(button, 17.0, fill);
    painter.galley(button.center() - label.size() / 2.0, label, ink);
    resp.clicked().then_some(PhoneAction::RemoveDriver)
}

/// 开关，`center` 是它的中心。
fn draw_switch(ui: &egui::Ui, center: Pos2, option: Toggle, on: bool) {
    let id = egui::Id::new(("phone_switch", format!("{option:?}")));
    let part = ui.ctx().animate_bool_with_time(id, on, SLIDE_TIME);
    let body = Rect::from_center_size(center, Vec2::new(46.0, 26.0));
    let painter = ui.painter();
    let fill = white(56).lerp_to_gamma(rgb(0x8782FF), part);
    painter.rect_filled(body, 13.0, fill);
    let knob = Pos2::new(lerp(body.x_range().shrink(13.0), part), center.y);
    painter.circle_filled(knob, 10.0, Color32::WHITE);
}

/// 型号名单：盖在整个窗口最上面，从型号那一行往下展开。点外面只收起，碰不到底下的东西。
fn draw_picker(
    ctx: &egui::Context,
    name: Rect,
    picker: &mut ModelPicker,
    current: &str,
    shown: f32,
) -> Option<Picked> {
    const MARGIN: f32 = 14.0;
    const FIELD: f32 = 44.0;
    const ROWS: f32 = 7.5;
    /// 窗口再矮也要看得到这么多排，宁可盖住型号那一行
    const LEAST: f32 = 4.5;
    let window = ctx.screen_rect();
    let head = MARGIN + FIELD + 8.0;
    let top = name.bottom() + 8.0;
    let room = window.bottom() - 16.0 - top - head;
    let size = Vec2::new(380.0, head + room.clamp(LEAST * ROW, ROWS * ROW));
    let top = top.min(window.bottom() - 16.0 - size.y);
    let card = Rect::from_min_size(Pos2::new(name.left(), top), size);
    egui::Area::new(egui::Id::new("phone_models"))
        .order(egui::Order::Foreground)
        .fixed_pos(window.min)
        .constrain(false)
        .fade_in(false)
        .show(ctx, |ui| {
            ui.set_min_size(window.size());
            // 白底的卡片，滚动条、光标也要用浅色界面的
            *ui.visuals_mut() = egui::Visuals::light();
            ui.set_opacity(shown);
            let outside = ui.interact(window, ui.id().with("outside"), Sense::click());
            ui.interact(card, ui.id().with("card"), Sense::click());
            let shadow = egui::epaint::Shadow {
                offset: [0, 34],
                blur: 60,
                spread: 0,
                color: rgb(0x040518).gamma_multiply(0.8),
            };
            ui.painter().add(shadow.as_shape(card.shrink(18.0), 24.0));
            ui.painter().rect_filled(card, 24.0, Color32::WHITE);

            let field = Rect::from_min_size(
                card.min + Vec2::splat(MARGIN),
                Vec2::new(card.width() - 2.0 * MARGIN, FIELD),
            );
            let colors = FieldColors {
                ink: NIGHT,
                icon: rgb(0x5B637A),
                hint: rgb(0x767D92),
                line: rgb(0xC3CBDC),
            };
            let (edited, done) = search_field(ui, field, 14.0, picker, &colors);
            if done.is_some() || outside.clicked() {
                return done.or(Some(Picked::Nothing));
            }
            // 底下留一点，不让圆角外面露出方角
            let list = Rect::from_min_max(
                Pos2::new(card.left(), card.top() + head),
                card.max - Vec2::new(0.0, 6.0),
            );
            draw_models(ui, list, picker, current, edited.changed())
        })
        .inner
}

/// 名单里一排多高。
const ROW: f32 = 46.0;

/// 只画看得见的几排。返回点到的那一台。
fn draw_models(
    ui: &mut egui::Ui,
    list: Rect,
    picker: &mut ModelPicker,
    current: &str,
    searched: bool,
) -> Option<Picked> {
    // 头一遍只量大小，画不出来，滚动的位置留到下一遍
    let fresh = !ui.is_sizing_pass() && std::mem::take(&mut picker.fresh);
    let models = picker.found();
    if models.is_empty() {
        let (text, ink) = (picker.not_found(), rgb(0x5B637A));
        let text = paragraph(ui, &text, 14.0, ink, list.width() - 60.0, Align::Center);
        let at = list.center_top() + Vec2::new(0.0, 26.0);
        ui.painter().galley(at, text, ink);
        return None;
    }
    let mut area = egui::ScrollArea::vertical()
        .id_salt("phone_model_rows")
        .auto_shrink(false);
    if fresh {
        // 现在这一台放在第二排，上面看得到邻居
        let at = models.iter().position(|model| model.title() == current);
        area = area.vertical_scroll_offset(at.unwrap_or(0).saturating_sub(1) as f32 * ROW);
    } else if searched {
        area = area.vertical_scroll_offset(0.0);
    }
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(list));
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut picked = None;
    area.show_rows(&mut ui, ROW, models.len(), |ui, range| {
        for index in range {
            let Some(model) = models.get(index) else {
                break;
            };
            let size = Vec2::new(ui.available_width(), ROW);
            let (row, _) = ui.allocate_exact_size(size, Sense::hover());
            if draw_model(ui, row, index, model, current) {
                picked = Some(Picked::Model(model.full.clone()));
            }
        }
    });
    picked
}

fn draw_model(ui: &egui::Ui, row: Rect, index: usize, model: &Model, current: &str) -> bool {
    let resp = interact(ui, row, ui.id().with(("phone_model", index)), true);
    let painter = ui.painter();
    let line = Stroke::new(1.0_f32, rgb(0xECEFF6));
    painter.hline(row.x_range().shrink(22.0), row.top() + 0.5, line);
    if resp.hovered() {
        painter.rect_filled(row.shrink2(Vec2::new(8.0, 3.0)), 12.0, rgb(0xF1F2FB));
    }
    let chosen = model.title() == current;
    let (font, ink) = if chosen {
        (semibold_font(15.0), rgb(0x4338CA))
    } else {
        (FontId::proportional(15.0), NIGHT)
    };
    let name = one_line(ui, model.title(), font, ink, row.width() - 80.0);
    let at = row.left_center() + Vec2::new(22.0, -name.size().y / 2.0);
    painter.galley(at, name, ink);
    if chosen {
        let center = row.right_center() - Vec2::new(31.0, 0.0);
        let tick = [(-7.0, 0.0), (-2.0, 5.0), (7.0, -5.0)];
        painter.add(egui::Shape::line(
            tick.map(|(x, y)| center + Vec2::new(x, y)).to_vec(),
            Stroke::new(2.4_f32, ink),
        ));
    }
    resp.clicked()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::super::super::headless::{Headless, click, drag, key};
    use super::*;
    use crate::phone_screen::{Host, HostState, Resolution};

    /// 设计稿那么大的窗口，去掉顶栏和底栏。
    const AREA: Vec2 = Vec2::new(1180.0, 710.0);

    /// 不开窗口跑这一页。
    struct Page {
        screen: Headless,
        snapshot: Snapshot,
        picker: Option<ModelPicker>,
        error: Option<String>,
        lamp: Rect,
        glow: Glow,
    }

    impl Page {
        fn new(phase: PhonePhase) -> Self {
            Self::sized(phase, AREA)
        }

        fn sized(phase: PhonePhase, size: Vec2) -> Self {
            let settings = Settings {
                device: "iPhone 17 Pro Max".into(),
                zoom: 2,
                resolution: Some(Resolution {
                    width: 540,
                    stops: (540..=1080).step_by(10).map(|w| (w, w * 95 / 54)).collect(),
                    sharpest: Some(660),
                }),
                gestures: true,
                toolbar_room: Some(true),
                ..Settings::default()
            };
            Self::with(
                Snapshot {
                    phase,
                    settings: Some(settings),
                    host: Host {
                        name: "UU远程".into(),
                        state: HostState::Running,
                    },
                    ..Snapshot::default()
                },
                size,
            )
        }

        fn with(snapshot: Snapshot, size: Vec2) -> Self {
            let mut page = Self {
                screen: Headless::new(size),
                snapshot,
                picker: None,
                error: None,
                lamp: Rect::NOTHING,
                glow: Glow::default(),
            };
            page.wait(1);
            page
        }

        fn settings(&mut self) -> &mut Settings {
            self.snapshot.settings.as_mut().unwrap()
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> Option<PhoneAction> {
            let drawn = self.screen.frame(events, |ui| {
                let error = self.error.as_deref();
                let area = ui.max_rect();
                draw_page(ui, area, &self.snapshot, &mut self.picker, error)
            });
            (self.lamp, self.glow) = (drawn.lamp, drawn.glow);
            drawn.action
        }

        /// 过几帧，一帧六十分之一秒。
        fn wait(&mut self, frames: u32) {
            for _ in 0..frames {
                assert_eq!(self.frame(vec![]), None, "什么也没点");
            }
        }

        fn click_at(&mut self, pos: Pos2) -> Option<PhoneAction> {
            let did = click(pos).map(|events| self.frame(events));
            did.into_iter().flatten().next()
        }

        fn click(&mut self, text: &str) -> Option<PhoneAction> {
            self.click_at(self.screen.find(text).center())
        }

        /// 滑杆上从左到右走了这么多（0 到 1）的地方。
        fn on_rail(&self, rail: &str, part: f32) -> Pos2 {
            let rail = self.screen.widget(egui::Id::new(rail)).shrink2(REACH);
            Pos2::new(egui::lerp(rail.x_range(), part), rail.center().y)
        }

        /// 点开名单，光标自己落在搜索框里，直接打字。
        fn search(&mut self, query: &str) {
            self.picker = None;
            self.wait(1);
            self.click("iPhone 17 Pro Max");
            self.wait(2);
            self.frame(vec![egui::Event::Text(query.into())]);
            self.wait(1);
        }
    }

    #[test]
    fn 点灯就开关() {
        assert_eq!(
            Page::new(PhonePhase::Off).click("关着"),
            Some(PhoneAction::Enable(true))
        );
        for phase in [
            PhonePhase::Waiting,
            PhonePhase::Connected,
            PhonePhase::Reconnecting,
        ] {
            let mut page = Page::new(phase.clone());
            // 灯那一整块都能点，不只是字
            let corner = page.lamp.left_top() + Vec2::splat(40.0);
            assert_eq!(
                page.click_at(corner),
                Some(PhoneAction::Enable(false)),
                "{phase:?}"
            );
            assert!(page.screen.shows("开着"), "{phase:?}");
        }
        let mut starting = Page::new(PhonePhase::Starting);
        assert_eq!(
            starting.click("正在打开…"),
            Some(PhoneAction::Enable(false)),
            "等不及也能关"
        );
    }

    #[test]
    fn 开不起来时灯上说原因_下面是该做的那一步() {
        let mut page = Page::new(PhonePhase::Conflict("Snug".into()));
        assert!(page.screen.shows("Snug 关不掉") && page.screen.shows("它和手机屏不能一起用"));
        assert_eq!(page.click("强制关闭"), Some(PhoneAction::ForceQuitConflict));
        assert_eq!(
            page.click("Snug 关不掉"),
            Some(PhoneAction::Enable(false)),
            "点灯还是关掉"
        );
        assert_eq!(
            Page::new(PhonePhase::NeedsPermission).click("去授权"),
            Some(PhoneAction::GrantPermission)
        );
        let mut failed = Page::new(PhonePhase::Failed("组件丢了".into()));
        assert!(failed.screen.shows("组件丢了"));
        assert_eq!(failed.click("没开起来"), Some(PhoneAction::Enable(false)));
    }

    /// Windows 上的样子：没有分辨率，也没有 Mac 的那几个开关。
    fn on_windows(phase: PhonePhase, driver: bool) -> Page {
        let snapshot = Snapshot {
            windows: true,
            phase,
            settings: Some(Settings {
                device: "iPhone 17 Pro Max".into(),
                zoom: 4,
                driver,
                ..Settings::default()
            }),
            ..Snapshot::default()
        };
        Page::with(snapshot, AREA)
    }

    #[test]
    fn windows_上先装驱动_关着时能卸() {
        let mut page = on_windows(PhonePhase::NeedsPermission, false);
        assert!(page.screen.shows("还没装驱动") && !page.screen.shows("显示驱动"));
        assert_eq!(page.click("安装驱动"), Some(PhoneAction::InstallDriver));
        page.snapshot.phase = PhonePhase::Installing;
        page.wait(1);
        assert!(!page.screen.shows("安装驱动"), "正在装就不再请一次");

        let mut page = on_windows(PhonePhase::Waiting, true);
        for text in ["触控手势", "分辨率", "程序坞留在 Mac", "卸载"] {
            assert!(!page.screen.shows(text), "{text}");
        }
        assert!(page.screen.shows("200%") && page.screen.shows("想卸掉它，先关掉手机屏"));
        page.snapshot.phase = PhonePhase::Off;
        page.wait(1);
        assert_eq!(page.click("卸载"), Some(PhoneAction::RemoveDriver));
        page.snapshot.asked = true;
        page.wait(1);
        assert_eq!(page.click("正在卸载…"), None);
    }

    #[test]
    fn 正在关掉snug时只说一声_没有要点的() {
        let mut page = Page::new(PhonePhase::Clearing("Snug".into()));
        assert!(page.screen.shows("正在关掉 Snug") && page.screen.shows("它和手机屏不能一起用"));
        assert!(!page.screen.shows("强制关闭"));
        page.wait(60);
        assert_eq!(page.glow.warm, 0.0, "没有要用户做的事，灯不变色");
        let shut = page.click("正在关掉 Snug");
        assert_eq!(shut, Some(PhoneAction::Enable(false)), "等不及也能关");
    }

    #[test]
    fn 点了强制关闭马上变成正在关闭_再点也不会把灯关掉() {
        // 窄的时候按钮叠在躺着的灯上
        for area in [AREA, Vec2::new(640.0, 430.0)] {
            let mut page = Page::sized(PhonePhase::Conflict("Snug".into()), area);
            page.snapshot.asked = true;
            page.wait(1);
            assert!(!page.screen.shows("强制关闭"), "{area}");
            assert_eq!(page.click("正在关闭…"), None, "{area}");
        }
    }

    #[test]
    fn 远控没打开不在这一页说() {
        let mut page = Page::new(PhonePhase::Waiting);
        page.snapshot.host.state = HostState::Closed;
        page.wait(60);
        assert!(page.screen.shows("开着") && !page.screen.shows("打开 UU远程"));
        assert_eq!(page.glow.warm, 0.0, "灯也不变色");
    }

    #[test]
    fn 文字大小点到哪一档就换哪一档() {
        for (part, zoom) in [(0.0, 0), (0.25, 1), (0.6, 2), (1.0, 4)] {
            let mut page = Page::new(PhonePhase::Waiting);
            page.settings().zoom = 3;
            page.wait(1);
            let at = page.on_rail(ZOOM_RAIL, part);
            assert_eq!(page.click_at(at), Some(PhoneAction::SetZoom(zoom)));
        }
        let mut page = Page::new(PhonePhase::Waiting);
        assert!(page.screen.shows("终端和代码编辑器放大 2 级"));
        let same = page.on_rail(ZOOM_RAIL, 0.5);
        assert_eq!(page.click_at(same), None, "本来就在这一档");
    }

    #[test]
    fn 拖滑杆时先给看_松手才发() {
        for (rail, preview, sent) in [
            (
                WIDTH_RAIL,
                "1080 × 1900 点",
                PhoneAction::SetResolution(1080),
            ),
            (
                ZOOM_RAIL,
                "终端和代码编辑器放大 4 级",
                PhoneAction::SetZoom(4),
            ),
        ] {
            let mut page = Page::new(PhonePhase::Waiting);
            let (from, to) = (page.on_rail(rail, 0.0), page.on_rail(rail, 1.0));
            let [hover, press, slide, release] = drag(from, to);
            for events in [hover, press, slide] {
                assert_eq!(page.frame(events), None, "还没松手");
            }
            assert!(page.screen.shows(preview), "拖着就看得到会变成多少");
            assert_eq!(page.frame(release), Some(sent));
        }
    }

    #[test]
    fn 点杆下面的字就到那一档() {
        for (text, width) in [("最清晰", 660), ("装得最多", 1080)] {
            let did = Page::new(PhonePhase::Waiting).click(text);
            assert_eq!(did, Some(PhoneAction::SetResolution(width)), "{text}");
        }
        assert_eq!(Page::new(PhonePhase::Waiting).click("默认"), None);
    }

    #[test]
    fn 按着不动很久再松手也算() {
        let mut page = Page::new(PhonePhase::Waiting);
        let [hover, press, release] = click(page.on_rail(ZOOM_RAIL, 1.0));
        page.frame(hover);
        page.frame(press);
        page.wait(90);
        assert_eq!(page.frame(release), Some(PhoneAction::SetZoom(4)));
    }

    #[test]
    fn 松手以后等组件照办_不跳回去() {
        let mut page = Page::new(PhonePhase::Waiting);
        let end = page.on_rail(WIDTH_RAIL, 1.0);
        page.click_at(end);
        page.wait(5);
        assert!(page.screen.shows("1080 × 1900 点"), "组件还没回话");
        page.settings().resolution.as_mut().unwrap().width = 1080;
        page.wait(1);
        page.settings().resolution.as_mut().unwrap().width = 660;
        page.wait(1);
        assert!(page.screen.shows("660 × 1161 点"), "回过话就照它的");

        let start = page.on_rail(WIDTH_RAIL, 0.0);
        page.click_at(start);
        page.wait(180);
        assert!(page.screen.shows("660 × 1161 点"), "一直没照办就回到原样");
    }

    #[test]
    fn 每张方片点一下就换() {
        for (name, option, on) in [
            ("触控手势", Toggle::Gestures, false),
            ("截图键", Toggle::Screenshot, true),
            ("给工具栏留位置", Toggle::ToolbarRoom, false),
            ("程序坞留在 Mac", Toggle::DockOff, true),
        ] {
            let did = Page::new(PhonePhase::Waiting).click(name);
            assert_eq!(did, Some(PhoneAction::SetOption(option, on)), "{name}");
        }
        let mut page = Page::new(PhonePhase::Waiting);
        page.settings().toolbar_room = None;
        page.wait(1);
        assert!(
            !page.screen.shows("给工具栏留位置"),
            "用不着的机型没有这一项"
        );
    }

    #[test]
    fn 截图键还缺录屏权限时_从这里去给() {
        let mut page = Page::new(PhonePhase::Waiting);
        assert!(!page.screen.shows("去允许"), "没开截图就不用");
        page.settings().screenshot = true;
        for phase in [PhonePhase::Conflict("Snug".into()), PhonePhase::Waiting] {
            page.snapshot.phase = phase;
            page.wait(1);
            assert_eq!(page.click("去允许"), Some(PhoneAction::AllowRecording));
        }
        assert_eq!(
            page.click("截图键"),
            Some(PhoneAction::SetOption(Toggle::Screenshot, false)),
            "点别处还是开关"
        );
        page.settings().recording_allowed = true;
        page.wait(1);
        assert!(!page.screen.shows("去允许"));
    }

    #[test]
    fn 灯关着时没人能去要录屏权限_先说一声() {
        for phase in [PhonePhase::Off, PhonePhase::Failed("原因".into())] {
            let mut page = Page::new(phase.clone());
            page.settings().screenshot = true;
            page.wait(1);
            assert!(!page.screen.shows("去允许"), "{phase:?}：点了没用的按钮");
            assert!(page.screen.shows("打开手机屏后，再来允许录屏"), "{phase:?}");
            page.settings().recording_allowed = true;
            page.wait(1);
            assert!(
                !page.screen.shows("打开手机屏后，再来允许录屏"),
                "{phase:?}"
            );
        }
    }

    #[test]
    fn 没有分辨率可调就不画那一根() {
        let mut page = Page::new(PhonePhase::Waiting);
        assert!(page.screen.shows("540 × 950 点") && page.screen.shows("最清晰"));
        page.settings().resolution.as_mut().unwrap().sharpest = None;
        page.wait(1);
        assert!(!page.screen.shows("最清晰"), "默认就够清晰");
        page.settings().resolution = None;
        page.wait(1);
        assert!(!page.screen.shows("分辨率"));
    }

    #[test]
    fn 点型号展开名单_搜到后点一下就换() {
        let mut page = Page::new(PhonePhase::Waiting);
        page.search("mate 70");
        assert!(!page.screen.shows("iPhone 17 Pro"), "搜了还列着别的");
        assert_eq!(
            page.click("华为 Mate 70 Pro"),
            Some(PhoneAction::SetModel("华为 Mate 70 Pro".into()))
        );
        assert!(page.picker.is_none(), "选好就收起");

        page.search("17 pro");
        assert_eq!(
            page.frame(key(egui::Key::Enter)),
            Some(PhoneAction::SetModel("Apple iPhone 17 Pro Max".into()))
        );

        page.search("诺基亚");
        assert!(
            page.screen
                .shows("名单里没有「诺基亚」，可以先选一台屏幕比例接近的。")
        );
    }

    #[test]
    fn 名单打开时看得到现在这一台() {
        let mut page = Page::new(PhonePhase::Waiting);
        page.settings().device = "华为 Mate 70 Pro".into();
        page.wait(1);
        page.click("华为 Mate 70 Pro");
        page.wait(2);
        assert_eq!(
            page.screen.all("华为 Mate 70 Pro").len(),
            2,
            "标题一处，名单里一处"
        );
        assert!(!page.screen.shows("iPhone 17 Pro"), "得滚到它那里");
    }

    #[test]
    fn 点名单外面只收起_碰不到底下的东西() {
        let mut page = Page::new(PhonePhase::Waiting);
        page.click("iPhone 17 Pro Max");
        page.wait(2);
        assert!(page.picker.is_some());
        let lamp = page.lamp.center();
        assert_eq!(page.click_at(lamp), None, "灯不能跟着关掉");
        assert!(page.picker.is_none());
        page.wait(1);
        assert_eq!(page.click_at(lamp), Some(PhoneAction::Enable(false)));
    }

    #[test]
    fn 灯没亮着时设置照样能改() {
        for phase in [
            PhonePhase::Off,
            PhonePhase::Starting,
            PhonePhase::Failed("原因".into()),
        ] {
            let mut page = Page::new(phase.clone());
            assert_eq!(
                page.click("触控手势"),
                Some(PhoneAction::SetOption(Toggle::Gestures, false)),
                "{phase:?}"
            );
            let largest = page.on_rail(ZOOM_RAIL, 1.0);
            assert_eq!(
                page.click_at(largest),
                Some(PhoneAction::SetZoom(4)),
                "{phase:?}"
            );
            assert_eq!(
                page.click("最清晰"),
                Some(PhoneAction::SetResolution(660)),
                "{phase:?}"
            );
            page.search("mate 70");
            assert_eq!(
                page.click("华为 Mate 70 Pro"),
                Some(PhoneAction::SetModel("华为 Mate 70 Pro".into())),
                "{phase:?}"
            );
        }
    }

    #[test]
    fn 名单开着时关了灯_照样能选() {
        let mut page = Page::new(PhonePhase::Waiting);
        page.click("iPhone 17 Pro Max");
        page.snapshot.phase = PhonePhase::Off;
        page.wait(2);
        assert_eq!(
            page.click("iPhone 17 Pro"),
            Some(PhoneAction::SetModel("Apple iPhone 17 Pro".into()))
        );
    }

    #[test]
    fn 旧系统上只有灯_点不动() {
        let mut page = Page::with(
            Snapshot {
                phase: PhonePhase::Unsupported,
                ..Snapshot::default()
            },
            AREA,
        );
        assert!(page.screen.shows("需要 macOS 14 或更新"));
        assert_eq!(page.click_at(page.lamp.center()), None);
        assert!((page.lamp.center().x - AREA.x / 2.0).abs() < 1.0, "摆中间");
    }

    #[test]
    fn 还没问到设置也能开灯() {
        let mut page = Page::with(Snapshot::default(), AREA);
        assert_eq!(page.click("关着"), Some(PhoneAction::Enable(true)));
        assert!(!page.screen.shows("文字大小"), "不知道就不乱写");
    }

    #[test]
    fn 设置存不下来时说一声() {
        let mut page = Page::new(PhonePhase::Waiting);
        let before = page.screen.find("文字大小").top();
        page.error = Some("设置保存失败".into());
        page.wait(1);
        assert!(page.screen.shows("设置保存失败"));
        assert!(page.screen.find("文字大小").top() > before, "让出地方");
    }

    #[test]
    fn 窗口多大都摆得下_灯不压住设置() {
        for (w, h) in [
            (640.0, 430.0),
            (767.0, 500.0),
            (800.0, 480.0),
            (920.0, 590.0),
            (1180.0, 710.0),
            (1180.0, 430.0),
            (1920.0, 1000.0),
        ] {
            let area = Vec2::new(w, h);
            let page = Page::sized(PhonePhase::Conflict("Snug".into()), area);
            let on_lamp = ["Snug 关不掉", "它和手机屏不能一起用", "强制关闭"];
            for text in on_lamp.into_iter().chain(["iPhone 17 Pro Max", "截图键"]) {
                assert!(page.screen.shows(text), "{area}：没画「{text}」");
            }
            for (text, rect) in page.screen.texts() {
                assert!(
                    rect.left() >= 0.0 && rect.right() <= w,
                    "{area}：「{text}」出了窗口 {rect:?}"
                );
                let covered = page.lamp.expand(6.0).intersects(*rect);
                assert!(
                    !covered || on_lamp.contains(&text.as_str()),
                    "{area}：灯压住了「{text}」"
                );
            }
            assert!(page.lamp.left() >= 0.0 && page.lamp.right() <= w, "{area}");
        }
    }

    #[test]
    fn 默认大小的窗口不用滚动() {
        for area in [Vec2::new(920.0, 590.0), AREA] {
            let page = Page::sized(PhonePhase::Conflict("Snug".into()), area);
            for text in ["给工具栏留位置", "程序坞留在 Mac", "强制关闭"] {
                let bottom = page.screen.find(text).bottom();
                assert!(bottom + 20.0 < area.y, "{area}：「{text}」到了 {bottom}");
            }
        }
    }

    #[test]
    fn 开关灯是慢慢亮的_亮好就停() {
        let mut page = Page::new(PhonePhase::Off);
        assert_eq!(page.glow, Glow::default(), "关着不发光，也不一直重画");
        page.snapshot.phase = PhonePhase::Waiting;
        page.wait(6);
        assert!(page.glow.moving && page.glow.lit > 0.0 && page.glow.lit < 1.0);
        page.wait(60);
        assert_eq!((page.glow.lit, page.glow.moving), (1.0, false));
    }

    fn scene(lit: f32) -> Scene {
        Scene {
            window: Rect::from_min_size(Pos2::ZERO, Vec2::new(1180.0, 820.0)),
            lamp: Rect::from_min_size(Pos2::new(755.0, 148.0), Vec2::new(250.0, 544.0)),
            glow: Glow {
                lit,
                ..Glow::default()
            },
        }
    }

    #[test]
    fn 墙铺满窗口_一点不透() {
        for lit in [0.0, 1.0] {
            let scene = scene(lit);
            let wall = wall_mesh(&scene);
            let triangle = |t: &[u32]| {
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| wall.vertices[i as usize].pos);
                ((b - a).x * (c - a).y - (b - a).y * (c - a).x).abs() / 2.0
            };
            let area: f32 = wall.indices.chunks(3).map(triangle).sum();
            assert!((area - scene.window.area()).abs() < 10.0, "{area}");
            assert!(wall.vertices.iter().all(|v| v.color.a() == 255));
        }
    }

    #[test]
    fn 灯亮着才照亮四周_越近越亮() {
        let bright = |lit: f32, away: f32| {
            let scene = scene(lit);
            let spot = scene.lamp.right_center() + Vec2::new(away, 0.0);
            let near = |v: &&egui::epaint::Vertex| v.pos.distance(spot);
            let wall = wall_mesh(&scene);
            let nearest = wall
                .vertices
                .iter()
                .min_by(|a, b| near(a).total_cmp(&near(b)));
            let color = nearest.unwrap().color;
            u32::from(color.r()) + u32::from(color.g()) + u32::from(color.b())
        };
        assert!(bright(1.0, 15.0) > bright(1.0, 60.0) + 60);
        assert!(bright(1.0, 60.0) > bright(1.0, 170.0) + 20);
        assert!(bright(1.0, 60.0) > bright(0.0, 60.0) + 100);
        assert!(bright(0.0, 15.0) < bright(0.0, 60.0) + 12, "关着没有光晕");
    }

    #[test]
    fn 灯亮着地上才有光() {
        let pool = |lit: f32| pool_mesh(&scene(lit)).vertices;
        assert!(
            pool(0.0).iter().all(|v| v.color == Color32::TRANSPARENT),
            "关着地上是暗的"
        );
        let lit = pool(1.0);
        let (middle, edge) = lit.split_first().unwrap();
        assert!(middle.color.a() > 100, "中间最亮");
        assert!(edge.iter().all(|v| v.color.a() == 0), "到边上就没了");
    }
}
