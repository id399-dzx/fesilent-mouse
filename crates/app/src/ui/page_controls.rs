//! 使用偏好页：控制方式、跨屏手感、滚轮、快捷键与锁定、外观与胶囊、屏幕与外设、启动（从 views.rs 拆出，F-1072）。

use super::*;

impl App {
    pub(super) fn draw_controls(&mut self, ui: &mut egui::Ui, cfg: &mut Config, dirty: &mut bool) {
        // 1. 顶部双列 Bento：左「控制方式」，右「启动与后台」
        bento_row(ui, "controls_top", &[1.0, 1.0], 360.0, |ui, col| {
            if col == 0 {
                self.draw_control_mode_card(ui, cfg, dirty);
            } else {
                self.draw_startup(ui, cfg, dirty);
            }
        });

        // 2. 中部双列 Bento（允许主控时显示）：左「屏幕切换手感」，右「对端滚轮」
        if !self.is_mac_ui() || cfg.mac_control {
            ui.add_space(CARD_GAP);
            bento_row(ui, "controls_feel", &[1., 1.], 340.0, |ui, col| {
                if col == 0 {
                    self.draw_edge_feel_card(ui, cfg, dirty);
                } else {
                    self.draw_scroll_card(ui, cfg, dirty);
                }
            });
        }

        // 3. 体验双列 Bento：左「胶囊与外观」，右「屏幕与防误触」
        ui.add_space(CARD_GAP);
        bento_row(ui, "controls_experience", &[1.0, 1.0], 360.0, |ui, col| {
            if col == 0 {
                self.draw_capsule_and_theme_card(ui, cfg, dirty);
            } else {
                self.draw_screen_and_guard_card(ui, cfg, dirty);
            }
        });

        // 4. 底部整宽：纯粹的「快捷键与修饰键」
        ui.add_space(CARD_GAP);
        self.draw_shortcuts(ui, cfg, dirty);
    }

    pub(super) fn draw_control_mode_card(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &mut Config,
        dirty: &mut bool,
    ) {
        // 一个选项定方向：Mac 默认只接收（mac_control 关），「双向互控」同时打开 mac_control。
        let mac = self.is_mac_ui();
        let can_control = (!mac || cfg.mac_control) && !cfg.no_takeover;
        card(ui, "", "", |ui| {
            ui.label(medium_text("控制方式", 16.0));
            ui.add_space(2.0);
            ui.label(
                RichText::new("决定本机能否从屏幕边缘主动操控另一台电脑。")
                    .size(12.5)
                    .color(muted()),
            );
            ui.add_space(10.0);
            surface_well(ui, |ui| {
                let now = ui.ctx().input(|input| input.time);
                let reduced = self.motion.prefers_reduced_motion(now);
                if let Some(idx) = draw_segmented_pill(
                    ui,
                    &mut self.motion.control_mode_pill,
                    &["双向互控", "仅接收"],
                    Some(usize::from(!can_control)),
                    Vec2::new(86., 26.),
                    now,
                    reduced,
                ) {
                    let want_control = idx == 0;
                    if want_control != can_control {
                        if mac {
                            cfg.mac_control = want_control;
                            cfg.no_takeover = false;
                        } else {
                            cfg.no_takeover = !want_control;
                        }
                        *dirty = true;
                    }
                }
                ui.label(
                    RichText::new(if can_control {
                        "两台电脑都能从边缘跨屏操控对方。"
                    } else if mac {
                        "只接收另一台电脑的键鼠；两台 Mac 互连时会自动允许双向。"
                    } else {
                        "只接收另一台电脑的键鼠输入。"
                    })
                    .size(12.)
                    .color(muted()),
                );
            });
        });
    }

