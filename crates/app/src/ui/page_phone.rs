//! 使用偏好里的「手机屏」卡片（F-1095、F-1096，仅 macOS）：开关，型号、文字大小、此刻的状态，
//! 以及该由用户做的下一步。胶囊里那一句也在这里写。

use super::*;
use crate::phone_models::{Models, Row};
use crate::phone_screen::{self, Phase, PhoneScreen, Snapshot, Spec};

/// 文字最多放大几级，和组件一致（上游 `ZoomSteps.range`）。
const MAX_ZOOM: u8 = 4;
const MODEL_ROW: f32 = 28.0;
/// 建屏、把画面带过去都要几秒，这时用户等着就好
const ENTERING: &str = "手机已连入，正在准备手机屏";
/// 名单一次看得到几行；留半行，看得出下面还有
const MODELS_SHOWN: f32 = 7.5;

/// 用户在卡片里做的事。
#[derive(Debug, Clone, PartialEq, Eq)]
enum Action {
    QuitConflict,
    GrantPermission,
    /// 展开或收起型号名单
    TogglePicker,
    /// 换型号，「品牌 型号」
    SetModel(String),
    SetZoom(u8),
}

/// 状态行：圆点颜色、一句话、按钮。
#[derive(Debug, PartialEq)]
struct StatusLine {
    dot: Color32,
    text: String,
    action: Option<(Action, String)>,
}

/// 把组件的状态说成人话；`None` 是没什么可说的（开关关着）。
fn status_line(snapshot: &Snapshot) -> Option<StatusLine> {
    let line = |dot, text: String| StatusLine {
        dot,
        text,
        action: None,
    };
    Some(match &snapshot.phase {
        Phase::Off => return None,
        Phase::Unsupported => line(muted(), "需要 macOS 14 或更新".into()),
        Phase::Starting => line(muted(), "正在启动…".into()),
        Phase::Waiting => line(muted(), "等待手机连入".into()),
        Phase::Connected if snapshot.watching => line(GREEN, "手机正在使用".into()),
        Phase::Connected if snapshot.entering => line(GREEN, ENTERING.into()),
        Phase::Connected => {
            let remote = snapshot.remote.as_deref().unwrap_or("远程软件");
            line(
                GREEN,
                format!("手机已连入，在 {remote} 的屏幕列表里选「手机屏」"),
            )
        }
        Phase::Reconnecting => line(AMBER, "连接断开，等手机重新连入".into()),
        Phase::NeedsPermission => StatusLine {
            action: Some((Action::GrantPermission, "前往授权".into())),
            ..line(AMBER, "需要辅助功能授权".into())
        },
        Phase::Conflict(name) => StatusLine {
            action: Some((Action::QuitConflict, format!("退出 {name}"))),
            ..line(AMBER, format!("{name} 正在运行，先退出它才能开启"))
        },
        Phase::Failed(reason) => line(ERROR, reason.clone()),
    })
}

/// 能改的型号和字号；组件听不到命令时是 `None`，那时只留该做的那一件事。
fn adjustable(snapshot: &Snapshot) -> Option<(&str, u8)> {
    match snapshot.phase {
        Phase::Waiting | Phase::Connected | Phase::Reconnecting => {
            let settings = snapshot.settings.as_ref()?;
            Some((&settings.device, settings.zoom))
        }
        _ => None,
    }
}

fn zoom_text(steps: u8) -> String {
    match steps {
        0 => "不放大".into(),
        n => format!("放大 {n} 级"),
    }
}

/// 胶囊「屏幕与外设」页的一句话；手机没连着就不说。
pub(in crate::ui) fn capsule_line(snapshot: &Snapshot) -> Option<String> {
    if snapshot.phase != Phase::Connected {
        return None;
    }
    if !snapshot.watching {
        let entering = snapshot.entering.then_some(ENTERING);
        return Some(entering.unwrap_or("手机已连入，还没选「手机屏」").into());
    }
    let device = snapshot.settings.as_ref().map_or("手机", |s| &s.device);
    Some(format!("手机屏：{device} 正在使用"))
}

/// 展开着的型号名单。
pub(in crate::ui) struct ModelPicker {
    models: Result<Models, &'static str>,
    query: String,
    /// 刚展开：光标放进搜索框，名单滚到现在这一台
    fresh: bool,
}

