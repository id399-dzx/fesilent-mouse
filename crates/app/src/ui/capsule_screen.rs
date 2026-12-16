//! 胶囊「屏幕与外设」页：显示器亮度 / 对比度 / 音量 / 信号源与外设电量（从 status_capsule.rs 拆出，F-1072）。

use super::*;

/// 胶囊第二页签：屏幕亮度/对比度/音量/信号源控制 + 防休眠/息屏/物理对准 + 跨机外设电量。
pub(super) fn draw_screen_deck(
    ui: &mut egui::Ui,
    body: Rect,
    snap: &CapsuleSnapshot,
    expanded_display_id: &mut Option<String>,
    pending_input_confirm: &mut Option<(String, u16, Instant)>,
    now: Instant,
    out: &mut ExpandedOut,
) {
    let split_x = body.left() + (body.width() * 0.585).round();
    let left_rect = Rect::from_min_max(body.min, Pos2::new(split_x - 12.0, body.bottom()));
    let right_rect = Rect::from_min_max(Pos2::new(split_x + 12.0, body.top()), body.max);

    ui.painter().line_segment(
        [
            Pos2::new(split_x, body.top() + 2.0),
            Pos2::new(split_x, body.bottom() - 4.0),
        ],
        Stroke::new(1.0_f32, c_hairline()),
    );

    // ── 左栏：显示器亮度与扩展 DDC/CI 控制 ──
    ui.scope_builder(egui::UiBuilder::new().max_rect(left_rect), |ui| {
        ui.spacing_mut().item_spacing.y = 7.0;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("显示器控制")
                    .font(medium_font(14.0))
                    .color(c_primary()),
            );
            if snap.displays_loading {
                ui.label(RichText::new("读取中…").size(11.0).color(c_muted()));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{} · {}", snap.edge.label(), snap.mode.label()))
                        .size(10.8)
                        .color(c_muted()),
                );
            });
        });

        let controllable: Vec<&ms_platform::brightness::DisplayBrightness> = snap
            .displays
            .iter()
            .filter(|d| d.unsupported.is_none())
            .collect();

        egui::ScrollArea::vertical()
            .id_salt("capsule_displays_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 7.0;
                // 多屏联动总亮度滑块
                if controllable.len() >= 2 {
                    let avg = {
                        let sum: u32 = controllable
                            .iter()
                            .map(|d| u32::from(d.percent.unwrap_or(50)))
                            .sum();
                        (sum / controllable.len() as u32) as u8
                    };
                    egui::Frame::new()
                        .fill(c_glass_chip(false))
                        .stroke(Stroke::new(1.0_f32, c_hairline()))
                        .corner_radius(10)
                        .inner_margin(egui::Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("全部显示器联动")
                                        .font(medium_font(12.2))
                                        .color(c_primary()),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(format!("{avg}%"))
                                            .monospace()
                                            .size(11.5)
                                            .color(c_blue()),
                                    );
                                });
                            });
                            if let Some((val, released)) =
                                draw_glass_slider(ui, "all_displays_bri", avg, c_blue())
                            {
                                out.action = CapsuleAction::AllDisplaysBrightness {
                                    percent: val,
                                    release: released,
                                };
                            }
                        });
                }

                if snap.displays.is_empty() {
                    ui.add_space(16.0);
                    ui.label(
                        RichText::new(if snap.displays_loading {
                            "正在读取显示器…"
                        } else {
                            "未检测到可调节的显示器，点击右上角刷新重试"
                        })
                        .size(12.0)
                        .color(c_muted()),
                    );
                }

                for disp in &snap.displays {
                    let is_open = expanded_display_id.as_deref() == Some(disp.id.as_str());
                    egui::Frame::new()
                        .fill(c_glass_chip(false))
                        .stroke(Stroke::new(1.0_f32, c_hairline()))
                        .corner_radius(11)
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 5.0;
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(truncate_chars(&disp.name, 20))
                                        .font(medium_font(12.5))
                                        .color(c_primary()),
                                );
                                if disp.is_external {
                                    ui.label(RichText::new("DDC").size(10.0).color(c_muted()));
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if disp.is_external && disp.unsupported.is_none() {
                                        let label = if is_open { "收起" } else { "高级" };
                                        if dark_pill_button(ui, label, is_open) {
                                            if is_open {
                                                *expanded_display_id = None;
                                            } else {
                                                *expanded_display_id = Some(disp.id.clone());
                                            }
                                        }
                                    }
                                    if let Some(pct) = disp.percent {
                                        let prefix = if disp.estimated { "~" } else { "" };
                                        ui.label(
                                            RichText::new(format!("{prefix}{pct}%"))
                                                .monospace()
                                                .size(11.8)
                                                .color(c_primary()),
                                        );
                                    }
                                });
                            });

                            if let Some(reason) = &disp.unsupported {
                                ui.label(RichText::new(reason).size(11.0).color(c_muted()));
                            } else {
                                let cur = disp.percent.unwrap_or(50);
                                if let Some((val, released)) =
                                    draw_glass_slider(ui, ("bri", &disp.id), cur, c_blue())
                                {
                                    out.action = if released {
                                        CapsuleAction::DisplayBrightnessRelease {
                                            id: disp.id.clone(),
                                            percent: val,
                                        }
                                    } else {
                                        CapsuleAction::DisplayBrightnessDrag {
                                            id: disp.id.clone(),
                                            percent: val,
                                        }
                                    };
                                }
                                // 快捷亮度档位
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0;
                                    for (preset, tag) in
                                        [(20u8, "暗光"), (50, "办公"), (75, "清晰"), (100, "高亮")]
                                    {
                                        let active = cur.abs_diff(preset) <= 3;
                                        if dark_pill_button(ui, tag, active) {
                                            out.action = CapsuleAction::DisplayBrightnessRelease {
                                                id: disp.id.clone(),
                                                percent: preset,
                                            };
                                        }
                                    }
                                });

                                // 外接显示器高级 DDC/CI 控制：对比度、音量、输入信号源
                                if is_open && disp.is_external {
                                    ui.add_space(2.0);
                                    let con = disp.contrast.unwrap_or(50);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new("对比度").size(11.2).color(c_secondary()),
                                        );
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(format!("{con}%"))
                                                        .monospace()
                                                        .size(11.0)
                                                        .color(c_muted()),
                                                );
                                            },
                                        );
                                    });
                                    if let Some((val, released)) =
                                        draw_glass_slider(ui, ("con", &disp.id), con, ACCENT_SKY)
                                    {
                                        out.action = if released {
                                            CapsuleAction::DisplayContrast {
                                                id: disp.id.clone(),
                                                percent: val,
                                            }
                                        } else {
                                            CapsuleAction::DisplayContrastDrag {
                                                id: disp.id.clone(),
                                                percent: val,
                                            }
                                        };
                                    }

                                    let vol = disp.volume.unwrap_or(50);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new("显示器音量")
                                                .size(11.2)
                                                .color(c_secondary()),
                                        );
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(format!("{vol}%"))
                                                        .monospace()
                                                        .size(11.0)
                                                        .color(c_muted()),
                                                );
                                            },
                                        );
                                    });
                                    if let Some((val, released)) =
                                        draw_glass_slider(ui, ("vol", &disp.id), vol, ACCENT_GREEN)
                                    {
                                        out.action = if released {
                                            CapsuleAction::DisplayVolume {
                                                id: disp.id.clone(),
                                                percent: val,
                                            }
                                        } else {
                                            CapsuleAction::DisplayVolumeDrag {
                                                id: disp.id.clone(),
                                                percent: val,
                                            }
                                        };
                                    }

                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                                        ui.label(
                                            RichText::new("信号源").size(11.2).color(c_secondary()),
                                        );
                                        for &(code, label) in ms_platform::brightness::INPUT_SOURCES
                                        {
                                            let selected = disp.input_source == Some(code);
                                            let confirming =
                                                pending_input_confirm.as_ref().is_some_and(
                                                    |(id, c, _)| id == &disp.id && *c == code,
                                                );
                                            let btn_text = if confirming {
                                                format!("确认切 {label}?")
                                            } else {
                                                label.to_owned()
                                            };
                                            if dark_pill_button(
                                                ui,
                                                &btn_text,
                                                selected || confirming,
                                            ) {
                                                if confirming {
                                                    *pending_input_confirm = None;
                                                    out.action =
                                                        CapsuleAction::DisplayInputSource {
                                                            id: disp.id.clone(),
                                                            code,
                                                        };
                                                } else {
                                                    *pending_input_confirm = Some((
                                                        disp.id.clone(),
                                                        code,
                                                        now + INPUT_CONFIRM_TTL,
                                                    ));
                                                }
                                            }
                                        }
                                    });
                                }
                            }
                        });
                }
            });
    });

    // ── 右栏：屏幕快捷功能 + 跨机外设电量 ──
    ui.scope_builder(egui::UiBuilder::new().max_rect(right_rect), |ui| {
        ui.spacing_mut().item_spacing.y = 7.0;
        ui.label(
            RichText::new("屏幕工具")
                .font(medium_font(14.0))
                .color(c_primary()),
        );
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            if dark_pill_button(
                ui,
                if snap.keep_awake {
                    "保持亮屏 · 开"
                } else {
                    "保持亮屏"
                },
                snap.keep_awake,
            ) {
                out.action = CapsuleAction::ToggleKeepAwake;
            }
            if dark_pill_button(ui, "立即息屏", false) {
                out.action = CapsuleAction::SleepDisplay;
                out.collapse = true;
            }
        });

        ui.add_space(4.0);
        let sep_y = ui.cursor().min.y;
        ui.painter().line_segment(
            [
                Pos2::new(right_rect.left(), sep_y),
                Pos2::new(right_rect.right(), sep_y),
            ],
            Stroke::new(1.0_f32, c_hairline()),
        );
        ui.add_space(4.0);

        ui.horizontal(|ui| {
            if !snap.peripherals_loading && dark_pill_button(ui, "刷新电量", false) {
                out.action = CapsuleAction::RefreshBatteries;
            }
            ui.label(
                RichText::new(if let Some(name) = &snap.active_device_name {
                    format!("本机 + {}", truncate_chars(name, 12))
                } else {
                    "本机".into()
                })
                .size(11.)
                .color(c_muted()),
            );
        });
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("外设电量")
                    .font(medium_font(14.0))
                    .color(c_primary()),
            );
            if snap.peripherals_loading {
                ui.label(RichText::new("扫描中…").size(10.8).color(c_muted()));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !snap.peripherals_loading
                    && let Some(read) = snap.local_read
                {
                    let minutes = read.elapsed().as_secs() / 60;
                    ui.label(
                        RichText::new(if minutes == 0 {
                            "本机刚读取".to_string()
                        } else {
                            format!("本机 {minutes} 分钟前")
                        })
                        .size(10.5)
                        .color(c_muted()),
                    );
                }
            });
        });

        if snap.peripherals.is_empty() {
            ui.add_space(4.0);
            ui.label(
                RichText::new(if snap.peripherals_loading {
                    "正在读取无线外设电量…"
                } else {
                    "暂未检测到无线外设；连接插有无线键鼠的对端后将自动同步"
                })
                .size(11.5)
                .color(c_muted()),
            );
        } else {
            egui::ScrollArea::vertical()
                .id_salt("capsule_periph_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    for p in &snap.peripherals {
                        egui::Frame::new()
                            .fill(c_glass_chip(false))
                            .stroke(Stroke::new(1.0_f32, c_hairline()))
                            .corner_radius(9)
                            .inner_margin(egui::Margin::symmetric(9, 6))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let name_label = ui.add(
                                        egui::Label::new(
                                            RichText::new(truncate_chars(&p.name, 12))
                                                .font(medium_font(12.2))
                                                .color(c_primary()),
                                        )
                                        .truncate(),
                                    );
                                    name_label.on_hover_text(&p.name);
                                    {
                                        let source = match (p.from_peer, p.stale) {
                                            (false, false) => "本机",
                                            (true, false) => "对端",
                                            (false, true) => "本机·旧值",
                                            (true, true) => "对端·旧值",
                                        };
                                        ui.label(
                                            RichText::new(source).size(10.).color(if p.stale {
                                                c_muted()
                                            } else {
                                                c_blue()
                                            }),
                                        );
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if let Some(pct) = p.percent {
                                            draw_capsule_battery(ui, pct, false, 1.0);
                                            if p.estimated {
                                                ui.label(
                                                    RichText::new("约").size(10.0).color(c_muted()),
                                                );
                                            }
                                        } else if p.wired {
                                            ui.label(
                                                RichText::new("有线连接")
                                                    .size(11.0)
                                                    .color(c_muted()),
                                            );
                                        } else {
                                            ui.label(
                                                RichText::new("未知").size(11.).color(c_muted()),
                                            );
                                        }
                                    });
                                });
                            });
                    }
                });
        }
    });
}

