//! 手机屏的界面共用的部分（F-1103）：此刻该说什么、用户能做什么、型号名单，以及 App 怎么照办。
//! 画在哪里由各处自己定，胶囊里的是 `capsule_phone`。

use super::*;
use crate::phone_models::{Model, Models};
use crate::phone_screen::{
    self, Host, HostState, Phase as PhonePhase, PhoneScreen, Settings, Spec, Toggle,
};
use egui::{Color32, Rect, Sense, Vec2};
use status_capsule::draw_search_icon;

/// 文字最多放大几级，和组件一致（上游 `ZoomSteps.range`）。
pub(super) const MAX_ZOOM: u8 = 4;

/// 能用的一家远控，连上以后怎么选到手机屏。和组件登记的那几家一致，先后也一样。
struct Remote {
    name: &'static str,
    /// 还没连的时候说一句：「点这台 Mac」以后还要做什么
    then: &'static str,
    /// 连上了、看的还是主屏时，具体怎么做
    pick: &'static str,
}

const REMOTES: [Remote; 5] = [
    // 组件会把画面带过去（`AutoEnter`），没带成才要自己选
    Remote {
        name: "UU远程",
        then: "会自动进到手机屏。",
        pick: "在 UU远程 的屏幕列表里选「手机屏」。",
    },
    // 「相对鼠标」只发光标的位移，点不到手指按的地方
    Remote {
        name: "CrossDesk",
        then: "再从「显示器」里选「手机屏」。",
        pick: "在「显示器」里选「手机屏」，再把「相对鼠标」点成「绝对鼠标」。",
    },
    // 下面三家的列表不写屏名，新建的排在最后
    Remote {
        name: "连连控",
        then: "再切到最后一个显示器。",
        pick: "切到最后一个显示器，输入模式选「触控」。",
    },
    Remote {
        name: "RustDesk",
        then: "再切到最后一个显示器。",
        pick: "切到最后一个显示器，再点手形图标选「触屏模式」。",
    },
    Remote {
        name: "ToDesk",
        then: "再从「屏幕」里选最后一个。",
        pick: "在工具栏的「屏幕」里选最后一个。",
    },
];

fn remote(name: &str) -> Option<&'static Remote> {
    REMOTES.iter().find(|remote| remote.name == name)
}

/// 用户在手机屏的界面里做的事。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PhoneAction {
    /// 界面打开了：开关关着时去问一声现在的设置
    Peek,
    Enable(bool),
    SetZoom(u8),
    /// 换型号，「品牌 型号」
    SetModel(String),
    /// 分辨率换成这么宽的那一档，见 `Resolution::stops`
    SetResolution(u32),
    SetOption(Toggle, bool),
    ForceQuitConflict,
    GrantPermission,
    /// Windows：装、卸手机屏的驱动
    InstallDriver,
    RemoveDriver,
    /// 去给截图要的录屏权限
    AllowRecording,
    OpenHost,
}

/// 整页此刻是什么气氛，灯的颜色照它来。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mood {
    Off,
    On,
    /// 开着，但有一件事要用户做
    Todo,
}

/// 此刻该说的话。
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Status {
    pub mood: Mood,
    pub title: &'static str,
    pub detail: String,
    /// 能由用户解决时，该做的那一步
    pub fix: Option<Fix>,
}

/// 一个按钮写什么、做什么。
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Fix {
    pub label: String,
    /// 按过了、正在办就是 `None`：按钮还在，点不动
    pub action: Option<PhoneAction>,
}

impl Fix {
    fn new(action: PhoneAction, label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            action: Some(action),
        }
    }

    /// 按过了就只写正在办。
    fn or_doing(self, snapshot: &phone_screen::Snapshot, doing: &str) -> Self {
        if snapshot.asked {
            Self {
                label: doing.into(),
                action: None,
            }
        } else {
            self
        }
    }
}

