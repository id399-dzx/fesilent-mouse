//! 胶囊「手机屏」页（F-1103，仅 macOS）：一个大开关、文字大小、手机型号，上面一行说此刻怎样、下一步做什么。
//! 尺寸都照设计稿，从面板左上角算起。

use super::super::lamp_paint::{along, gradient_rect, halo, power_icon, ramp};
use super::super::phone_ui::{
    MAX_ZOOM, ModelPicker, Mood, PhoneAction, Status, adjustable, label_font, semibold_font,
    status, zoom_text,
};
use super::*;
use crate::phone_models::Model;
use crate::phone_screen::{Phase as PhonePhase, Snapshot};
use egui::Align2;

const TILE: Vec2 = Vec2::new(208.0, 204.0);
const TILE_TOP: f32 = 148.0;
const TILE_LEFT: [f32; 3] = [16.0, 236.0, 456.0];
const TILE_RADIUS: f32 = 24.0;
/// 开灯、关灯、换色用多久（秒）。
const LAMP_TIME: f32 = 0.22;
/// 名单淡入用多久（秒）。
const PICKER_TIME: f32 = 0.12;

/// 三块方片上点到了什么。
enum Clicked {
    Key,
    Zoom(u8),
    Model,
}

pub(super) fn draw_phone_deck(
    ui: &mut egui::Ui,
    panel: Rect,
    snapshot: &Snapshot,
    picker: &mut Option<ModelPicker>,
    out: &mut ExpandedOut,
) {
    let status = status(snapshot);
    if adjustable(snapshot).is_none() {
        *picker = None;
    }
    let mut did = draw_heading(ui, panel, &status, snapshot);

    let covered = picker.is_some();
    let fade = ui.id().with("phone_picker");
    let shown = ui.ctx().animate_bool_with_time(fade, covered, PICKER_TIME);
    out.animating |= covered && shown < 1.0;
    // 名单盖住三块方片；还没淡入完时它们还看得见，但点不到
    if !covered || shown < 1.0 {
        match draw_tiles(ui, panel, snapshot, &status, !covered, out) {
            Some(Clicked::Key) => did = Some(PhoneAction::Enable(status.mood == Mood::Off)),
            Some(Clicked::Zoom(steps)) => did = Some(PhoneAction::SetZoom(steps)),
            Some(Clicked::Model) => {
                *picker = Some(ModelPicker::open());
                out.focus_input = true;
                out.animating = true;
            }
            None => {}
        }
    }
    if covered && let Some(open) = picker {
        let current = adjustable(snapshot).map_or("", |s| s.device.as_str());
        let picked = ui
            .scope(|ui| {
                ui.set_opacity(shown);
                draw_picker(ui, panel, open, current, out)
            })
            .inner;
        match picked {
            Some(Picked::Model(full)) => {
                *picker = None;
                did = Some(PhoneAction::SetModel(full));
            }
            Some(Picked::Nothing) => *picker = None,
            None => {}
        }
    }
    if let Some(action) = did {
        out.action = CapsuleAction::Phone(action);
    }
}