/// 液态玻璃圆角进度滑块（返回 `Some((百分比, 是否松手/点击))`）。
pub(super) fn draw_glass_slider(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash,
    value: u8,
    accent: Color32,
) -> Option<(u8, bool)> {
    let desired = Vec2::new(ui.available_width().max(80.0), 18.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click_and_drag());
    let mut live_val = value.min(100);
    let mut result = None;
    if (resp.dragged() || resp.clicked())
        && let Some(pos) = resp.interact_pointer_pos()
    {
        let t = ((pos.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
        live_val = (t * 100.0).round() as u8;
        result = Some((live_val, resp.clicked()));
    }
    if resp.drag_stopped() {
        let val = resp
            .interact_pointer_pos()
            .map(|pos| {
                (((pos.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0) * 100.0).round()
                    as u8
            })
            .unwrap_or(live_val);
        live_val = val;
        result = Some((val, true));
    }

    let track = Rect::from_center_size(rect.center(), Vec2::new(rect.width(), 6.0));
    ui.painter().rect_filled(track, 3.0, c_hairline());
    let fill_w = (track.width() * (f32::from(live_val) / 100.0)).max(6.0);
    let fill = Rect::from_min_size(track.min, Vec2::new(fill_w, track.height()));
    ui.painter().rect_filled(fill, 3.0, accent);
    let knob_x = (track.left() + fill_w).clamp(track.left() + 5.0, track.right() - 5.0);
    let knob_c = Pos2::new(knob_x, track.center().y);
    ui.painter().circle_filled(knob_c, 6.5, Color32::WHITE);
    ui.painter()
        .circle_stroke(knob_c, 6.5, Stroke::new(1.1_f32, accent));
    let _ = ui.make_persistent_id(id);
    let _ = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    result
}

pub(super) fn draw_eye_icon(painter: &egui::Painter, c: Pos2, col: Color32, hidden_mode: bool) {
    let s = Stroke::new(1.3_f32, col);
    painter.line_segment(
        [Pos2::new(c.x - 5.5, c.y), Pos2::new(c.x - 2.0, c.y - 3.0)],
        s,
    );
    painter.line_segment(
        [
            Pos2::new(c.x - 2.0, c.y - 3.0),
            Pos2::new(c.x + 2.0, c.y - 3.0),
        ],
        s,
    );
    painter.line_segment(
        [Pos2::new(c.x + 2.0, c.y - 3.0), Pos2::new(c.x + 5.5, c.y)],
        s,
    );
    painter.line_segment(
        [Pos2::new(c.x - 5.5, c.y), Pos2::new(c.x - 2.0, c.y + 3.0)],
        s,
    );
    painter.line_segment(
        [
            Pos2::new(c.x - 2.0, c.y + 3.0),
            Pos2::new(c.x + 2.0, c.y + 3.0),
        ],
        s,
    );
    painter.line_segment(
        [Pos2::new(c.x + 2.0, c.y + 3.0), Pos2::new(c.x + 5.5, c.y)],
        s,
    );
    painter.circle_filled(c, 1.5, col);
    if hidden_mode {
        painter.line_segment(
            [
                Pos2::new(c.x - 4.8, c.y + 4.2),
                Pos2::new(c.x + 4.8, c.y - 4.2),
            ],
            Stroke::new(1.4_f32, col),
        );
    }
}

pub(super) fn draw_refresh_icon(painter: &egui::Painter, c: Pos2, col: Color32) {
    let s = Stroke::new(1.3_f32, col);
    let r = 4.6_f32;
    let segs = 14;
    let mut pts = Vec::with_capacity(segs + 1);
    for i in 0..=segs {
        let a = -0.5 + (i as f32 / segs as f32) * std::f32::consts::TAU * 0.78;
        pts.push(Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r));
    }
    for w in pts.windows(2) {
        painter.line_segment([w[0], w[1]], s);
    }
    if let Some(&end) = pts.first() {
        painter.line_segment([end, Pos2::new(end.x - 2.8, end.y - 0.5)], s);
        painter.line_segment([end, Pos2::new(end.x + 0.4, end.y - 3.0)], s);
    }
}