pub(super) fn status(snapshot: &phone_screen::Snapshot) -> Status {
    let plain = |title, detail: &str| Status {
        mood: Mood::On,
        title,
        detail: detail.to_owned(),
        fix: None,
    };
    let todo = |detail: String, fix| Status {
        mood: Mood::Todo,
        title: "还差一步",
        detail,
        fix,
    };
    match &snapshot.phase {
        PhonePhase::Off => Status {
            mood: Mood::Off,
            ..plain("手机屏关着", "打开以后，手机连进来就有一块合身的屏幕。")
        },
        PhonePhase::Unsupported => Status {
            mood: Mood::Off,
            ..plain("这台 Mac 用不了手机屏", "需要 macOS 14 或更新。")
        },
        PhonePhase::Starting => plain("正在打开…", "几秒就好。"),
        PhonePhase::Waiting => waiting(snapshot),
        PhonePhase::Connected if snapshot.watching => {
            plain("手机正在使用", "断开后，窗口自动回到原来的位置。")
        }
        PhonePhase::Connected if snapshot.entering => {
            plain("手机连进来了", "正在准备手机屏，几秒就好。")
        }
        PhonePhase::Connected => {
            let name = snapshot.remote.as_deref().unwrap_or("远程软件");
            let detail = if snapshot.unseen {
                format!("在手机上断开 {name}，马上再连一次，就选得到手机屏了。")
            } else {
                remote(name).map_or_else(
                    || format!("在 {name} 的屏幕列表里选「手机屏」。"),
                    |remote| remote.pick.to_owned(),
                )
            };
            plain("手机连进来了", &detail)
        }
        PhonePhase::Reconnecting => plain("手机断开了", "重新连进来，会接着用刚才的手机屏。"),
        PhonePhase::NeedsPermission if snapshot.windows => todo(
            "第一次用要装一个显示驱动，Windows 会问两次，都同意就好。".into(),
            Some(Fix::new(PhoneAction::InstallDriver, "安装驱动")),
        ),
        PhonePhase::Installing => plain(
            "正在安装驱动…",
            "Windows 会问两次，先选「是」，再选「安装」。",
        ),
        PhonePhase::NeedsPermission => todo(
            "需要「辅助功能」权限，才能让窗口铺满手机屏。".into(),
            Some(Fix::new(PhoneAction::GrantPermission, "去授权")),
        ),
        PhonePhase::Clearing(name) => {
            let detail = format!("正在关掉 {name}，它和手机屏不能一起用。");
            plain("稍等几秒", &detail)
        }
        PhonePhase::Conflict(name) => todo(
            format!("{name} 关不掉，它和手机屏不能一起用。"),
            Some(
                Fix::new(PhoneAction::ForceQuitConflict, "强制关闭")
                    .or_doing(snapshot, "正在关闭…"),
            ),
        ),
        PhonePhase::Failed(reason) => Status {
            title: "手机屏没开起来",
            ..todo(reason.clone(), None)
        },
    }
}

/// 开好了，在等手机：能不能连进来还要看远控在不在。
fn waiting(snapshot: &phone_screen::Snapshot) -> Status {
    if snapshot.windows {
        // 还认不出手机连没连着（F-1126），连着时这句话也得对
        return Status {
            mood: Mood::On,
            title: "手机屏开着",
            detail: "在手机上打开 UU远程，点这台电脑，再换到新多出来的那块屏幕。".into(),
            fix: None,
        };
    }
    let name = &snapshot.host.name;
    let (detail, fix) = match snapshot.host.state {
        HostState::Running => {
            let last = remote(name).map_or("再在屏幕列表里选「手机屏」。", |remote| {
                remote.then
            });
            return Status {
                mood: Mood::On,
                title: "手机随时可以连",
                detail: format!("在手机上打开 {name}，点这台 Mac，{last}"),
                fix: None,
            };
        }
        HostState::Closed => (
            format!("{name} 没打开，手机可能连不上这台 Mac。"),
            Some(
                Fix::new(PhoneAction::OpenHost, format!("打开 {name}"))
                    .or_doing(snapshot, "正在打开…"),
            ),
        ),
        HostState::Missing => {
            let names = REMOTES.map(|remote| remote.name);
            let (last, rest) = names.split_last().unwrap_or((&"", &[]));
            let detail = format!("先在这台 Mac 上装一个：{} 或 {last}。", rest.join("、"));
            (detail, None)
        }
    };
    Status {
        mood: Mood::Todo,
        title: "还差一步",
        detail,
        fix,
    }
}