    pub(super) fn draw_edge_feel_card(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &mut Config,
        dirty: &mut bool,
    ) {
        let now = ui.ctx().input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        let presets = [
            ("轻触", 30.0, 20.0),
            ("标准", 100.0, 60.0),
            ("防误触", 180.0, 120.0),
        ];
        let selected_preset = presets
            .iter()
            .position(|(_, enter, leave)| cfg.edge_push == *enter && cfg.return_push == *leave);
        let preset_label = selected_preset
            .map(|idx| presets[idx].0)
            .unwrap_or("自定义");

        card(ui, "", "", |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 28.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(medium_text("屏幕切换手感", 16.0));
                    tag_pill(ui, preset_label, PURPLE, purple_wash());
                },
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new("先选习惯的边缘推挤手感，也可展开下方微调像素距离。")
                    .size(12.5)
                    .color(muted()),
            );
            ui.add_space(10.0);
            surface_well(ui, |ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 32.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(medium_text("预设档位", 13.5));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if let Some(clicked) = draw_segmented_pill(
                                ui,
                                &mut self.motion.preset_pill,
                                &["轻触", "标准", "防误触"],
                                selected_preset,
                                Vec2::new(56.0, 28.0),
                                now,
                                reduced_motion,
                            ) {
                                let (_, enter, leave) = presets[clicked];
                                cfg.edge_push = enter;
                                cfg.return_push = leave;
                                *dirty = true;
                            }
                        });
                    },
                );
                ui.add_space(5.0);
                ui.label(
                    RichText::new("轻触：更快跨屏 · 标准：平衡手感 · 防误触：方便点击边缘菜单")
                        .size(12.0)
                        .color(muted()),
                );
            });
            ui.add_space(8.0);
            let push_summary = format!(
                "进入 {:.0}px · 返回 {:.0}px",
                cfg.edge_push, cfg.return_push
            );
            motion::animated_collapsing_with_summary(
                ui,
                ui.id().with("advanced_edge_push"),
                "高级 · 自定义推挤距离",
                Some(&push_summary),
                false,
                None,
                reduced_motion,
                |ui| {
                    ui.add_space(4.0);
                    surface_well(ui, |ui| {
                        ui.label(
                            RichText::new("贴住边缘后继续推够此距离才切换；0 表示触边即切换。")
                                .size(12.0)
                                .color(muted()),
                        );
                        ui.add_space(8.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), 22.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.label(medium_text("进入对端", 13.0));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    tag_pill(
                                        ui,
                                        &format!("{:.0} px", cfg.edge_push),
                                        PURPLE,
                                        purple_wash(),
                                    );
                                });
                            },
                        );
                        if glass_slider(ui, "edge_push", &mut cfg.edge_push, 0.0..=300.0, Some(1.0))
                            .changed()
                        {
                            *dirty = true;
                        }
                        ui.add_space(6.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), 22.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.label(medium_text("返回本机", 13.0));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    tag_pill(
                                        ui,
                                        &format!("{:.0} px", cfg.return_push),
                                        PURPLE,
                                        purple_wash(),
                                    );
                                });
                            },
                        );
                        if glass_slider(
                            ui,
                            "return_push",
                            &mut cfg.return_push,
                            0.0..=300.0,
                            Some(1.0),
                        )
                        .changed()
                        {
                            *dirty = true;
                        }
                    });
                },
            );
            let side = Side::from_config(&cfg.side);
            ui.add_space(8.0);
            notice(
                ui,
                &format!(
                    "试一试：向{}边缘继续推鼠标进入对端，再向{}侧推回本机。",
                    side.label(),
                    side.opposite().label()
                ),
                PURPLE,
            );
        });
    }

    pub(super) fn draw_scroll_card(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &mut Config,
        dirty: &mut bool,
    ) {
        cfg.scroll_speed = config::normalize_scroll_speed(cfg.scroll_speed);
        card(ui, "", "", |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 28.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(medium_text("对端滚轮", 16.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if compact_button(ui, "恢复默认")
                            .on_hover_text("将滚轮速度、滚轮方向与边缘推挤恢复为默认值")
                            .clicked()
                        {
                            cfg.scroll_speed = 1.0;
                            cfg.invert_scroll = false;
                            cfg.edge_push = 100.0;
                            cfg.return_push = 60.0;
                            *dirty = true;
                        }
                    });
                },
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new("仅调整跨屏后的上下滚动速度，与方向设置独立。")
                    .size(12.5)
                    .color(muted()),
            );
            ui.add_space(10.0);
            surface_well(ui, |ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 24.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(medium_text("滚动倍率", 13.5));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            tag_pill(
                                ui,
                                &format!("{:.1} ×", cfg.scroll_speed),
                                PURPLE,
                                purple_wash(),
                            );
                        });
                    },
                );
                ui.add_space(6.0);
                if glass_slider(
                    ui,
                    "scroll_speed",
                    &mut cfg.scroll_speed,
                    1.0..=3.0,
                    Some(0.1),
                )
                .changed()
                {
                    cfg.scroll_speed = config::normalize_scroll_speed(cfg.scroll_speed);
                    *dirty = true;
                }
            });
            ui.add_space(8.0);
            if setting_toggle_row(
                ui,
                "反转滚轮方向",
                "对调跨屏后的上下滚动方向（自然滚动 / 传统滚轮）。",
                &mut cfg.invert_scroll,
            ) {
                *dirty = true;
            }
        });
    }

    pub(super) fn draw_shortcuts(&mut self, ui: &mut egui::Ui, cfg: &mut Config, dirty: &mut bool) {
        card(ui, "", "", |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 30.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(medium_text("快捷键与锁定", 16.0));
                    tag_pill(
                        ui,
                        if cfg.shortcuts_enabled {
                            "快捷键已开"
                        } else {
                            "快捷键已关"
                        },
                        if cfg.shortcuts_enabled {
                            GREEN
                        } else {
                            muted()
                        },
                        if cfg.shortcuts_enabled {
                            GREEN.gamma_multiply(0.10)
                        } else {
                            track()
                        },
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if toggle_switch(ui, &mut cfg.shortcuts_enabled).changed() {
                            *dirty = true;
                        }
                    });
                },
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new(
                    "连接期间随时可用；临时锁定会释放对端按键并阻止自动跨屏，适合全屏场景。",
                )
                .size(12.5)
                .color(muted()),
            );
            ui.add_space(10.0);
            ui.add_enabled_ui(cfg.shortcuts_enabled, |ui| {
                if ui.available_width() >= 600.0 {
                    let gap = 10.0;
                    let half = (ui.available_width() - gap) * 0.5;
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        ui.vertical(|ui| {
                            ui.set_width(half);
                            *dirty |=
                                shortcut_editor(ui, "切换 / 返回本机", &mut cfg.switch_shortcut);
                        });
                        ui.vertical(|ui| {
                            ui.set_width(half);
                            *dirty |=
                                shortcut_editor(ui, "锁在本机 / 解锁", &mut cfg.lock_shortcut);
                        });
                    });
                } else {
                    *dirty |= shortcut_editor(ui, "切换 / 返回本机", &mut cfg.switch_shortcut);
                    ui.add_space(8.0);
                    *dirty |= shortcut_editor(ui, "锁在本机 / 解锁", &mut cfg.lock_shortcut);
                }
                ui.add_space(8.0);
                *dirty |= shortcut_editor(ui, "展开 / 收起顶部快捷胶囊", &mut cfg.capsule_shortcut);
            });
            if cfg.switch_shortcut == cfg.lock_shortcut
                || cfg.capsule_shortcut == cfg.switch_shortcut
                || cfg.capsule_shortcut == cfg.lock_shortcut
            {
                ui.add_space(8.0);
                notice(
                    ui,
                    "三个快捷键需要使用不同的组合键，冲突项保存时将恢复默认。",
                    AMBER,
                );
            }
            ui.add_space(10.0);
            if setting_toggle_row(
                ui,
                "按功能交换 Ctrl / Command",
                "跨系统时生效：Windows Ctrl+C 与 Mac ⌘C 按功能对应（需两端键盘布局一致）；两端系统相同时自动不交换。",
                &mut cfg.swap_modifiers,
            ) {
                *dirty = true;
            }
            if cfg!(target_os = "macos") {
                ui.add_space(10.0);
                if setting_toggle_row(
                    ui,
                    "平滑滚动",
                    "在接收端生效：Windows 滚轮每一格在 Mac 上连贯滑过，滚动距离不变。",
                    &mut cfg.smooth_scroll,
                ) {
                    *dirty = true;
                }
            }
            ui.add_space(14.0);
            ui.label(medium_text("自动锁在本机", 14.0));
            ui.add_space(8.0);
            self.draw_auto_lock(ui, cfg, dirty);
        });
    }

    /// 操控页独立 Bento 卡：液态玻璃状态胶囊 + 浅色/深色外观主题。
    pub(super) fn draw_capsule_and_theme_card(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &mut Config,
        dirty: &mut bool,
    ) {
        let now = ui.ctx().input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        let peer_side = Side::from_config(&cfg.side);
        let same_edge = matches!(
            (cfg.capsule_edge, peer_side),
            (config::CapsuleEdge::Top, Side::Top) | (config::CapsuleEdge::Bottom, Side::Bottom)
        );
        card(ui, "", "", |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 28.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(medium_text("外观与胶囊", 16.0));
                    tag_pill(
                        ui,
                        cfg.capsule_mode.label(),
                        if cfg.capsule_mode == config::CapsuleMode::Off {
                            muted()
                        } else {
                            purple()
                        },
                        if cfg.capsule_mode == config::CapsuleMode::Off {
                            track()
                        } else {
                            purple_wash()
                        },
                    );
                    if cfg.capsule_mode != config::CapsuleMode::Off
                        && ((cfg.capsule_anchor_x - 0.5).abs() > 0.02
                            || cfg.capsule_monitor.is_some())
                    {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if compact_button(ui, "胶囊回到居中").clicked() {
                                cfg.capsule_anchor_x = 0.5;
                                cfg.capsule_monitor = None;
                                *dirty = true;
                            }
                        });
                    }
                },
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new("直接拖动胶囊即可换到屏幕顶部或底部；左键点托盘图标打开快控。")
                    .size(12.0)
                    .color(muted()),
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("外观主题")
                        .font(medium_font(13.0))
                        .color(ink()),
                );
                ui.add_space(8.0);
                let theme_labels: Vec<&str> =
                    config::ThemeMode::ALL.iter().map(|m| m.label()).collect();
                let theme_idx = config::ThemeMode::ALL
                    .iter()
                    .position(|m| *m == cfg.theme_mode);
                if let Some(chosen) = draw_segmented_pill(
                    ui,
                    &mut self.motion.theme_mode_pill,
                    &theme_labels,
                    theme_idx,
                    Vec2::new(74.0, 26.0),
                    now,
                    reduced_motion,
                ) && let Some(&next_theme) = config::ThemeMode::ALL.get(chosen)
                    && next_theme != cfg.theme_mode
                {
                    cfg.theme_mode = next_theme;
                    *dirty = true;
                }
            });
            ui.add_space(10.0);
            ui.label(
                RichText::new("胶囊显示模式")
                    .font(medium_font(13.0))
                    .color(ink()),
            );
            ui.add_space(5.0);
            let mode_labels: Vec<&str> =
                config::CapsuleMode::ALL.iter().map(|m| m.label()).collect();
            let mode_idx = config::CapsuleMode::ALL
                .iter()
                .position(|m| *m == cfg.capsule_mode);
            if let Some(chosen) = draw_segmented_pill(
                ui,
                &mut self.motion.capsule_mode_pill,
                &mode_labels,
                mode_idx,
                Vec2::new(72.0, 28.0),
                now,
                reduced_motion,
            ) && let Some(&next_mode) = config::CapsuleMode::ALL.get(chosen)
                && next_mode != cfg.capsule_mode
            {
                cfg.capsule_mode = next_mode;
                *dirty = true;
            }
            if cfg.capsule_mode == config::CapsuleMode::EdgePeek && same_edge {
                ui.add_space(8.0);
                surface_well(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("与跨屏方向同边：已收窄触发区并需停留 140ms 才唤出。")
                                .size(11.8)
                                .color(AMBER),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if compact_button(ui, "换到对侧").clicked() {
                                cfg.capsule_edge = match cfg.capsule_edge {
                                    config::CapsuleEdge::Top => config::CapsuleEdge::Bottom,
                                    config::CapsuleEdge::Bottom => config::CapsuleEdge::Top,
                                };
                                *dirty = true;
                            }
                        });
                    });
                });
            }
            ui.add_space(10.0);
            self.draw_crossing_feedback(ui, cfg, dirty);
        });
    }

    /// 操控页独立 Bento 卡：屏幕快控入口、防休眠、穿越视觉反馈与全屏/应用自动防误触。
    /// 详细的亮度/对比度/音量/信号源滑条与外设电量统一收归液态玻璃胶囊「屏幕与外设」页签。
    pub(super) fn draw_screen_and_guard_card(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &mut Config,
        dirty: &mut bool,
    ) {
        self.ensure_brightness_service();
        let display_count = self
            .brightness
            .as_ref()
            .map(|s| s.snapshot().displays.len())
            .unwrap_or(0);
        let peripheral_count = self
            .merged_peripherals(cfg.devices.active_target.as_deref())
            .len();
        let summary_tag = match (display_count, peripheral_count) {
            (0, 0) => "胶囊统一控制".to_owned(),
            (d, 0) => format!("{d} 块屏"),
            (0, p) => format!("{p} 件外设"),
            (d, p) => format!("{d} 块屏 · {p} 件外设"),
        };

        card(ui, "", "", |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 28.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(medium_text("屏幕与外设", 16.0));
                    tag_pill(ui, &summary_tag, purple(), purple_wash());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if compact_button(ui, "打开面板").clicked() {
                            let _ = self.proxy.send_event(UserEvent::OpenCapsuleScreen);
                        }
                        if compact_button(ui, "立即息屏").clicked() && !self.ui_preview {
                            crate::brightness::sleep_display();
                        }
                    });
                },
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new("亮度、对比度、音量、信号源与外设电量在胶囊面板里调。")
                    .size(12.0)
                    .color(muted()),
            );
            ui.add_space(8.0);
            if setting_toggle_row(
                ui,
                "保持本机屏幕常亮（防休眠）",
                "跨屏办公、看文档或演示时阻止系统自动黑屏与休眠。",
                &mut cfg.keep_awake,
            ) {
                if !self.ui_preview {
                    let _ = crate::brightness::set_keep_awake(cfg.keep_awake);
                }
                *dirty = true;
            }
        });
    }

    /// 跨屏时的视觉反馈（放在外观卡里）。
    pub(super) fn draw_crossing_feedback(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &mut Config,
        dirty: &mut bool,
    ) {
        if setting_toggle_row(
            ui,
            "穿越落点提示",
            "鼠标穿过屏幕边界时，在落点播放液态突破动画并短暂圈出光标。",
            &mut cfg.crossing_effect,
        ) {
            *dirty = true;
        }
        ui.add_space(8.0);
        if setting_toggle_row(
            ui,
            "边缘推挤蓄力光弧",
            "贴边继续推挤期间，在屏幕边缘显示随推力拱起的液态玻璃光弧。",
            &mut cfg.edge_tension_effect,
        ) {
            *dirty = true;
        }
    }

    /// 自动锁在本机的规则（放在快捷键与锁定卡里）。
    pub(super) fn draw_auto_lock(&mut self, ui: &mut egui::Ui, cfg: &mut Config, dirty: &mut bool) {
        if setting_toggle_row(
            ui,
            "全屏独占应用自动锁在本机",
            "全屏游戏、全屏视频或演示在前台时自动阻止边缘穿越，离开后恢复。",
            &mut cfg.auto_lock_fullscreen,
        ) {
            *dirty = true;
        }
        ui.add_space(8.0);
        ui.label(
            RichText::new("按前台应用名自动锁定（逗号分隔，如 Parsec, Valorant）")
                .size(12.0)
                .color(muted()),
        );
        ui.add_space(4.0);
        let resp = ui.add_sized(
            Vec2::new(ui.available_width(), 30.0),
            egui::TextEdit::singleline(&mut self.auto_lock_apps_draft)
                .hint_text("留空表示仅按全屏规则；不区分大小写子串匹配")
                .margin(egui::Margin::symmetric(10, 6)),
        );
        if resp.changed() {
            cfg.auto_lock_apps = self
                .auto_lock_apps_draft
                .split([',', '，', ';', '；'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            *dirty = true;
        }
    }

    pub(super) fn draw_startup(&mut self, ui: &mut egui::Ui, cfg: &mut Config, dirty: &mut bool) {
        card(ui, "", "", |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 28.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(medium_text("启动与后台", 16.0));
                    tag_pill(
                        ui,
                        if self.autostart_on {
                            "开机自启已开"
                        } else {
                            "手动启动"
                        },
                        if self.autostart_on { GREEN } else { muted() },
                        if self.autostart_on {
                            GREEN.gamma_multiply(0.10)
                        } else {
                            track()
                        },
                    );
                },
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new("关闭窗口后继续驻留托盘运行，可随时从菜单栏暂停或退出。")
                    .size(12.5)
                    .color(muted()),
            );
            ui.add_space(10.0);
            if setting_toggle_row(
                ui,
                "打开软件时自动连接设备",
                "启动后主动检索同局域网已配对设备并恢复连接。",
                &mut cfg.auto_start,
            ) {
                *dirty = true;
            }
            ui.add_space(8.0);
            if setting_toggle_row(
                ui,
                "登录电脑后自动启动 Fesilent Mouse",
                "开机进入桌面后静默启动，无需每次手动打开。",
                &mut self.autostart_on,
            ) {
                if self.ui_preview {
                    self.settings_notice = Some((
                        "预览模式：未更改系统启动项".into(),
                        std::time::Instant::now(),
                    ));
                } else if let Some(mut autostart) = platform_autostart() {
                    if let Err(error) = autostart.set_enabled(self.autostart_on) {
                        self.autostart_on = !self.autostart_on;
                        self.form_error = Some(format!("无法更改开机启动：{error}"));
                    } else if self.autostart_on {
                        AUTOSTART_BLOCKED.store(false, Ordering::Relaxed);
                    }
                } else {
                    self.autostart_on = false;
                    self.form_error = Some("当前系统未提供开机启动设置。".into());
                }
            }
            if !self.autostart_on && AUTOSTART_BLOCKED.load(Ordering::Relaxed) {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "开机自启被 Windows「启动应用」禁用了（任务管理器或安全软件可能会这样做）。打开上面的开关即可恢复。",
                    )
                    .size(12.5)
                    .color(AMBER),
                );
            }
        });
    }
}