impl ModelPicker {
    fn open() -> Self {
        Self {
            models: models_path()
                .ok_or(crate::phone_models::UNREADABLE)
                .and_then(|path| Models::load(&path)),
            query: String::new(),
            fresh: true,
        }
    }
}

fn models_path() -> Option<PathBuf> {
    let bundled = Spec::current(None).and_then(|spec| spec.models());
    // 开发时直接跑二进制，没有组件包：用仓库里的那份
    #[cfg(debug_assertions)]
    let bundled = bundled.or_else(|| {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        Some(root.join("../../helpers/phone-screen/upstream/Assets/device-models.json"))
    });
    bundled
}

/// 预览用的假状态（`FESILENT_UI_PREVIEW_PHONE=waiting` 等；`models:mate` 是展开名单并搜 mate）。
fn preview_snapshot() -> Option<Snapshot> {
    let state = std::env::var("FESILENT_UI_PREVIEW_PHONE").ok()?;
    let phase = match state.split(':').next().unwrap_or_default() {
        "waiting" | "models" => Phase::Waiting,
        "picking" | "entering" | "connected" => Phase::Connected,
        "reconnecting" => Phase::Reconnecting,
        "conflict" => Phase::Conflict("Snug".into()),
        "permission" => Phase::NeedsPermission,
        "failed" => Phase::Failed("手机屏组件反复退出，请到「关于与诊断」导出诊断包".into()),
        "unsupported" => Phase::Unsupported,
        _ => Phase::Off,
    };
    Some(Snapshot {
        phase,
        settings: Some(phone_screen::Settings {
            device: "iPhone 17 Pro Max".into(),
            zoom: 4,
            ..Default::default()
        }),
        remote: Some("UU远程".into()),
        entering: state == "entering",
        watching: state == "connected",
        ..Snapshot::default()
    })
}

impl App {
    /// 让组件跟上设置：开着就启动，关掉就让它收尾退出。从没打开过就连后台线程也不建。
    pub(in crate::ui) fn sync_phone_screen(&mut self) {
        if self.ui_preview {
            return;
        }
        let on = self.config.lock().map(|c| c.phone_screen).unwrap_or(false);
        if on && self.phone_screen.is_none() {
            let Some(spec) = Spec::current(self.args.log_dir.clone()) else {
                tracing::warn!(target: "mouseshare::phone", "找不到用户目录，手机屏无法启动");
                return;
            };
            let proxy = self.proxy.clone();
            let status = Arc::clone(&self.handle.status);
            self.phone_screen = Some(PhoneScreen::new(spec, move |snapshot| {
                // 会话据此暂停、恢复穿屏；主窗口没开着也要说
                status.set_phone_remote(snapshot.occupied);
                let _ = proxy.send_event(UserEvent::PanelRepaint);
            }));
        }
        if let Some(phone) = &self.phone_screen {
            phone.set_enabled(on);
        }
    }

    /// 手机屏此刻的状态；预览时是假的。
    pub(in crate::ui) fn phone_snapshot(&self) -> Snapshot {
        if self.ui_preview {
            return preview_snapshot().unwrap_or_default();
        }
        match &self.phone_screen {
            Some(phone) => phone.snapshot(),
            None if phone_screen::supported() => Snapshot::default(),
            None => Snapshot {
                phase: Phase::Unsupported,
                ..Snapshot::default()
            },
        }
    }

