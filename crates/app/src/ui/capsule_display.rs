//! 胶囊「屏幕与外设」页的显示设置区（用户要求，2026-12-16）：分辨率、刷新率、方向、HDR，
//! 以及切换后的「保留 / 恢复」确认条。能调什么由平台决定，不能调的给出去系统设置的入口。

use super::*;
use crate::display_settings::{Change, DisplayState};

/// 切换后的确认条：放在左栏最上面，倒计时结束由后台自动恢复。
pub(super) fn draw_pending_banner(ui: &mut egui::Ui, state: &DisplayState, out: &mut ExpandedOut) {
    let Some(pending) = &state.pending else {
        if let Some(notice) = &state.notice {
            ui.label(RichText::new(notice).size(11.5).color(c_muted()));
        }
        return;
    };
    let left = pending
        .deadline
        .saturating_duration_since(Instant::now())
        .as_secs()
        + 1;
    egui::Frame::new()
        .fill(rgba(79, 70, 229, 36))
        .stroke(Stroke::new(1.0_f32, rgba(79, 70, 229, 120)))
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{} 已切换到 {}", pending.name, pending.label))
                        .size(12.0)
                        .color(c_primary()),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if dark_pill_button(ui, "恢复", false) {
                        out.action = CapsuleAction::DisplayRevert;
                    }
                    if dark_pill_button(ui, &format!("保留（{left}）"), true) {
                        out.action = CapsuleAction::DisplayKeep;
                    }
                });
            });
        });
    ui.ctx().request_repaint_after(Duration::from_millis(250));
}

/// 每块显示器一组：分辨率、刷新率，Windows 再加方向与 HDR。
pub(super) fn draw_display_modes(ui: &mut egui::Ui, state: &DisplayState, out: &mut ExpandedOut) {
    // 下拉框跟胶囊的玻璃配色走（默认是 egui 的浅灰框，深色胶囊上很突兀）。
    {
        let widgets = &mut ui.visuals_mut().widgets;
        for w in [
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
            &mut widgets.open,
        ] {
            w.weak_bg_fill = c_glass_chip(false);
            w.bg_fill = c_glass_chip(false);
            w.bg_stroke = Stroke::new(1.0_f32, c_hairline());
            w.fg_stroke = Stroke::new(1.0_f32, c_primary());
            w.corner_radius = 8.into();
        }
        ui.visuals_mut().selection.bg_fill = rgba(79, 70, 229, 60);
        ui.visuals_mut().selection.stroke = Stroke::new(1.0_f32, c_primary());
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("显示设置")
                .font(medium_font(13.0))
                .color(c_primary()),
        );
        ui.label(
            RichText::new("切换后 15 秒内不确认会自动恢复")
                .size(10.5)
                .color(c_muted()),
        );
    });
    if state.unsupported {
        ui.label(RichText::new("本平台暂不支持").size(11.5).color(c_muted()));
        return;
    }
    if !state.loaded {
        ui.label(RichText::new("正在读取…").size(11.5).color(c_muted()));
        return;
    }
    let busy = state.pending.is_some();
    for display in &state.displays {
        egui::Frame::new()
            .fill(c_glass_chip(false))
            .stroke(Stroke::new(1.0_f32, c_hairline()))
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(&display.name)
                        .font(medium_font(12.5))
                        .color(c_primary()),
                );
                ui.add_enabled_ui(!busy, |ui| {
                    // 分辨率：选一个尺寸后用该尺寸下最高的刷新率。
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("分辨率").size(11.5).color(c_secondary()));
                        egui::ComboBox::from_id_salt(("display_size", &display.id))
                            .width(150.0)
                            .height(220.0)
                            .selected_text(display.current.size_label())
                            .show_ui(ui, |ui| {
                                for size in display.sizes() {
                                    let selected = size.same_size(&display.current);
                                    if ui.selectable_label(selected, size.size_label()).clicked()
                                        && !selected
                                        && let Some(best) =
                                            display.refreshes_for(&size).first().copied()
                                    {
                                        out.action = CapsuleAction::DisplayChange {
                                            id: display.id.clone(),
                                            change: Change::Mode(best),
                                        };
                                    }
                                }
                            });
                    });
                    let rates = display.refreshes_for(&display.current);
                    if rates.len() > 1 {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("刷新率").size(11.5).color(c_secondary()));
                            for rate in rates {
                                let selected =
                                    (rate.refresh_hz - display.current.refresh_hz).abs() < 0.05;
                                if dark_pill_button(ui, &rate.refresh_label(), selected)
                                    && !selected
                                {
                                    out.action = CapsuleAction::DisplayChange {
                                        id: display.id.clone(),
                                        change: Change::Mode(rate),
                                    };
                                }
                            }
                        });
                    }
                    if let Some(current) = display.rotation {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("方向").size(11.5).color(c_secondary()));
                            for rotation in ms_platform::display_modes::Rotation::ALL {
                                let selected = rotation == current;
                                if dark_pill_button(ui, rotation.label(), selected) && !selected {
                                    out.action = CapsuleAction::DisplayChange {
                                        id: display.id.clone(),
                                        change: Change::Rotation(rotation),
                                    };
                                }
                            }
                        });
                    }
                    if let Some(on) = display.hdr {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("HDR").size(11.5).color(c_secondary()));
                            if dark_pill_button(ui, "开", on) && !on {
                                out.action = CapsuleAction::DisplayChange {
                                    id: display.id.clone(),
                                    change: Change::Hdr(true),
                                };
                            }
                            if dark_pill_button(ui, "关", !on) && on {
                                out.action = CapsuleAction::DisplayChange {
                                    id: display.id.clone(),
                                    change: Change::Hdr(false),
                                };
                            }
                        });
                    }
                });
            });
    }
    if cfg!(target_os = "macos") {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("HDR、旋转与夜览 macOS 没有开放接口")
                    .size(10.5)
                    .color(c_muted()),
            );
            if dark_pill_button(ui, "打开系统显示设置", false) {
                out.action = CapsuleAction::OpenSystemDisplays;
            }
        });
    }
}