/// 上面一行：此刻怎样；右边是该做的那一步，没有就说上次什么时候连的。
fn draw_heading(
    ui: &mut egui::Ui,
    panel: Rect,
    status: &Status,
    snapshot: &Snapshot,
) -> Option<PhoneAction> {
    let painter = ui.painter().clone();
    let mut did = None;
    let mut right = panel.right() - 26.0;
    if let Some((action, label)) = &status.fix {
        let ink = if c_dark() { NIGHT } else { Color32::WHITE };
        let label = painter.layout_no_wrap(label.clone(), semibold_font(15.0), ink);
        let size = Vec2::new(label.size().x + 44.0, 44.0);
        let button = Rect::from_min_size(
            Pos2::new(panel.right() - 20.0 - size.x, panel.top() + 77.0),
            size,
        );
        let resp = ui
            .interact(button, ui.id().with("phone_fix"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let fill = c_primary().gamma_multiply(if resp.hovered() { 0.86 } else { 1.0 });
        painter.rect_filled(button, 22.0, fill);
        painter.galley(button.center() - label.size() / 2.0, label, ink);
        did = resp.clicked().then(|| action.clone());
        right = button.left() - 16.0;
    } else if let Some(at) = last_connected(status, snapshot) {
        let font = FontId::proportional(13.0);
        for (y, line) in [(89.0, "上次连接"), (109.0, at.as_str())] {
            let at = Pos2::new(panel.right() - 26.0, panel.top() + y);
            let drawn = painter.text(at, Align2::RIGHT_CENTER, line, font.clone(), c_secondary());
            right = right.min(drawn.left() - 16.0);
        }
    }
    let left = panel.left() + 26.0;
    let title = Pos2::new(left, panel.top() + 87.0);
    painter.text(
        title,
        Align2::LEFT_CENTER,
        status.title,
        semibold_font(25.0),
        c_primary(),
    );
    let font = FontId::proportional(14.0);
    let fitted = fit_to_width(&painter, &status.detail, font.clone(), right - left);
    let detail = Pos2::new(left, panel.top() + 117.0);
    let drawn = painter.text(detail, Align2::LEFT_CENTER, &fitted, font, c_secondary());
    if fitted != status.detail {
        ui.interact(drawn, ui.id().with("phone_detail"), Sense::hover())
            .on_hover_text(&status.detail);
    }
    did
}

/// 上次连接是多久以前；正连着、刚断开、有事要做时不说。
fn last_connected(status: &Status, snapshot: &Snapshot) -> Option<String> {
    let quiet = matches!(
        snapshot.phase,
        PhonePhase::Connected | PhonePhase::Reconnecting
    );
    let seconds = snapshot.last_connected.filter(|_| !quiet)?;
    (status.mood != Mood::Todo).then(|| cliphist::relative_time(seconds.saturating_mul(1000)))
}

/// `live` 为假时只画，点不到。
fn draw_tiles(
    ui: &mut egui::Ui,
    panel: Rect,
    snapshot: &Snapshot,
    status: &Status,
    live: bool,
    out: &mut ExpandedOut,
) -> Option<Clicked> {
    let [key, text, model] =
        TILE_LEFT.map(|left| Rect::from_min_size(panel.min + Vec2::new(left, TILE_TOP), TILE));
    let can_change = adjustable(snapshot).is_some();
    if snapshot.phase == PhonePhase::Off {
        ui.interact(
            text.union(model),
            ui.id().with("phone_locked"),
            Sense::hover(),
        )
        .on_hover_text("打开手机屏后可以改");
    }
    let settings = snapshot.settings.as_ref();
    let can_switch = live && snapshot.phase != PhonePhase::Unsupported;
    let switched = draw_key(ui, key, status, can_switch, out).then_some(Clicked::Key);
    let touch = match (can_change, live) {
        (false, _) => Touch::Locked,
        (true, false) => Touch::Covered,
        (true, true) => Touch::Live,
    };
    let zoomed = draw_text_size(ui, text, settings.map(|s| s.zoom), touch).map(Clicked::Zoom);
    let device = settings.map(|s| s.device.as_str());
    let choosing = draw_model(ui, model, device, touch).then_some(Clicked::Model);
    switched.or(zoomed).or(choosing)
}

/// 右边两块此刻点不点得动。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Touch {
    Live,
    /// 被名单盖着，样子不变
    Covered,
    /// 现在改不了：像没点亮的灯一样只画轮廓
    Locked,
}

impl Touch {
    /// 字和轮廓的颜色。
    fn ink(self) -> Color32 {
        if self == Self::Locked {
            c_muted()
        } else {
            c_primary()
        }
    }

    /// 没点亮时的轮廓。
    fn outline() -> Stroke {
        Stroke::new(1.6_f32, c_muted().gamma_multiply(0.55))
    }
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// 浅色界面上的字，也是深色界面上按钮里的字。
const NIGHT: Color32 = rgb(0x12151F);

/// 开着时的一套颜色。
struct Light {
    /// 方片，从灯那里往外
    tile: [(f32, Color32); 3],
    /// 灯，从上往下
    lamp: [(f32, Color32); 3],
    glow: Color32,
    shadow: Color32,
    sign: Color32,
    ink: Color32,
    hint: Color32,
}

const COOL: Light = Light {
    tile: [
        (0.0, rgb(0x8C85FF)),
        (0.48, rgb(0x4F46D8)),
        (1.0, rgb(0x352DAA)),
    ],
    lamp: [
        (0.0, Color32::WHITE),
        (0.4, rgb(0xD9D5FF)),
        (1.0, rgb(0xA8DCFB)),
    ],
    glow: rgba(220, 216, 255, 230),
    shadow: rgba(70, 62, 210, 230),
    sign: rgb(0x4038CC),
    ink: Color32::WHITE,
    hint: rgb(0xF1F0FF),
};

/// 有一件事要用户做时换成暖色。
const WARM: Light = Light {
    tile: [
        (0.0, rgb(0xFFE7BE)),
        (0.52, rgb(0xFBC777)),
        (1.0, rgb(0xEFA258)),
    ],
    lamp: [
        (0.0, Color32::WHITE),
        (0.5, rgb(0xFFF8EB)),
        (1.0, rgb(0xFFF0D6)),
    ],
    glow: rgba(255, 255, 255, 242),
    shadow: rgba(200, 120, 40, 204),
    sign: rgb(0x8A4B0C),
    ink: rgb(0x3A2208),
    hint: rgb(0x4A2D0C),
};

/// 灯此刻有多亮、有多暖（都是 0 到 1）。没走完时让 `out` 接着画。
fn lamp_level(ctx: &egui::Context, id: egui::Id, mood: Mood, out: &mut ExpandedOut) -> (f32, f32) {
    let on = mood != Mood::Off;
    let lit = ctx.animate_bool_with_time(id, on, LAMP_TIME);
    // 关灯时照关之前的颜色暗下去，不在半路变色；开灯时颜色一步到位
    let warm_id = id.with("warm");
    let before = ctx.data(|data| data.get_temp::<bool>(warm_id));
    let warm = if on {
        mood == Mood::Todo
    } else {
        before.unwrap_or(false)
    };
    ctx.data_mut(|data| data.insert_temp(warm_id, warm));
    let time = if lit < 0.25 { 0.0 } else { LAMP_TIME };
    let warmth = ctx.animate_bool_with_time(warm_id, warm, time);
    let moving = |level: f32, goal: bool| level != f32::from(u8::from(goal));
    out.animating |= moving(lit, on) || moving(warmth, warm);
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    (ease(lit), ease(warmth))
}

/// 大开关：一盏手机形状的灯，开着时把整块照亮。
fn draw_key(
    ui: &mut egui::Ui,
    rect: Rect,
    status: &Status,
    can_switch: bool,
    out: &mut ExpandedOut,
) -> bool {
    let id = ui.id().with("phone_key");
    let resp = interact(ui, rect, id, can_switch);
    let (lit, warm) = lamp_level(ui.ctx(), id, status.mood, out);
    let painter = ui.painter();
    let mix = |pick: fn(&Light) -> Color32| pick(&COOL).lerp_to_gamma(pick(&WARM), warm);
    let lamp = Rect::from_center_size(
        Pos2::new(rect.center().x, rect.top() + 73.0),
        Vec2::new(50.0, 96.0),
    );
    if lit > 0.0 {
        let shadow = egui::epaint::Shadow {
            offset: [0, 16],
            blur: 40,
            spread: 0,
            color: mix(|l| l.shadow).gamma_multiply(lit),
        };
        painter.add(shadow.as_shape(rect.shrink(16.0), TILE_RADIUS));
    }
    painter.rect_filled(rect, TILE_RADIUS, tile_fill(can_switch && resp.hovered()));
    if lit > 0.0 {
        let heart = rect.min + rect.size() * Vec2::new(0.5, 0.38);
        let glow = mix(|l| l.glow);
        gradient_rect(painter, rect, TILE_RADIUS, |at| {
            let out = at.distance(heart) / 170.0;
            let tile = ramp(&COOL.tile, out).lerp_to_gamma(ramp(&WARM.tile, out), warm);
            let glow = glow.gamma_multiply(halo(lamp, 34.0, at));
            tile.blend(glow).gamma_multiply(lit)
        });
        gradient_rect(painter, lamp, 14.0, |at| {
            let down = along(lamp, 168.0, at);
            let color = ramp(&COOL.lamp, down).lerp_to_gamma(ramp(&WARM.lamp, down), warm);
            color.gamma_multiply(lit)
        });
        if can_switch && resp.hovered() {
            painter.rect_filled(
                rect,
                TILE_RADIUS,
                rgba(255, 255, 255, 20).gamma_multiply(lit),
            );
        }
    }
    if lit < 1.0 {
        let line = Stroke::new(2.6_f32, c_muted().gamma_multiply(1.0 - lit));
        painter.rect_stroke(lamp, 14.0, line, egui::StrokeKind::Inside);
    }
    let sign = c_secondary().lerp_to_gamma(mix(|l| l.sign), lit);
    power_icon(painter, lamp.center(), 24.0, sign);

    let (name, hint) = match status.mood {
        Mood::Off => ("关着", "点一下打开"),
        Mood::On | Mood::Todo => ("开着", "点一下关掉"),
    };
    let center = |y: f32| Pos2::new(rect.center().x, rect.top() + y);
    let ink = c_primary().lerp_to_gamma(mix(|l| l.ink), lit);
    painter.text(
        center(147.0),
        Align2::CENTER_CENTER,
        name,
        semibold_font(18.0),
        ink,
    );
    if can_switch || lit > 0.0 {
        let ink = c_secondary().lerp_to_gamma(mix(|l| l.hint), lit);
        let font = FontId::proportional(13.0);
        painter.text(center(169.0), Align2::CENTER_CENTER, hint, font, ink);
    }
    resp.clicked()
}

fn interact(ui: &egui::Ui, rect: Rect, id: egui::Id, active: bool) -> egui::Response {
    if active {
        ui.interact(rect, id, Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        ui.interact(rect, id, Sense::hover())
    }
}

fn tile_fill(hovered: bool) -> Color32 {
    match (c_dark(), hovered) {
        (true, false) => rgba(255, 255, 255, 18),
        (true, true) => rgba(255, 255, 255, 28),
        (false, false) => rgba(239, 241, 248, 165),
        (false, true) => rgba(247, 248, 253, 205),
    }
}

fn tile_title(painter: &egui::Painter, rect: Rect, title: &str, ink: Color32) {
    let at = Pos2::new(rect.center().x, rect.top() + 27.0);
    painter.text(at, Align2::CENTER_CENTER, title, semibold_font(15.0), ink);
}

/// 文字大小：上面照现在的大小写一行，下面一小一大两个「A」。返回改成几级。
fn draw_text_size(ui: &egui::Ui, rect: Rect, zoom: Option<u8>, touch: Touch) -> Option<u8> {
    let painter = ui.painter();
    let locked = touch == Touch::Locked;
    painter.rect_filled(rect, TILE_RADIUS, tile_fill(false));
    tile_title(painter, rect, "文字大小", touch.ink());

    let strip = Rect::from_min_size(rect.min + Vec2::new(16.0, 48.0), Vec2::new(176.0, 62.0));
    if locked {
        let inside = egui::StrokeKind::Inside;
        painter.rect_stroke(strip, 16.0, Touch::outline(), inside);
    } else {
        painter.rect_filled(strip, 16.0, rgb(0x12172A));
    }
    let font = FontId::monospace(13.0 + 1.5 * f32::from(zoom.unwrap_or(0)));
    let mut line = egui::text::LayoutJob::default();
    for (text, color) in [("~ % ", rgb(0x7CE3A1)), ("git push", rgb(0xE3E6FA))] {
        let color = if locked { c_muted() } else { color };
        line.append(text, 0.0, egui::TextFormat::simple(font.clone(), color));
    }
    let line = painter.layout_job(line);
    painter.galley(strip.center() - line.size() / 2.0, line, Color32::WHITE);

    let zoom = zoom?;
    let middle = Pos2::new(rect.center().x, rect.top() + 152.0);
    let center = Align2::CENTER_CENTER;
    painter.text(
        middle,
        center,
        zoom_text(zoom),
        label_font(14.0),
        touch.ink(),
    );
    let smaller = zoom.checked_sub(1);
    let larger = Some(zoom + 1).filter(|steps| *steps <= MAX_ZOOM);
    let mut did = None;
    for (x, size, steps) in [(-64.0, 15.0, smaller), (64.0, 25.0, larger)] {
        let button = Rect::from_center_size(middle + Vec2::new(x, 0.0), Vec2::splat(48.0));
        let active = touch == Touch::Live && steps.is_some();
        let resp = interact(ui, button, ui.id().with(("phone_zoom", x > 0.0)), active);
        if locked {
            painter.circle_stroke(button.center(), 23.2, Touch::outline());
        } else {
            round_button(painter, button, active && resp.hovered());
        }
        let ink = if steps.is_some() {
            touch.ink()
        } else {
            c_muted().gamma_multiply(0.6)
        };
        painter.text(button.center(), center, "A", semibold_font(size), ink);
        if resp.clicked() {
            did = steps;
        }
    }
    did
}

fn round_button(painter: &egui::Painter, rect: Rect, hovered: bool) {
    let radius = rect.width() / 2.0;
    if c_dark() {
        let fill = rgba(255, 255, 255, if hovered { 52 } else { 34 });
        painter.circle_filled(rect.center(), radius, fill);
        return;
    }
    let shadow = egui::epaint::Shadow {
        offset: [0, 8],
        blur: 26,
        spread: 0,
        color: rgba(23, 28, 60, if hovered { 190 } else { 153 }),
    };
    painter.add(shadow.as_shape(rect.shrink(10.0), radius));
    let ring = Stroke::new(1.0_f32, rgba(150, 162, 188, 64));
    painter.circle(rect.center(), radius, Color32::WHITE, ring);
}

/// 手机型号：点一下展开名单。
fn draw_model(ui: &egui::Ui, rect: Rect, device: Option<&str>, touch: Touch) -> bool {
    let active = touch == Touch::Live;
    let resp = interact(ui, rect, ui.id().with("phone_model"), active);
    let painter = ui.painter();
    let ink = touch.ink();
    painter.rect_filled(rect, TILE_RADIUS, tile_fill(active && resp.hovered()));
    tile_title(painter, rect, "手机型号", ink);

    let phone = Rect::from_center_size(
        Pos2::new(rect.center().x, rect.top() + 102.0),
        Vec2::new(49.0, 93.0),
    );
    let island = Rect::from_center_size(
        Pos2::new(phone.center().x, phone.top() + 9.25),
        Vec2::new(17.0, 5.5),
    );
    let (body, line) = match (touch, c_dark()) {
        (Touch::Locked, _) => (Color32::TRANSPARENT, Touch::outline()),
        (_, true) => (rgba(255, 255, 255, 30), Stroke::new(2.6_f32, ink)),
        (_, false) => (Color32::WHITE, Stroke::new(2.6_f32, ink)),
    };
    painter.rect(phone, 13.0, body, line, egui::StrokeKind::Middle);
    painter.rect_filled(island, 2.75, line.color);

    if let Some(device) = device {
        // 名字后面跟一个小箭头，合起来居中
        let font = label_font(15.0);
        let name = fit_to_width(painter, device, font.clone(), rect.width() - 48.0);
        let name = painter.layout_no_wrap(name, font, ink);
        let left = rect.center().x - (name.size().x + 16.0) / 2.0;
        let y = rect.top() + 177.0;
        let tip = Pos2::new(left + name.size().x + 14.5, y);
        painter.galley(Pos2::new(left, y - name.size().y / 2.0), name, ink);
        let arrow = [Vec2::new(-5.5, -5.5), Vec2::ZERO, Vec2::new(-5.5, 5.5)];
        painter.add(egui::Shape::line(
            arrow.map(|offset| tip + offset).to_vec(),
            Stroke::new(2.0_f32, ink.gamma_multiply(0.8)),
        ));
    }
    resp.clicked()
}

/// 名单上做完了什么。
enum Picked {
    Model(String),
    /// 不选了，收起
    Nothing,
}

/// 型号名单：盖住三块方片，上面搜索，下面三个一排。
fn draw_picker(
    ui: &mut egui::Ui,
    panel: Rect,
    picker: &mut ModelPicker,
    current: &str,
    out: &mut ExpandedOut,
) -> Option<Picked> {
    let card = Rect::from_min_size(
        panel.min + Vec2::new(TILE_LEFT[0], TILE_TOP),
        Vec2::new(TILE_LEFT[2] + TILE.x - TILE_LEFT[0], TILE.y),
    );
    let (fill, line, field_line) = if c_dark() {
        (
            rgb(0x1E2333),
            rgba(255, 255, 255, 40),
            rgba(255, 255, 255, 60),
        )
    } else {
        (Color32::WHITE, rgb(0xCFD6E6), rgb(0xC3CBDC))
    };
    let shadow = egui::epaint::Shadow {
        offset: [0, 10],
        blur: 28,
        spread: 0,
        color: rgba(23, 28, 60, 70),
    };
    let inside = egui::StrokeKind::Inside;
    let painter = ui.painter().clone();
    painter.add(shadow.as_shape(card.shrink(10.0), TILE_RADIUS));
    painter.rect(card, TILE_RADIUS, fill, Stroke::new(1.0_f32, line), inside);
    // 名单盖着的地方不让点到下面
    ui.interact(card, ui.id().with("phone_card"), Sense::click());

    let inner = card.shrink(12.0);
    let field = Rect::from_min_size(inner.min, Vec2::new(inner.width(), 42.0));
    painter.rect(
        field,
        14.0,
        Color32::TRANSPARENT,
        Stroke::new(1.0_f32, field_line),
        inside,
    );
    let icon = field.left_center() + Vec2::new(23.0, 0.0);
    draw_search_icon(&painter, icon, c_secondary());
    let hint = RichText::new("搜索型号").color(c_muted());
    let edit = egui::TextEdit::singleline(&mut picker.query)
        .id(ui.id().with("phone_search"))
        .frame(false)
        .margin(egui::Margin::ZERO)
        .vertical_align(Align::Center)
        .font(FontId::proportional(15.0))
        .text_color(c_primary())
        .hint_text(hint);
    let room = Rect::from_min_max(
        field.min + Vec2::new(41.0, 4.0),
        field.max - Vec2::new(44.0, 4.0),
    );
    let edited = ui.put(room, edit);
    let close = Rect::from_center_size(
        field.right_center() - Vec2::new(23.0, 0.0),
        Vec2::splat(28.0),
    );
    let resp = interact(ui, close, ui.id().with("phone_close"), true).on_hover_text("不改了");
    if resp.hovered() {
        painter.circle_filled(close.center(), 14.0, chip_fill(true));
    }
    draw_close_icon(&painter, close.center(), c_secondary());
    if resp.clicked() {
        return Some(Picked::Nothing);
    }

    let (enter, escape) = ui.input(|input| {
        let pressed = |key| input.key_pressed(key);
        (pressed(egui::Key::Enter), pressed(egui::Key::Escape))
    });
    if enter && let Some(model) = picker.first() {
        return Some(Picked::Model(model.full.clone()));
    }
    if escape {
        if picker.query.is_empty() {
            return Some(Picked::Nothing);
        }
        picker.query.clear();
    }
    // 这两个键会让搜索框丢掉光标，还没选完就放回去
    if std::mem::take(&mut picker.focus) || enter || escape {
        edited.request_focus();
    }
    out.focus_input |= edited.clicked();

    let list = Rect::from_min_max(Pos2::new(inner.left(), field.bottom() + 10.0), inner.max);
    let fresh = std::mem::take(&mut picker.fresh);
    let models = match picker.found() {
        Ok(models) if !models.is_empty() => models,
        nothing => {
            let text = nothing.map_or_else(str::to_owned, |_| picker.not_found());
            let font = FontId::proportional(14.0);
            painter.text(
                list.center(),
                Align2::CENTER_CENTER,
                text,
                font,
                c_secondary(),
            );
            return None;
        }
    };
    let scroll_to = if fresh {
        let at = models.iter().position(|model| model.title() == current);
        // 现在这一台放在第二排，上下都看得到邻居
        Some((at.unwrap_or(0) / COLUMNS).saturating_sub(1) as f32 * (CHIP_HEIGHT + CHIP_GAP))
    } else {
        edited.changed().then_some(0.0)
    };
    let mut list = ui.new_child(egui::UiBuilder::new().max_rect(list));
    draw_models(&mut list, &models, current, scroll_to).map(Picked::Model)
}

const COLUMNS: usize = 3;
const CHIP_HEIGHT: f32 = 37.0;
const CHIP_GAP: f32 = 8.0;

fn chip_fill(hovered: bool) -> Color32 {
    match (c_dark(), hovered) {
        (true, false) => rgba(255, 255, 255, 16),
        (true, true) => rgba(255, 255, 255, 34),
        (false, false) => rgb(0xEFF1F8),
        (false, true) => rgb(0xE1E5F2),
    }
}

/// 只画看得见的几排。返回点到的那一台。
fn draw_models(
    ui: &mut egui::Ui,
    models: &[&Model],
    current: &str,
    scroll_to: Option<f32>,
) -> Option<String> {
    let mut picked = None;
    ui.spacing_mut().item_spacing.y = CHIP_GAP;
    let mut area = egui::ScrollArea::vertical()
        .id_salt("phone_models")
        .auto_shrink(false);
    if let Some(offset) = scroll_to {
        area = area.vertical_scroll_offset(offset);
    }
    let rows = models.len().div_ceil(COLUMNS);
    area.show_rows(ui, CHIP_HEIGHT, rows, |ui, range| {
        let gaps = CHIP_GAP * (COLUMNS - 1) as f32;
        let width = (ui.available_width() - gaps) / COLUMNS as f32;
        for row in range {
            let size = Vec2::new(ui.available_width(), CHIP_HEIGHT);
            let (line, _) = ui.allocate_exact_size(size, Sense::hover());
            for column in 0..COLUMNS {
                let index = row * COLUMNS + column;
                let Some(model) = models.get(index) else {
                    break;
                };
                let left = column as f32 * (width + CHIP_GAP);
                let chip = Rect::from_min_size(
                    line.min + Vec2::new(left, 0.0),
                    Vec2::new(width, CHIP_HEIGHT),
                );
                let resp = interact(ui, chip, ui.id().with(("phone_chip", index)), true);
                let chosen = model.title() == current;
                let (fill, ink, font) = if chosen {
                    (rgb(0x4F46E5), Color32::WHITE, semibold_font(14.0))
                } else {
                    (chip_fill(resp.hovered()), c_primary(), label_font(14.0))
                };
                let painter = ui.painter();
                painter.rect_filled(chip, 12.0, fill);
                let name = fit_to_width(painter, model.title(), font.clone(), width - 16.0);
                painter.text(chip.center(), Align2::CENTER_CENTER, name, font, ink);
                if resp.clicked() {
                    picked = Some(model.full.clone());
                }
            }
        }
    });
    picked
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::super::super::headless::{Headless, click, key};
    use super::*;
    use crate::phone_screen::{Host, HostState, Phase, Settings};

    /// 不开窗口跑这一页。
    struct Page {
        screen: Headless,
        snapshot: Snapshot,
        picker: Option<ModelPicker>,
        out: ExpandedOut,
    }

    impl Page {
        fn new(phase: Phase) -> Self {
            Self::with(Snapshot {
                phase,
                settings: Some(Settings {
                    device: "iPhone 17 Pro Max".into(),
                    zoom: 2,
                    ..Settings::default()
                }),
                host: Host {
                    name: "UU远程".into(),
                    state: HostState::Running,
                },
                ..Snapshot::default()
            })
        }

        fn with(snapshot: Snapshot) -> Self {
            let mut page = Self {
                screen: Headless::new(Vec2::new(680.0, 368.0)),
                snapshot,
                picker: None,
                out: ExpandedOut::new(),
            };
            page.frame(vec![]);
            page
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> Option<PhoneAction> {
            self.out = self.screen.frame(events, |ui| {
                let mut out = ExpandedOut::new();
                let panel = ui.max_rect();
                draw_phone_deck(ui, panel, &self.snapshot, &mut self.picker, &mut out);
                out
            });
            match std::mem::replace(&mut self.out.action, CapsuleAction::None) {
                CapsuleAction::Phone(action) => Some(action),
                _ => None,
            }
        }

        fn click_at(&mut self, pos: Pos2) -> Option<PhoneAction> {
            let did = click(pos).map(|events| self.frame(events));
            did.into_iter().flatten().next()
        }

        fn click(&mut self, text: &str) -> Option<PhoneAction> {
            self.click_at(self.screen.find(text).center())
        }

        /// 点开名单，光标自己落在搜索框里，直接打字。
        fn search(&mut self, query: &str) {
            self.picker = None;
            self.frame(vec![]);
            self.click("iPhone 17 Pro Max");
            self.frame(vec![]);
            self.frame(vec![egui::Event::Text(query.into())]);
            self.frame(vec![]);
        }
    }

    #[test]
    fn 点大按钮就开关() {
        assert_eq!(
            Page::new(Phase::Off).click("关着"),
            Some(PhoneAction::Enable(true))
        );
        for phase in [
            Phase::Starting,
            Phase::Waiting,
            Phase::Connected,
            Phase::Conflict("Snug".into()),
            Phase::Failed("原因".into()),
        ] {
            let did = Page::new(phase.clone()).click("开着");
            assert_eq!(did, Some(PhoneAction::Enable(false)), "{phase:?}");
        }
        let did = Page::new(Phase::Unsupported).click("关着");
        assert_eq!(did, None, "旧系统上打不开");
    }

    #[test]
    fn 两个字母改文字大小_到头就点不动() {
        let press = |zoom, big: usize| {
            let mut page = Page::new(Phase::Waiting);
            page.snapshot.settings.as_mut().unwrap().zoom = zoom;
            page.frame(vec![]);
            let letters = page.screen.all("A");
            assert!(letters[0].height() < letters[1].height(), "左小右大");
            page.click_at(letters[big].center())
        };
        assert_eq!(press(2, 0), Some(PhoneAction::SetZoom(1)));
        assert_eq!(press(2, 1), Some(PhoneAction::SetZoom(3)));
        assert_eq!(press(0, 0), None);
        assert_eq!(press(4, 1), None);
        assert!(Page::new(Phase::Waiting).screen.shows("放大 2 级"));
    }

    #[test]
    fn 点型号展开名单_搜到后点一下就换() {
        let mut page = Page::new(Phase::Waiting);
        page.click("iPhone 17 Pro Max");
        assert!(page.picker.is_some(), "整块都能点");
        assert!(page.out.focus_input, "胶囊要拿到键盘才能打字");
        page.search("mate 70");
        assert!(
            !page.screen.shows("iPhone 17 Pro"),
            "搜了 Mate 70 还列着 iPhone"
        );
        assert_eq!(
            page.click("华为 Mate 70 Pro"),
            Some(PhoneAction::SetModel("华为 Mate 70 Pro".into()))
        );
        assert!(page.picker.is_none(), "选好就收起");
    }

    #[test]
    fn 名单打开时看得到现在这一台() {
        let mut page = Page::new(Phase::Waiting);
        page.snapshot.settings.as_mut().unwrap().device = "华为 Mate 70 Pro".into();
        page.frame(vec![]);
        page.click("华为 Mate 70 Pro");
        page.frame(vec![]);
        assert!(page.screen.shows("搜索型号"));
        assert!(page.screen.shows("华为 Mate 70 Pro"));
        assert!(!page.screen.shows("iPhone 17 Pro"), "得滚到它那里");
    }

    #[test]
    fn 回车选第一个_没搜时不乱选() {
        let mut page = Page::new(Phase::Waiting);
        page.search("");
        assert_eq!(page.frame(key(egui::Key::Enter)), None);
        assert!(page.picker.is_some());
        page.search("17 pro");
        assert_eq!(
            page.frame(key(egui::Key::Enter)),
            Some(PhoneAction::SetModel("Apple iPhone 17 Pro Max".into()))
        );
        assert!(page.picker.is_none());
    }

    #[test]
    fn 清掉搜索或空着回车后_光标还在搜索框里() {
        let mut page = Page::new(Phase::Waiting);
        for (query, pressed) in [("mate", egui::Key::Escape), ("", egui::Key::Enter)] {
            page.search(query);
            page.frame(key(pressed));
            page.frame(vec![egui::Event::Text("17 pro".into())]);
            let typed = page.picker.as_ref().map(|picker| picker.query.as_str());
            assert_eq!(typed, Some("17 pro"), "按了 {pressed:?} 之后打的字");
        }
    }

    #[test]
    fn 搜不到就说搜不到() {
        let mut page = Page::new(Phase::Waiting);
        page.search("诺基亚");
        assert!(
            page.screen
                .shows("名单里没有「诺基亚」，可以先选一台屏幕比例接近的。")
        );
        assert_eq!(page.frame(key(egui::Key::Enter)), None);
    }

    #[test]
    fn 关着时文字和型号点不动() {
        let mut page = Page::new(Phase::Off);
        for letter in page.screen.all("A") {
            assert_eq!(page.click_at(letter.center()), None);
        }
        assert_eq!(page.click("iPhone 17 Pro Max"), None);
        assert!(page.picker.is_none());
    }

    #[test]
    fn 名单开着时组件停了就收起() {
        let mut page = Page::new(Phase::Waiting);
        page.click("iPhone 17 Pro Max");
        page.snapshot.phase = Phase::Off;
        page.frame(vec![]);
        page.frame(vec![]);
        assert!(page.picker.is_none(), "点了也换不成");
    }

    #[test]
    fn 该做的那一步有按钮_点了就做() {
        let mut page = Page::new(Phase::Waiting);
        page.snapshot.host.state = HostState::Closed;
        page.frame(vec![]);
        assert!(page.screen.shows("还差一步"));
        assert_eq!(page.click("打开 UU远程"), Some(PhoneAction::OpenHost));
        assert_eq!(
            Page::new(Phase::Conflict("Snug".into())).click("退出 Snug"),
            Some(PhoneAction::QuitConflict)
        );
        assert_eq!(
            Page::new(Phase::NeedsPermission).click("去授权"),
            Some(PhoneAction::GrantPermission)
        );
    }

    #[test]
    fn 上次什么时候连的_有事要做或正连着就不说() {
        let mut page = Page::new(Phase::Waiting);
        assert!(!page.screen.shows("上次连接"), "没连过就不提");
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        page.snapshot.last_connected = Some(now.unwrap().as_secs() - 10 * 3600);
        page.frame(vec![]);
        assert!(page.screen.shows("上次连接") && page.screen.shows("10 小时前"));
        page.snapshot.phase = Phase::Connected;
        page.frame(vec![]);
        assert!(!page.screen.shows("上次连接"));
        page.snapshot.phase = Phase::Conflict("Snug".into());
        page.frame(vec![]);
        assert!(!page.screen.shows("上次连接"), "那里是按钮");
    }

    #[test]
    fn 还没问到设置也能打开开关() {
        let mut page = Page::with(Snapshot::default());
        assert_eq!(page.click("关着"), Some(PhoneAction::Enable(true)));
    }

    #[test]
    fn 开关灯时接着画_画完就停() {
        let mut page = Page::new(Phase::Off);
        assert!(!page.out.animating, "没动就不该一直重画");
        page.snapshot.phase = Phase::Starting;
        page.frame(vec![]);
        assert!(page.out.animating);
        for _ in 0..60 {
            page.frame(vec![]);
        }
        assert!(!page.out.animating);
    }
}