/// 组件在运行、叫得应。设置什么时候都能改，去要录屏权限得它在才行。
pub(super) fn listening(phase: &PhonePhase) -> bool {
    match phase {
        PhonePhase::Waiting
        | PhonePhase::Connected
        | PhonePhase::Reconnecting
        | PhonePhase::NeedsPermission
        | PhonePhase::Installing
        | PhonePhase::Clearing(_)
        | PhonePhase::Conflict(_) => true,
        PhonePhase::Off
        | PhonePhase::Unsupported
        | PhonePhase::Starting
        | PhonePhase::Failed(_) => false,
    }
}

/// 文字大小的样子里，命令前面的那几个字。
pub(super) fn prompt(windows: bool) -> &'static str {
    if windows { "C:\\> " } else { "~ % " }
}

pub(super) fn zoom_text(steps: u8, windows: bool) -> String {
    match steps {
        // Windows 的缩放比例，和系统设置里写的一样
        n if windows => format!("{}%", 100 + 25 * u32::from(n)),
        0 => "不放大".into(),
        n => format!("放大 {n} 级"),
    }
}

/// 名字、读数的字重（中文西文都是苹方 Medium）。
pub(super) fn label_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("label".into()))
}

/// 标题、按钮的字重（中文西文都是苹方 Semibold）。
pub(super) fn semibold_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("semibold".into()))
}