    pub(super) fn draw_phone_screen_card(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &mut Config,
        dirty: &mut bool,
    ) {
        let snapshot = self.phone_snapshot();
        let preview = self
            .ui_preview
            .then(|| std::env::var("FESILENT_UI_PREVIEW_PHONE").ok())
            .flatten();
        if let Some(query) = preview.as_deref().and_then(|p| p.strip_prefix("models"))
            && self.phone_picker.is_none()
        {
            self.phone_picker = Some(ModelPicker {
                query: query.trim_start_matches(':').to_owned(),
                ..ModelPicker::open()
            });
        }
        let top = ui.cursor().min;
        card(ui, "", "", |ui| {
            ui.label(medium_text("手机屏", 16.0));
            ui.add_space(2.0);
            ui.label(
                RichText::new("手机用 UU远程 连入这台 Mac 时，自动多出一块和手机一样大的屏幕。")
                    .size(12.5)
                    .color(muted()),
            );
            ui.add_space(10.0);
            // 旧系统上不能打开；设置若是从别的 Mac 带来的，仍可以关掉
            let usable = snapshot.phase != Phase::Unsupported || cfg.phone_screen;
            ui.add_enabled_ui(usable, |ui| {
                if setting_toggle_row(
                    ui,
                    "开启手机屏",
                    "在手机上点一个窗口就铺满；断开后窗口回到原处，这块屏幕自动消失。",
                    &mut cfg.phone_screen,
                ) {
                    *dirty = true;
                }
            });
            if adjustable(&snapshot).is_none() {
                self.phone_picker = None;
            }
            if let Some(line) = status_line(&snapshot) {
                ui.add_space(8.0);
                if let Some(action) = draw_details(ui, &snapshot, &line, &mut self.phone_picker) {
                    self.perform_phone_action(action);
                }
            }
        });
        if preview.is_some() {
            // 卡片在页面下半截，截图时滚到它
            let bottom = egui::pos2(ui.max_rect().right(), ui.cursor().top());
            ui.scroll_to_rect(egui::Rect::from_min_max(top, bottom), Some(Align::Center));
        }
    }

    fn perform_phone_action(&mut self, action: Action) {
        match action {
            Action::GrantPermission => page_workspace::open_accessibility_settings(),
            Action::TogglePicker => {
                self.phone_picker = match self.phone_picker.take() {
                    Some(_) => None,
                    None => Some(ModelPicker::open()),
                };
            }
            Action::QuitConflict => {
                if let Some(phone) = &self.phone_screen {
                    phone.quit_conflict();
                }
            }
            Action::SetZoom(steps) => {
                if let Some(phone) = &self.phone_screen {
                    phone.set_zoom(steps);
                }
            }
            Action::SetModel(full) => {
                self.phone_picker = None;
                if let Some(phone) = &self.phone_screen {
                    phone.set_model(&full);
                }
            }
        }
    }
}

/// 开关下面的几行：型号、文字大小、状态。返回用户做的事。
fn draw_details(
    ui: &mut egui::Ui,
    snapshot: &Snapshot,
    line: &StatusLine,
    picker: &mut Option<ModelPicker>,
) -> Option<Action> {
    let mut action = None;
    surface_well(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        if let Some((device, zoom)) = adjustable(snapshot) {
            detail_row(
                ui,
                "手机型号",
                |ui| {
                    ui.add(egui::Label::new(medium_text(device, 13.0)).truncate());
                },
                |ui| {
                    let label = if picker.is_some() { "收起" } else { "更改" };
                    if text_button(ui, label).clicked() {
                        action = Some(Action::TogglePicker);
                    }
                },
            );
            if let Some(picker) = picker {
                action = draw_model_picker(ui, picker, device).or(action.take());
            }
            detail_row(
                ui,
                "文字大小",
                |ui| {
                    ui.label(medium_text(zoom_text(zoom), 13.0));
                    ui.label(RichText::new("终端和代码编辑器").size(12.0).color(muted()))
                        .on_hover_text(
                            "窗口铺满手机屏时，把它们的文字放大几级；下次点开窗口时生效",
                        );
                },
                |ui| {
                    // 从右往左排
                    if step_button(ui, "+", zoom < MAX_ZOOM) {
                        action = Some(Action::SetZoom(zoom + 1));
                    }
                    if step_button(ui, "−", zoom > 0) {
                        action = Some(Action::SetZoom(zoom - 1));
                    }
                },
            );
        }
        detail_row(
            ui,
            "状态",
            |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let (dot, _) = ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                ui.painter().circle_filled(dot.center(), 3.8, line.dot);
                let text = RichText::new(&line.text).size(12.5).color(ink());
                ui.add(egui::Label::new(text).wrap());
            },
            |ui| {
                if let Some((next, label)) = &line.action
                    && compact_button(ui, label).clicked()
                {
                    action = Some(next.clone());
                }
            },
        );
    });
    action
}

