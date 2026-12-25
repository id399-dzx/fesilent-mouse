//! 使用偏好里的「手机屏」卡片（F-1095，仅 macOS）：开关、此刻的状态，以及该由用户做的下一步。

use super::*;
use crate::phone_screen::{self, Phase, PhoneScreen, Snapshot, Spec};

/// 该由用户做的下一步，画成状态行右边的按钮。
#[derive(Debug, Clone, PartialEq, Eq)]
enum Action {
    QuitConflict,
    GrantPermission,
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
    let with_device = |text: &str| match &snapshot.device {
        Some(device) => format!("{text} · {device}"),
        None => text.to_owned(),
    };
    Some(match &snapshot.phase {
        Phase::Off => return None,
        Phase::Unsupported => line(muted(), "需要 macOS 14 或更新".into()),
        Phase::Starting => line(muted(), "正在启动…".into()),
        Phase::Waiting => line(muted(), with_device("等待手机连入")),
        Phase::Connected if snapshot.watching => line(GREEN, with_device("手机正在使用")),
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

/// 预览用的假状态（`FESILENT_UI_PREVIEW_PHONE=waiting` 等）。
fn preview_snapshot() -> Option<Snapshot> {
    let phase = match std::env::var("FESILENT_UI_PREVIEW_PHONE").ok()?.as_str() {
        "waiting" => Phase::Waiting,
        "picking" | "connected" => Phase::Connected,
        "reconnecting" => Phase::Reconnecting,
        "conflict" => Phase::Conflict("Snug".into()),
        "permission" => Phase::NeedsPermission,
        "failed" => Phase::Failed("手机屏组件反复退出，请到「关于与诊断」导出诊断包".into()),
        "unsupported" => Phase::Unsupported,
        _ => Phase::Off,
    };
    Some(Snapshot {
        phase,
        device: Some("iPhone 17 Pro Max".into()),
        remote: Some("UU远程".into()),
        watching: std::env::var("FESILENT_UI_PREVIEW_PHONE").as_deref() == Ok("connected"),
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
            self.phone_screen = Some(PhoneScreen::new(spec, move || {
                let _ = proxy.send_event(UserEvent::PanelRepaint);
            }));
        }
        if let Some(phone) = &self.phone_screen {
            phone.set_enabled(on);
        }
    }

    pub(super) fn draw_phone_screen_card(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &mut Config,
        dirty: &mut bool,
    ) {
        let preview = self.ui_preview.then(preview_snapshot).flatten();
        let snapshot = match (&preview, &self.phone_screen) {
            (Some(preview), _) => preview.clone(),
            _ if !phone_screen::supported() => Snapshot {
                phase: Phase::Unsupported,
                ..Snapshot::default()
            },
            (None, Some(phone)) => phone.snapshot(),
            (None, None) => Snapshot::default(),
        };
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
            if let Some(line) = status_line(&snapshot) {
                ui.add_space(8.0);
                if let Some(action) = draw_status_line(ui, &line) {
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
            Action::QuitConflict => {
                if let Some(phone) = &self.phone_screen {
                    phone.quit_conflict();
                }
            }
            Action::GrantPermission => page_workspace::open_accessibility_settings(),
        }
    }
}

/// 画状态行，返回用户点了的按钮。
fn draw_status_line(ui: &mut egui::Ui, line: &StatusLine) -> Option<Action> {
    let mut clicked = None;
    surface_well(ui, |ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 26.0),
            Layout::right_to_left(Align::Center),
            |ui| {
                if let Some((action, label)) = &line.action
                    && compact_button(ui, label).clicked()
                {
                    clicked = Some(action.clone());
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let (dot, _) = ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot.center(), 3.8, line.dot);
                    let text = RichText::new(&line.text).size(12.5).color(ink());
                    ui.add(egui::Label::new(text).wrap());
                });
            },
        );
    });
    clicked
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn at(phase: Phase, watching: bool) -> Option<StatusLine> {
        status_line(&Snapshot {
            phase,
            device: Some("iPhone 17 Pro Max".into()),
            remote: Some("UU远程".into()),
            watching,
        })
    }

    #[test]
    fn 每个阶段都说清楚现在怎样和下一步做什么() {
        assert_eq!(at(Phase::Off, false), None);
        let text = |phase, watching| at(phase, watching).unwrap().text;
        assert_eq!(
            text(Phase::Waiting, false),
            "等待手机连入 · iPhone 17 Pro Max"
        );
        assert_eq!(
            text(Phase::Connected, false),
            "手机已连入，在 UU远程 的屏幕列表里选「手机屏」",
            "连入了但看的还是主屏，要告诉用户怎么选过来"
        );
        assert_eq!(
            text(Phase::Connected, true),
            "手机正在使用 · iPhone 17 Pro Max"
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
}