pub(super) fn shortcut_editor(
    ui: &mut egui::Ui,
    label: &str,
    shortcut: &mut crate::config::ShortcutConfig,
) -> bool {
    let before = *shortcut;
    surface_well(ui, |ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 24.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.label(medium_text(label, 13.5));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    tag_pill(ui, &shortcut.label(), PURPLE, purple_wash());
                });
            },
        );
        ui.add_space(6.0);
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 30.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let mut modifiers =
                    match (shortcut.ctrl, shortcut.alt, shortcut.shift, shortcut.meta) {
                        (true, true, false, false) => 0,
                        (true, false, true, false) => 1,
                        (false, true, true, false) => 2,
                        (true, false, false, true) => 3,
                        _ => 0,
                    };
                let labels = ["Ctrl + Alt", "Ctrl + Shift", "Alt + Shift", "Ctrl + Win/⌘"];
                egui::ComboBox::from_id_salt((label, "modifiers"))
                    .width(126.0)
                    .selected_text(labels[modifiers])
                    .show_ui(ui, |ui| {
                        for (index, text) in labels.iter().enumerate() {
                            ui.selectable_value(&mut modifiers, index, *text);
                        }
                    });
                (shortcut.ctrl, shortcut.alt, shortcut.shift, shortcut.meta) = match modifiers {
                    1 => (true, false, true, false),
                    2 => (false, true, true, false),
                    3 => (true, false, false, true),
                    _ => (true, true, false, false),
                };
                ui.label(RichText::new("+").size(13.0).color(muted()));
                egui::ComboBox::from_id_salt((label, "key"))
                    .width(74.0)
                    .selected_text(shortcut.label().rsplit(" + ").next().unwrap_or("空格"))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut shortcut.key, 0x2C, "空格");
                        for index in 0..26 {
                            ui.selectable_value(
                                &mut shortcut.key,
                                4 + index,
                                char::from(b'A' + index as u8).to_string(),
                            );
                        }
                        for index in 1..=12 {
                            ui.selectable_value(
                                &mut shortcut.key,
                                0x39 + index,
                                format!("F{index}"),
                            );
                        }
                    });
            },
        );
    });
    *shortcut != before
}