/// 一块能点的地方；`active` 为假时只看得见。
pub(super) fn interact(ui: &egui::Ui, rect: Rect, id: egui::Id, active: bool) -> egui::Response {
    if active {
        ui.interact(rect, id, Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        ui.interact(rect, id, Sense::hover())
    }
}

/// 展开着的型号名单。
pub(super) struct ModelPicker {
    pub models: Models,
    pub query: String,
    /// 刚展开：名单滚到现在这一台
    pub fresh: bool,
    /// 这一帧把光标放进搜索框
    pub focus: bool,
}

impl ModelPicker {
    pub fn open() -> Self {
        Self {
            models: Models::bundled(),
            query: String::new(),
            fresh: true,
            focus: true,
        }
    }

    /// 搜到的型号，按名单的先后，没搜就是全部。
    pub fn found(&self) -> Vec<&Model> {
        self.models.search(&self.query)
    }

    /// 搜了东西的话，排第一的那台。
    pub fn first(&self) -> Option<&Model> {
        if self.query.trim().is_empty() {
            return None;
        }
        self.found().first().copied()
    }

    /// 没搜到时说的话。
    pub fn not_found(&self) -> String {
        let query = self.query.trim();
        format!("名单里没有「{query}」，可以先选一台屏幕比例接近的。")
    }
}

/// 名单上做完了什么。
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Picked {
    /// 换成这台，「品牌 型号」
    Model(String),
    /// 不选了，收起
    Nothing,
}

/// 搜索框的几个颜色：打的字、图标、没打字时的提示、边框。
pub(super) struct FieldColors {
    pub ink: Color32,
    pub icon: Color32,
    pub hint: Color32,
    pub line: Color32,
}

/// 名单上面的搜索框，`tail` 是右边让出多宽。回车选第一个；退出键先清掉搜的字，没字了就收起。
pub(super) fn search_field(
    ui: &mut egui::Ui,
    field: Rect,
    tail: f32,
    picker: &mut ModelPicker,
    colors: &FieldColors,
) -> (egui::Response, Option<Picked>) {
    let line = egui::Stroke::new(1.0_f32, colors.line);
    ui.painter()
        .rect_stroke(field, 14.0, line, egui::StrokeKind::Inside);
    let icon = field.left_center() + Vec2::new(23.0, 0.0);
    draw_search_icon(ui.painter(), icon, colors.icon);
    let edit = egui::TextEdit::singleline(&mut picker.query)
        .id(ui.id().with("phone_search"))
        .frame(false)
        .margin(egui::Margin::ZERO)
        .vertical_align(egui::Align::Center)
        .font(egui::FontId::proportional(15.0))
        .text_color(colors.ink)
        .hint_text(egui::RichText::new("搜索型号").color(colors.hint));
    let room = Rect::from_min_max(
        field.min + Vec2::new(41.0, 4.0),
        field.max - Vec2::new(tail, 4.0),
    );
    let edited = ui.put(room, edit);
    let (enter, escape) = ui.input(|input| {
        let pressed = |key| input.key_pressed(key);
        (pressed(egui::Key::Enter), pressed(egui::Key::Escape))
    });
    if enter && let Some(model) = picker.first() {
        return (edited, Some(Picked::Model(model.full.clone())));
    }
    if escape {
        if picker.query.is_empty() {
            return (edited, Some(Picked::Nothing));
        }
        picker.query.clear();
    }
    // 这两个键会让搜索框丢掉光标，还没选完就放回去
    if std::mem::take(&mut picker.focus) || enter || escape {
        edited.request_focus();
    }
    (edited, None)
}

/// 灯此刻的样子。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Glow {
    /// 有多亮（0 到 1）
    pub lit: f32,
    /// 有多暖（0 到 1），有事要用户做时是暖的
    pub warm: f32,
    /// 还在变
    pub moving: bool,
}

/// 开灯、关灯、换色都用 `time` 秒。
pub(super) fn glow(ctx: &egui::Context, id: egui::Id, mood: Mood, time: f32) -> Glow {
    let on = mood != Mood::Off;
    let lit = ctx.animate_bool_with_time(id, on, time);
    // 关灯时照关之前的颜色暗下去，不在半路变色；开灯时颜色一步到位
    let warm_id = id.with("warm");
    let before = ctx.data(|data| data.get_temp::<bool>(warm_id));
    let warm = if on {
        mood == Mood::Todo
    } else {
        before.unwrap_or(false)
    };
    ctx.data_mut(|data| data.insert_temp(warm_id, warm));
    let time = if lit < 0.25 { 0.0 } else { time };
    let warmth = ctx.animate_bool_with_time(warm_id, warm, time);
    let moving = |level: f32, goal: bool| level != f32::from(u8::from(goal));
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    Glow {
        lit: ease(lit),
        warm: ease(warmth),
        moving: moving(lit, on) || moving(warmth, warm),
    }
}

/// 预览用的假状态，`FESILENT_UI_PREVIEW_PHONE` 说是哪一种；`models:mate` 是展开名单并搜 mate，
/// `blink` 是每秒开关一次，拿来量灯的帧率。
fn preview_state() -> Option<String> {
    std::env::var("FESILENT_UI_PREVIEW_PHONE").ok()
}

/// 预览时开关画成开着还是关着。
pub(super) fn preview_enabled() -> bool {
    preview_state().is_some_and(|state| !matches!(state.as_str(), "off" | "unsupported"))
}

pub(super) fn preview_picker() -> Option<ModelPicker> {
    let state = preview_state()?;
    let query = state.strip_prefix("models")?.trim_start_matches(':');
    Some(ModelPicker {
        query: query.to_owned(),
        ..ModelPicker::open()
    })
}