/// 一行：左边写是什么，中间是现在的值，右边放操作。
fn detail_row(
    ui: &mut egui::Ui,
    label: &str,
    value: impl FnOnce(&mut egui::Ui),
    controls: impl FnOnce(&mut egui::Ui),
) {
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), 30.0),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            controls(ui);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(66.0, 20.0), egui::Sense::hover());
                ui.painter().text(
                    rect.left_center(),
                    egui::Align2::LEFT_CENTER,
                    label,
                    egui::FontId::proportional(12.5),
                    muted(),
                );
                value(ui);
            });
        },
    );
}

fn step_button(ui: &mut egui::Ui, symbol: &str, enabled: bool) -> bool {
    ui.add_enabled_ui(enabled, |ui| symbol_button(ui, symbol).clicked())
        .inner
}

/// 型号名单：搜索框和按品牌分组的列表。选中就换；Esc 收起，回车选第一个。
fn draw_model_picker(ui: &mut egui::Ui, picker: &mut ModelPicker, current: &str) -> Option<Action> {
    let models = match &picker.models {
        Ok(models) => models,
        Err(reason) => {
            ui.label(RichText::new(*reason).size(12.5).color(ERROR));
            return None;
        }
    };
    let search = ui.add(
        egui::TextEdit::singleline(&mut picker.query)
            .hint_text(RichText::new("搜型号，如 17 Pro、Mate 70").color(muted()))
            .margin(egui::Margin::symmetric(10, 6))
            .desired_width(f32::INFINITY),
    );
    let fresh = std::mem::take(&mut picker.fresh);
    if fresh {
        search.request_focus();
    }
    let rows = models.search(&picker.query);
    let (escape, enter) = ui.input(|input| {
        (
            input.key_pressed(egui::Key::Escape),
            input.key_pressed(egui::Key::Enter),
        )
    });
    if escape {
        return Some(Action::TogglePicker);
    }
    if enter
        && search.lost_focus()
        && !picker.query.trim().is_empty()
        && let Some(first) = rows.iter().find_map(|row| match row {
            Row::Model(model) => Some(model.full.clone()),
            Row::Brand(_) => None,
        })
    {
        return Some(Action::SetModel(first));
    }
    if rows.is_empty() {
        let hint = format!(
            "名单里没有「{}」，可以先选一台屏幕比例接近的。",
            picker.query.trim()
        );
        ui.add_space(4.0);
        ui.label(RichText::new(hint).size(12.5).color(muted()));
        ui.add_space(4.0);
        return None;
    }
    // 外层页面也在滚动，不写最小高度会被压成两三行
    let height = MODEL_ROW * MODELS_SHOWN.min(rows.len() as f32);
    let mut list = egui::ScrollArea::vertical()
        .id_salt("phone_models")
        .max_height(height)
        .min_scrolled_height(height)
        .auto_shrink([false, true]);
    if search.changed() {
        list = list.vertical_scroll_offset(0.0);
    } else if fresh
        && let Some(index) = rows
            .iter()
            .position(|row| matches!(row, Row::Model(model) if model.title() == current))
    {
        list = list.vertical_scroll_offset(index.saturating_sub(3) as f32 * MODEL_ROW);
    }
    let mut picked = None;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        list.show_rows(ui, MODEL_ROW, rows.len(), |ui, range| {
            for row in &rows[range] {
                match row {
                    Row::Brand(name) => draw_brand_row(ui, name),
                    Row::Model(model) => {
                        if draw_model_row(ui, &model.name, model.title() == current) {
                            picked = Some(Action::SetModel(model.full.clone()));
                        }
                    }
                }
            }
        });
    });
    ui.add_space(6.0);
    picked
}

fn draw_brand_row(ui: &mut egui::Ui, name: &str) {
    let size = Vec2::new(ui.available_width(), MODEL_ROW);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().text(
        rect.left_center() + Vec2::new(4.0, 3.0),
        egui::Align2::LEFT_CENTER,
        name,
        medium_font(11.5),
        muted(),
    );
}