fn preview_snapshot() -> Option<phone_screen::Snapshot> {
    let state = preview_state()?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let seconds = now.map_or(0, |now| now.as_secs());
    let platform = std::env::var("FESILENT_UI_PREVIEW").ok();
    let windows = !preview_platform(platform.as_deref())?;
    let phase = match state.split(':').next().unwrap_or_default() {
        "waiting" | "closed" | "opening" | "missing" | "models" => PhonePhase::Waiting,
        "blink" if seconds % 2 == 0 => PhonePhase::Waiting,
        "picking" | "entering" | "connected" | "unseen" => PhonePhase::Connected,
        "reconnecting" => PhonePhase::Reconnecting,
        "clearing" => PhonePhase::Clearing("Snug".into()),
        "conflict" | "quitting" => PhonePhase::Conflict("Snug".into()),
        "permission" => PhonePhase::NeedsPermission,
        "installing" => PhonePhase::Installing,
        "failed" => PhonePhase::Failed("手机屏组件反复退出，请到「关于与诊断」导出诊断包".into()),
        "unsupported" => PhonePhase::Unsupported,
        _ => PhonePhase::Off,
    };
    let host = match state.as_str() {
        "closed" | "opening" => HostState::Closed,
        "missing" => HostState::Missing,
        _ => HostState::Running,
    };
    // `picking:CrossDesk` 这样写是哪一家
    let picked_name = match state.split_once(':') {
        Some((_, name)) if remote(name).is_some() => name,
        _ if state == "unseen" => "CrossDesk",
        _ => "UU远程",
    };
    if windows {
        return Some(phone_screen::Snapshot {
            windows,
            settings: Some(Settings {
                device: "iPhone 17 Pro Max".into(),
                zoom: MAX_ZOOM,
                driver: !matches!(phase, PhonePhase::NeedsPermission | PhonePhase::Installing),
                ..Settings::default()
            }),
            phase,
            asked: state == "quitting",
            ..Default::default()
        });
    }
    Some(phone_screen::Snapshot {
        phase,
        settings: Some(Settings {
            device: "iPhone 17 Pro Max".into(),
            zoom: 2,
            gestures: true,
            toolbar_room: (picked_name == "UU远程").then_some(true),
            resolution: Some(phone_screen::Resolution {
                width: 540,
                stops: (540..=1080).step_by(10).map(|w| (w, w * 95 / 54)).collect(),
                sharpest: Some(660),
            }),
            ..Settings::default()
        }),
        host: Host {
            name: picked_name.to_owned(),
            state: host,
        },
        last_connected: Some(seconds.saturating_sub(10 * 3600)),
        remote: Some(picked_name.to_owned()),
        unseen: state == "unseen",
        entering: state == "entering",
        watching: state == "connected",
        asked: matches!(state.as_str(), "quitting" | "opening"),
        ..Default::default()
    })
}

impl App {
    /// 组件的管家，第一次要用时才建；预览时没有。
    fn phone(&mut self) -> Option<&PhoneScreen> {
        if self.ui_preview {
            return None;
        }
        if self.phone_screen.is_none() {
            let Some(spec) = Spec::current(self.args.log_dir.clone()) else {
                tracing::warn!(target: "mouseshare::phone", "找不到用户目录，手机屏无法启动");
                return None;
            };
            let proxy = self.proxy.clone();
            let status = Arc::clone(&self.handle.status);
            self.phone_screen = Some(PhoneScreen::new(spec, move |snapshot| {
                // 会话据此暂停、恢复穿屏；主窗口没开着也要说
                status.set_phone_remote(snapshot.occupied);
                let _ = proxy.send_event(UserEvent::PanelRepaint);
            }));
        }
        self.phone_screen.as_ref()
    }

    /// 让组件跟上设置：开着就启动，关掉就让它收尾退出。从没用过就连后台线程也不建。
    pub(super) fn sync_phone_screen(&mut self) {
        let on = self.config.lock().map(|c| c.phone_screen).unwrap_or(false);
        if !on && self.phone_screen.is_none() {
            return phone_screen::clear_leftover();
        }
        if let Some(phone) = self.phone() {
            phone.set_enabled(on);
        }
    }

    /// 手机屏此刻的状态；预览时是假的。
    pub(super) fn phone_snapshot(&self) -> phone_screen::Snapshot {
        if self.ui_preview {
            return preview_snapshot().unwrap_or_default();
        }
        if !phone_screen::supported() {
            return phone_screen::Snapshot {
                phase: PhonePhase::Unsupported,
                ..Default::default()
            };
        }
        let phone = self.phone_screen.as_ref();
        phone.map_or_else(phone_screen::Snapshot::new, PhoneScreen::snapshot)
    }

    pub(super) fn perform_phone_action(&mut self, action: PhoneAction) {
        match action {
            PhoneAction::Enable(on) => {
                let shared = self.config.lock().unwrap_or_else(|e| e.into_inner());
                let mut cfg = shared.clone();
                drop(shared);
                cfg.phone_screen = on;
                self.store_config(&cfg);
                return;
            }
            #[cfg(target_os = "macos")]
            PhoneAction::GrantPermission => return views::open_accessibility_settings(),
            _ => {}
        }
        let Some(phone) = self.phone() else { return };
        match action {
            PhoneAction::Peek => {
                if phone.snapshot().settings.is_none() {
                    phone.peek();
                }
            }
            PhoneAction::SetZoom(steps) => phone.set_zoom(steps),
            PhoneAction::SetModel(full) => phone.set_model(&full),
            PhoneAction::SetResolution(width) => phone.set_resolution(width),
            PhoneAction::SetOption(option, on) => phone.set_option(option, on),
            PhoneAction::AllowRecording => phone.allow_recording(),
            PhoneAction::ForceQuitConflict => phone.force_quit_conflict(),
            PhoneAction::OpenHost => phone.open_host(),
            PhoneAction::InstallDriver => phone.install_driver(),
            PhoneAction::RemoveDriver => phone.remove_driver(),
            PhoneAction::Enable(_) | PhoneAction::GrantPermission => {}
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::phone_screen::Snapshot;

    fn at(phase: PhonePhase) -> Snapshot {
        Snapshot {
            phase,
            settings: Some(Settings {
                device: "iPhone 17 Pro Max".into(),
                zoom: 2,
                ..Settings::default()
            }),
            host: host("UU远程", HostState::Running),
            remote: Some("UU远程".into()),
            ..Snapshot::default()
        }
    }

    fn host(name: &str, state: HostState) -> Host {
        Host {
            name: name.into(),
            state,
        }
    }

    fn said(snapshot: &Snapshot) -> (Mood, &'static str, String) {
        let status = status(snapshot);
        (status.mood, status.title, status.detail)
    }

    #[test]
    fn 每个阶段都说清楚现在怎样() {
        let on = |phase, title, detail: &str| {
            assert_eq!(said(&at(phase)), (Mood::On, title, detail.to_owned()));
        };
        on(PhonePhase::Starting, "正在打开…", "几秒就好。");
        on(
            PhonePhase::Clearing("Snug".into()),
            "稍等几秒",
            "正在关掉 Snug，它和手机屏不能一起用。",
        );
        on(
            PhonePhase::Waiting,
            "手机随时可以连",
            "在手机上打开 UU远程，点这台 Mac，会自动进到手机屏。",
        );
        on(
            PhonePhase::Reconnecting,
            "手机断开了",
            "重新连进来，会接着用刚才的手机屏。",
        );
        assert_eq!(
            said(&at(PhonePhase::Off)),
            (
                Mood::Off,
                "手机屏关着",
                "打开以后，手机连进来就有一块合身的屏幕。".into()
            )
        );
        assert_eq!(
            said(&at(PhonePhase::Unsupported)),
            (
                Mood::Off,
                "这台 Mac 用不了手机屏",
                "需要 macOS 14 或更新。".into()
            )
        );
        let failed = said(&at(PhonePhase::Failed("原因原文".into())));
        assert_eq!(failed, (Mood::Todo, "手机屏没开起来", "原因原文".into()));
    }

    #[test]
    fn 连着时分清正在用_正在进_要自己选() {
        let mut snapshot = at(PhonePhase::Connected);
        assert_eq!(
            said(&snapshot),
            (
                Mood::On,
                "手机连进来了",
                "在 UU远程 的屏幕列表里选「手机屏」。".into()
            ),
            "看的还是主屏，要告诉用户怎么选过来"
        );
        snapshot.entering = true;
        assert_eq!(said(&snapshot).2, "正在准备手机屏，几秒就好。");
        snapshot.entering = false;
        snapshot.watching = true;
        assert_eq!(
            said(&snapshot),
            (
                Mood::On,
                "手机正在使用",
                "断开后，窗口自动回到原来的位置。".into()
            )
        );
    }

    #[test]
    fn 能由用户解决的都带按钮() {
        let fix = |snapshot: &Snapshot| {
            let status = status(snapshot);
            assert_eq!(status.mood, Mood::Todo, "{:?}", snapshot.phase);
            (status.detail, status.fix)
        };
        assert_eq!(
            fix(&at(PhonePhase::Conflict("Snug".into()))),
            (
                "Snug 关不掉，它和手机屏不能一起用。".into(),
                Some(Fix::new(PhoneAction::ForceQuitConflict, "强制关闭"))
            )
        );
        assert_eq!(
            fix(&at(PhonePhase::NeedsPermission)).1,
            Some(Fix::new(PhoneAction::GrantPermission, "去授权"))
        );
        let mut waiting = at(PhonePhase::Waiting);
        waiting.host.state = HostState::Closed;
        assert_eq!(
            fix(&waiting),
            (
                "UU远程 没打开，手机可能连不上这台 Mac。".into(),
                Some(Fix::new(PhoneAction::OpenHost, "打开 UU远程"))
            )
        );
        waiting.host.state = HostState::Missing;
        assert_eq!(
            fix(&waiting),
            (
                "先在这台 Mac 上装一个：UU远程、CrossDesk、连连控、RustDesk 或 ToDesk。".into(),
                None
            ),
            "一家都没装，都列出来"
        );
        let clearing = PhonePhase::Clearing("Snug".into());
        for phase in [
            PhonePhase::Off,
            clearing,
            PhonePhase::Waiting,
            PhonePhase::Connected,
        ] {
            assert_eq!(status(&at(phase.clone())).fix, None, "{phase:?}");
        }
    }

    #[test]
    fn windows_上说装驱动_不提_mac() {
        let at = |phase| Snapshot {
            windows: true,
            ..at(phase)
        };
        for phase in [
            PhonePhase::Off,
            PhonePhase::Starting,
            PhonePhase::NeedsPermission,
            PhonePhase::Installing,
            PhonePhase::Waiting,
            PhonePhase::Failed("原因".into()),
        ] {
            let (_, title, detail) = said(&at(phase.clone()));
            for word in ["Mac", "辅助功能"] {
                assert!(!title.contains(word) && !detail.contains(word), "{phase:?}");
            }
        }
        assert_eq!(
            status(&at(PhonePhase::NeedsPermission)).fix,
            Some(Fix::new(PhoneAction::InstallDriver, "安装驱动"))
        );
        assert_eq!(status(&at(PhonePhase::Installing)).fix, None);
        let (mood, title, detail) = said(&at(PhonePhase::Waiting));
        assert_eq!((mood, title), (Mood::On, "手机屏开着"));
        assert!(detail.contains("新多出来的那块屏幕"));
    }

    #[test]
    fn 按过了就说正在办_不能再按() {
        let busy = |mut snapshot: Snapshot| {
            snapshot.asked = true;
            status(&snapshot).fix
        };
        let doing = |label: &str| {
            Some(Fix {
                label: label.into(),
                action: None,
            })
        };
        assert_eq!(
            busy(at(PhonePhase::Conflict("Snug".into()))),
            doing("正在关闭…")
        );
        let mut waiting = at(PhonePhase::Waiting);
        waiting.host.state = HostState::Closed;
        assert_eq!(busy(waiting), doing("正在打开…"));
    }

    #[test]
    fn 每家远控都说清楚怎么选到手机屏() {
        for (name, waiting, connected) in [
            (
                "UU远程",
                "在手机上打开 UU远程，点这台 Mac，会自动进到手机屏。",
                "在 UU远程 的屏幕列表里选「手机屏」。",
            ),
            (
                "CrossDesk",
                "在手机上打开 CrossDesk，点这台 Mac，再从「显示器」里选「手机屏」。",
                "在「显示器」里选「手机屏」，再把「相对鼠标」点成「绝对鼠标」。",
            ),
            (
                "连连控",
                "在手机上打开 连连控，点这台 Mac，再切到最后一个显示器。",
                "切到最后一个显示器，输入模式选「触控」。",
            ),
            (
                "RustDesk",
                "在手机上打开 RustDesk，点这台 Mac，再切到最后一个显示器。",
                "切到最后一个显示器，再点手形图标选「触屏模式」。",
            ),
            (
                "ToDesk",
                "在手机上打开 ToDesk，点这台 Mac，再从「屏幕」里选最后一个。",
                "在工具栏的「屏幕」里选最后一个。",
            ),
            (
                "没听说过的",
                "在手机上打开 没听说过的，点这台 Mac，再在屏幕列表里选「手机屏」。",
                "在 没听说过的 的屏幕列表里选「手机屏」。",
            ),
        ] {
            let mut snapshot = at(PhonePhase::Waiting);
            snapshot.host = host(name, HostState::Running);
            assert_eq!(said(&snapshot).2, waiting);
            let mut snapshot = at(PhonePhase::Connected);
            snapshot.remote = Some(name.into());
            assert_eq!(said(&snapshot).2, connected);
        }
    }

    #[test]
    fn 这次连接看不到手机屏就让重连一次() {
        let mut snapshot = at(PhonePhase::Connected);
        snapshot.remote = Some("CrossDesk".into());
        snapshot.unseen = true;
        assert_eq!(
            said(&snapshot),
            (
                Mood::On,
                "手机连进来了",
                "在手机上断开 CrossDesk，马上再连一次，就选得到手机屏了。".into()
            )
        );
    }

    /// 组件换了上游版本、多接一家时，这里会提醒补上那一家的说明
    #[test]
    fn 上游接了哪几家这里就说哪几家() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../helpers/phone-screen/upstream/Sources/Remotes");
        let mut theirs: Vec<String> = std::fs::read_dir(root)
            .unwrap()
            .filter_map(|entry| std::fs::read_dir(entry.unwrap().path().join("Logic")).ok())
            .flatten()
            .filter_map(|file| std::fs::read_to_string(file.unwrap().path()).ok())
            .filter_map(|text| {
                let (_, rest) = text.split_once("displayName: \"")?;
                Some(rest.split_once('"')?.0.to_owned())
            })
            .collect();
        let mut ours: Vec<String> = REMOTES.iter().map(|r| r.name.to_owned()).collect();
        theirs.sort();
        ours.sort();
        assert_eq!(ours, theirs);
    }

    #[test]
    fn 字号说成人话() {
        assert_eq!(zoom_text(0, false), "不放大");
        assert_eq!(zoom_text(4, false), "放大 4 级");
        assert_eq!(zoom_text(0, true), "100%");
        assert_eq!(zoom_text(MAX_ZOOM, true), "200%");
    }
}