fn draw_model_row(ui: &mut egui::Ui, name: &str, current: bool) -> bool {
    let size = Vec2::new(ui.available_width(), MODEL_ROW);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, 8.0, purple_wash());
    }
    let color = if current { purple() } else { ink() };
    ui.painter().text(
        rect.left_center() + Vec2::new(12.0, 0.0),
        egui::Align2::LEFT_CENTER,
        name,
        egui::FontId::proportional(13.0),
        color,
    );
    if current {
        let c = rect.right_center() - Vec2::new(20.0, 0.0);
        let tick = [
            c + Vec2::new(-4.5, 0.0),
            c + Vec2::new(-1.2, 3.4),
            c + Vec2::new(5.0, -3.8),
        ];
        ui.painter().add(egui::Shape::line(
            tick.to_vec(),
            Stroke::new(1.6_f32, color),
        ));
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn settings(zoom: u8) -> Option<phone_screen::Settings> {
        Some(phone_screen::Settings {
            device: "iPhone 17 Pro Max".into(),
            zoom,
            ..Default::default()
        })
    }

    fn snapshot(phase: Phase, watching: bool) -> Snapshot {
        Snapshot {
            phase,
            settings: settings(4),
            remote: Some("UU远程".into()),
            watching,
            ..Snapshot::default()
        }
    }

    fn at(phase: Phase, watching: bool) -> Option<StatusLine> {
        status_line(&snapshot(phase, watching))
    }

    #[test]
    fn 每个阶段都说清楚现在怎样和下一步做什么() {
        assert_eq!(at(Phase::Off, false), None);
        let text = |phase, watching| at(phase, watching).unwrap().text;
        assert_eq!(text(Phase::Waiting, false), "等待手机连入");
        assert_eq!(
            text(Phase::Connected, false),
            "手机已连入，在 UU远程 的屏幕列表里选「手机屏」",
            "连入了但看的还是主屏，要告诉用户怎么选过来"
        );
        assert_eq!(text(Phase::Connected, true), "手机正在使用");
        let entering = Snapshot {
            entering: true,
            ..snapshot(Phase::Connected, false)
        };
        assert_eq!(
            status_line(&entering).unwrap().text,
            "手机已连入，正在准备手机屏",
            "会自动进去，这时不该让用户去选"
        );
        assert_eq!(text(Phase::Unsupported, false), "需要 macOS 14 或更新");
        assert_eq!(text(Phase::Failed("原因原文".into()), false), "原因原文");
    }

    #[test]
    fn 能由用户解决的状态都带按钮() {
        let action = |phase| at(phase, false).unwrap().action;
        assert_eq!(
            action(Phase::Conflict("Snug".into())),
            Some((Action::QuitConflict, "退出 Snug".into()))
        );
        assert_eq!(
            action(Phase::NeedsPermission),
            Some((Action::GrantPermission, "前往授权".into()))
        );
        assert_eq!(action(Phase::Waiting), None);
        assert_eq!(action(Phase::Connected), None);
    }

    #[test]
    fn 型号和字号只在组件听得到时给改() {
        for phase in [Phase::Waiting, Phase::Connected, Phase::Reconnecting] {
            assert_eq!(
                adjustable(&snapshot(phase.clone(), false)),
                Some(("iPhone 17 Pro Max", 4)),
                "{phase:?}"
            );
        }
        for phase in [
            Phase::Off,
            Phase::Unsupported,
            Phase::Starting,
            Phase::NeedsPermission,
            Phase::Conflict("Snug".into()),
            Phase::Failed("原因".into()),
        ] {
            assert_eq!(
                adjustable(&snapshot(phase.clone(), false)),
                None,
                "{phase:?} 时只留该做的那一件事"
            );
        }
    }

    /// 不开窗口跑这几行：按画出来的字找到位置点下去，看发出什么命令。
    struct Screen {
        ctx: egui::Context,
        snapshot: Snapshot,
        picker: Option<ModelPicker>,
        texts: Vec<(String, egui::Rect)>,
    }

    impl Screen {
        fn new(zoom: u8) -> Self {
            let ctx = egui::Context::default();
            let mut fonts = egui::FontDefinitions::default();
            let plain = fonts.families[&egui::FontFamily::Proportional].clone();
            fonts
                .families
                .insert(egui::FontFamily::Name("medium".into()), plain);
            ctx.set_fonts(fonts);
            let mut screen = Self {
                ctx,
                snapshot: Snapshot {
                    settings: settings(zoom),
                    ..snapshot(Phase::Waiting, false)
                },
                picker: None,
                texts: Vec::new(),
            };
            screen.frame(vec![]);
            screen
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> Option<Action> {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(700.0, 600.0),
                )),
                events,
                ..Default::default()
            };
            let line = status_line(&self.snapshot).unwrap();
            let mut action = None;
            let output = self.ctx.clone().run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    action = draw_details(ui, &self.snapshot, &line, &mut self.picker);
                });
            });
            self.texts = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => Some((
                        text.galley.job.text.clone(),
                        egui::Rect::from_min_size(text.pos, text.galley.size()),
                    )),
                    _ => None,
                })
                .collect();
            action
        }

        fn click(&mut self, text: &str) -> Option<Action> {
            let found = self.texts.iter().find(|(t, _)| t == text);
            let pos = found
                .unwrap_or_else(|| panic!("没画出「{text}」"))
                .1
                .center();
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(vec![egui::Event::PointerMoved(pos)]);
            let down = self.frame(vec![button(true)]);
            let up = self.frame(vec![button(false)]);
            down.or(up)
        }

        fn key(&mut self, key: egui::Key) -> Option<Action> {
            self.frame(vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }])
        }

        /// 展开名单，光标自己落在搜索框里，直接打字。
        fn search(&mut self, query: &str) {
            self.picker = Some(ModelPicker::open());
            self.frame(vec![]);
            self.frame(vec![egui::Event::Text(query.into())]);
            self.frame(vec![]);
        }

        fn shows(&self, text: &str) -> bool {
            self.texts.iter().any(|(t, _)| t == text)
        }
    }

    #[test]
    fn 加减号改字号_到头就点不动() {
        assert_eq!(Screen::new(2).click("+"), Some(Action::SetZoom(3)));
        assert_eq!(Screen::new(2).click("−"), Some(Action::SetZoom(1)));
        assert_eq!(Screen::new(4).click("+"), None);
        assert_eq!(Screen::new(0).click("−"), None);
    }

    #[test]
    fn 点更改展开名单_搜到后点一下就换() {
        let mut screen = Screen::new(4);
        assert_eq!(screen.click("更改"), Some(Action::TogglePicker));
        screen.search("mate 70");
        assert!(screen.shows("收起"));
        assert!(!screen.shows("iPhone 17 Pro"), "搜了 Mate 70 还列着 iPhone");
        assert_eq!(
            screen.click("Mate 70 Pro"),
            Some(Action::SetModel("华为 Mate 70 Pro".into()))
        );
    }

    #[test]
    fn 回车选第一个_没搜时不乱选_退出键收起() {
        let mut screen = Screen::new(4);
        screen.search("");
        assert_eq!(screen.key(egui::Key::Enter), None, "没搜就回车不能换型号");
        screen.search("17 pro");
        assert_eq!(
            screen.key(egui::Key::Enter),
            Some(Action::SetModel("Apple iPhone 17 Pro Max".into()))
        );
        screen.search("mate");
        assert_eq!(screen.key(egui::Key::Escape), Some(Action::TogglePicker));
    }

    #[test]
    fn 字号说成人话() {
        assert_eq!(zoom_text(0), "不放大");
        assert_eq!(zoom_text(4), "放大 4 级");
    }

    #[test]
    fn 胶囊只在手机连着时说一句() {
        let line = |phase, watching| capsule_line(&snapshot(phase, watching));
        assert_eq!(
            line(Phase::Connected, true).as_deref(),
            Some("手机屏：iPhone 17 Pro Max 正在使用")
        );
        assert_eq!(
            line(Phase::Connected, false).as_deref(),
            Some("手机已连入，还没选「手机屏」"),
            "手机看的还是主屏，不能说正在使用"
        );
        let entering = Snapshot {
            entering: true,
            ..snapshot(Phase::Connected, false)
        };
        assert_eq!(
            capsule_line(&entering).as_deref(),
            Some("手机已连入，正在准备手机屏")
        );
        for phase in [Phase::Off, Phase::Waiting, Phase::Reconnecting] {
            assert_eq!(line(phase.clone(), false), None, "{phase:?}");
        }
    }
}
