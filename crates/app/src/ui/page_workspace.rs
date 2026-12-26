//! 工作空间页：连接状态栏、空间排列、对齐卡片、设备目录与高级连接（从 views.rs 拆出，F-1072）。

use super::*;

/// 连着时，状态条说清此刻是谁在用键鼠；锁着就说为什么锁着。
fn control_text(status: &ConnStatus) -> String {
    if status.local_locked() {
        return status
            .auto_lock_cause()
            .map_or("已临时锁在本机".into(), |cause| cause.text().into());
    }
    match status.control_state() {
        ControlState::Remote => "正在控制另一台电脑",
        ControlState::Controlled => "另一台电脑正在控制这台",
        ControlState::Local => "当前使用本机键鼠",
    }
    .into()
}

impl App {
    pub(super) fn apply_connection(&mut self, cfg: &mut Config, restart: bool) -> bool {
        if transfers::center().has_active() {
            self.form_error = Some("请先完成或取消文件传输，再更改连接。".into());
            return false;
        }
        let address = if !self.can_initiate_here(cfg) {
            // Mac 固定等待接入，不再暴露容易造成两端主动拨号的地址表单。
            None
        } else if self.manual_connection {
            match config::normalize_peer_address(&self.peer_ip) {
                Ok(Some(address)) => Some(address),
                Ok(None) => {
                    self.form_error = Some("请输入另一台电脑的 IP，或选择自动发现。".into());
                    return false;
                }
                Err(error) => {
                    self.form_error = Some(error);
                    return false;
                }
            }
        } else {
            None
        };
        cfg.connect = address;
        if let Some(target) = &cfg.devices.active_target
            && let Some(record) = cfg
                .devices
                .records
                .iter_mut()
                .find(|record| &record.fingerprint == target)
        {
            record.address = cfg.connect.clone();
        }
        if !self.store_config(cfg) {
            return false;
        }
        if let Some(address) = &cfg.connect {
            self.peer_ip = address.clone();
        }
        self.form_error = None;
        self.handle.status.clear_error();
        if restart && self.handle.is_running() {
            self.handle.stop();
        }
        self.handle.start();
        self.connection_notice = Some(
            if !self.can_initiate_here(cfg) {
                "正在等待已配对的电脑连接。"
            } else {
                "连接设置已应用。"
            }
            .into(),
        );
        true
    }

    pub(super) fn draw_connection_status(&mut self, ui: &mut egui::Ui, cfg: &mut Config) {
        let running = self.handle.is_running();
        let phase = self.handle.status.phase();
        let permission = daemon::input_permission_granted();
        let needs_permission = self.is_mac_ui() && !permission && !self.ui_preview;
        let ready_to_retry =
            permission_ready_to_retry(self.is_mac_ui(), permission, running, phase);
        let (title, detail, color) = if needs_permission {
            (
                "需要辅助功能权限".to_owned(),
                "在这台 Mac 上允许 Fesilent Mouse 控制键盘与鼠标。".to_owned(),
                AMBER,
            )
        } else if ready_to_retry {
            (
                "辅助功能授权已就绪".to_owned(),
                "点击重新连接，恢复键鼠共享。".to_owned(),
                GREEN,
            )
        } else if self.handle.status.connected() && running {
            let control = control_text(&self.handle.status);
            let quality = String::new();
            (
                "设备已连接".to_owned(),
                format!(
                    "{}{control}{quality}",
                    cfg.devices
                        .active()
                        .map(|d| format!("{} · ", d.name))
                        .unwrap_or_default()
                ),
                GREEN,
            )
        } else {
            let (title, detail, color) = match phase {
                ConnectionPhase::Discovering => (
                    "正在搜索设备",
                    "请确认两台电脑连接同一局域网，且另一台已打开 Fesilent Mouse 并启用互控。",
                    PURPLE,
                ),
                ConnectionPhase::Listening => (
                    "等待另一台电脑连接",
                    "在另一台电脑上打开 Fesilent Mouse 并启用互控，会自动连接这台电脑。",
                    PURPLE,
                ),
                ConnectionPhase::Connecting => {
                    ("正在连接设备", "正在与另一台电脑建立加密连接。", PURPLE)
                }
                ConnectionPhase::Pairing => (
                    "请确认配对码",
                    "核对两台电脑上的六位配对码，确认是你要连接的设备。",
                    AMBER,
                ),
                ConnectionPhase::Reconnecting => (
                    "连接中断，正在重连",
                    "确认另一台电脑上的 Fesilent Mouse 仍在运行，或展开连接管理检查地址。",
                    AMBER,
                ),
                ConnectionPhase::PermissionRequired => (
                    "需要辅助功能权限",
                    "请在 Mac 的系统设置中完成授权后重试。",
                    AMBER,
                ),
                ConnectionPhase::Failed => (
                    "暂时无法连接",
                    "检查下面的提示，处理后点击重新连接。",
                    ERROR,
                ),
                _ if running => ("正在准备连接", "正在准备设备与网络服务。", PURPLE),
                _ => (
                    { "连接已暂停" },
                    "准备好后连接设备，即可开始共享键鼠与剪贴板。",
                    muted(),
                ),
            };
            (title.to_owned(), detail.to_owned(), color)
        };
        let detail = if phase == ConnectionPhase::Reconnecting {
            self.handle
                .status
                .retry_seconds()
                .map(|seconds| format!("{detail} · {seconds} 秒后重试"))
                .unwrap_or(detail)
        } else {
            detail
        };
        let now = ui.ctx().input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        let pulsing = running
            && !self.handle.status.connected()
            && matches!(
                phase,
                ConnectionPhase::Discovering
                    | ConnectionPhase::Listening
                    | ConnectionPhase::Connecting
                    | ConnectionPhase::Reconnecting
            );
        let status_frame = self
            .motion
            .status
            .update(&title, color, pulsing, now, reduced_motion);
        if status_frame.animating {
            ui.ctx().request_repaint();
        }
        let card_top = ui.cursor().min;
        card(ui, "", "", |ui| {
            let summary = |ui: &mut egui::Ui| {
                ui.scope(|ui| {
                    if status_frame.text_alpha < 0.999 {
                        ui.multiply_opacity(status_frame.text_alpha);
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let (dot, _) =
                            ui.allocate_exact_size(Vec2::splat(14.0), egui::Sense::hover());
                        if let Some(radius) = status_frame.pulse_radius {
                            ui.painter().circle_filled(
                                dot.center(),
                                radius,
                                status_frame
                                    .dot_color
                                    .gamma_multiply(status_frame.pulse_alpha),
                            );
                        }
                        ui.painter()
                            .circle_filled(dot.center(), 4.2, status_frame.dot_color);
                        ui.label(medium_text(&title, 16.0));
                    });
                    ui.add_space(2.0);
                    {
                        ui.add(
                            egui::Label::new(RichText::new(&detail).size(12.5).color(muted()))
                                .truncate(),
                        )
                        .on_hover_text(&detail);
                    }
                });
            };
            let compact = running && self.handle.status.connected() && ui.available_width() >= 522.;
            if !compact {
                summary(ui);
            }
            if self.handle.status.pending_pairing().is_none() {
                self.motion
                    .pairing_modal
                    .set_anchor(card_top + Vec2::new(ui.available_width() * 0.5, 48.0));
            }

            if let Some(message) = &self.connection_notice {
                ui.add_space(4.0);
                ui.label(RichText::new(message).small().color(GREEN));
            }
            let mut actions = |ui: &mut egui::Ui| {
                ui.horizontal_wrapped(|ui| {
                    if phase == ConnectionPhase::Reconnecting
                        && !transfers::center().has_active()
                        && secondary_button(ui, "立即重试").clicked()
                    {
                        self.apply_connection(cfg, true);
                    }
                    if needs_permission {
                        if primary_button(ui, "打开系统设置并授权").clicked() {
                            daemon::open_input_permission_settings();
                        }
                    } else {
                        let label = if running {
                            if self.handle.status.connected() {
                                "暂停连接"
                            } else {
                                if phase == ConnectionPhase::Reconnecting {
                                    "停止重试"
                                } else {
                                    "取消连接"
                                }
                            }
                        } else if ready_to_retry || self.handle.status.last_error().is_some() {
                            "重新连接"
                        } else if self.is_mac_ui() {
                            "等待另一台电脑连接"
                        } else {
                            "连接设备"
                        };
                        let enabled = running || !transfers::center().has_active();
                        if ui
                            .add_enabled_ui(enabled, |ui| {
                                if running {
                                    secondary_button(ui, label)
                                } else {
                                    success_button(ui, label)
                                }
                            })
                            .inner
                            .clicked()
                        {
                            if running {
                                self.handle.stop();
                            } else {
                                self.apply_connection(cfg, false);
                            }
                        }
                    }
                    if self.handle.status.connected()
                        && secondary_button(
                            ui,
                            if self.handle.status.local_locked() {
                                "解除临时锁定"
                            } else {
                                "暂时锁在本机"
                            },
                        )
                        .clicked()
                    {
                        self.handle
                            .status
                            .request_local_lock(!self.handle.status.local_locked());
                        if self.ui_preview {
                            self.handle
                                .status
                                .set_lock(!self.handle.status.local_locked(), None);
                        }
                    }
                    if let Some(address) = self.handle.status.peer_address() {
                        if !compact {
                            ui.label(RichText::new(address).small().monospace().color(muted()));
                        }
                    } else if running
                        && !self.handle.status.connected()
                        && !self.is_mac_ui()
                        && ui.link("找不到设备？检查连接方式").clicked()
                    {
                        ui.ctx().data_mut(|data| {
                            data.insert_temp(egui::Id::new("show_connection_details"), true)
                        });
                    }
                });
            };
            if compact {
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 337.).max(162.);
                    ui.allocate_ui_with_layout(
                        Vec2::new(w, 48.),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(w);
                            summary(ui);
                        },
                    );
                    ui.vertical(|ui| {
                        ui.add_space(5.);
                        actions(ui);
                    });
                });
            } else {
                ui.add_space(10.);
                actions(ui);
            }

            if needs_permission {
                ui.add_space(7.0);
                ui.label(RichText::new("开关已开启但仍提示？先完整退出软件，在辅助功能列表中移除旧条目，再添加“应用程序”中的 Fesilent Mouse 并开启权限，随后重新打开软件。").small().color(muted()));
            }
            if !ready_to_retry && let Some(error) = self.handle.status.last_error() {
                ui.add_space(7.0);
                ui.label(RichText::new(error).small().color(ERROR));
            }
        });
    }

    pub(super) fn draw_local_addresses(&mut self, ui: &mut egui::Ui, cfg: &Config) {
        ui.add_space(10.0);
        // 方案 A：将本机连接地址整合进连接控制卡，消除冗余大卡片
        if let Some(peer) = self.handle.status.peer_address() {
            ui.label(
                RichText::new(format!("另一台的地址  {peer}"))
                    .monospace()
                    .color(muted()),
            );
        }
        let port = cfg.port.unwrap_or(config::DEFAULT_PEER_PORT);
        let addresses = local_network::connection_addresses(&self.local_ips, port);
        surface_well(ui, |ui| {
            if addresses.is_empty() {
                ui.label(
                    RichText::new("暂未识别到局域网 IPv4，连接网络后自动更新。")
                        .size(12.5)
                        .color(muted()),
                );
            } else {
                for address in &addresses {
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), 26.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.label(RichText::new(address).monospace().size(13.5).color(ink()));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("复制地址")
                                                .font(medium_font(12.5))
                                                .color(PURPLE),
                                        )
                                        .fill(Color32::TRANSPARENT)
                                        .stroke(Stroke::NONE)
                                        .min_size(Vec2::new(56.0, 24.0)),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text("复制本机 IPv4 和监听端口")
                                    .clicked()
                                {
                                    ui.ctx().copy_text(address.clone());
                                    self.connection_notice = Some(format!("已复制 {address}"));
                                }
                            });
                        },
                    );
                }
            }
        });
    }

    pub(super) fn first_pairing(&self, cfg: &Config) -> bool {
        cfg.devices.records.is_empty()
            && !self.handle.status.connected()
            && !self.handle.is_running()
            && !self.manual_connection
            && self.handle.status.last_error().is_none()
    }
    pub(super) fn draw_connection(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &mut Config,
        dirty: &mut bool,
    ) {
        let editable = self.can_initiate_here(cfg);
        let side = Side::from_config(&cfg.side);
        let now = ui.ctx().input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);

        let setup = self.first_pairing(cfg);
        if cfg.devices.records.is_empty() {
            self.draw_first_run_guide(ui, cfg);
            ui.add_space(CARD_GAP);
        }
        if !setup {
            self.draw_connection_status(ui, cfg);
            ui.add_space(CARD_GAP);
        }
        if !setup {
            card_flush(ui, |ui| {
                // 标题栏不再自填白底：直接透出卡片的玻璃底色，避免直角白块盖住卡片上方圆角。
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(18, 12))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), 36.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 12.0;
                                ui.label(medium_text("空间排列", 16.0));
                                let hint = if !editable {
                                    "仅接收控制".to_owned()
                                } else {
                                    format!(
                                        "向{}缘推到另一台 · 向{}侧返回",
                                        side.label(),
                                        side.opposite().label()
                                    )
                                };
                                if ui.available_width() > 420.0 {
                                    ui.label(RichText::new(hint).size(12.5).color(muted()));
                                }
                                if editable {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let selected = match side {
                                            Side::Left => 0,
                                            Side::Top => 1,
                                            Side::Right => 2,
                                            Side::Bottom => 3,
                                        };
                                        if let Some(clicked) = draw_segmented_pill(
                                            ui,
                                            &mut self.motion.side_pill,
                                            &["左", "上", "右", "下"],
                                            Some(selected),
                                            Vec2::new(34.0, 26.0),
                                            now,
                                            reduced_motion,
                                        ) {
                                            cfg.side = Side::ALL[clicked].key().to_owned();
                                            *dirty = true;
                                        }
                                    });
                                }
                            },
                        );
                    });
                let line_y = ui.cursor().min.y;
                ui.painter().hline(
                    ui.max_rect().x_range(),
                    line_y,
                    Stroke::new(1.0_f32, border_subtle()),
                );
                self.draw_device_workspace(ui, cfg, dirty);
            });
        }

        if self.handle.status.connected() && !cfg.onboarding_done {
            ui.add_space(12.0);
            // 首次连接成功的一行提示（快捷键已常驻底栏，这里不再重复）。
            surface_well(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(
                            "已连接：朝另一台所在的边缘继续推鼠标即可跨屏；复制文件后到另一台直接粘贴。",
                        )
                        .size(12.5)
                        .color(ink()),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if text_button(ui, "知道了").clicked() {
                            cfg.onboarding_done = true;
                            *dirty = true;
                        }
                    });
                });
            });
        }

        {
            if !setup {
                ui.add_space(CARD_GAP);
            }
            self.draw_device_catalog(ui, cfg, dirty);
        }

        // 3. 局域网里的附近未配对设备：有新设备、或还没有任何已保存设备时才出现。
        if cfg.devices.records.is_empty() || self.unpaired_nearby_count(cfg) > 0 {
            ui.add_space(12.0);
            self.draw_nearby_devices(ui, cfg, dirty);
        }

        // 4. 底部整宽收起态：高级连接与配对（删去无意义的布局方案，界面清爽无冗余）
        ui.add_space(12.0);
        self.draw_connection_details(ui, cfg);
    }

    pub(super) fn draw_connection_details(&mut self, ui: &mut egui::Ui, cfg: &mut Config) {
        let now = ui.ctx().input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        let can_edit_mode = self.can_initiate_here(cfg);
        let summary = if !can_edit_mode {
            "接收模式".to_owned()
        } else if self.manual_connection {
            if self.peer_ip.trim().is_empty() {
                "手动 IP".to_owned()
            } else {
                format!("手动 IP · {}", self.peer_ip.trim())
            }
        } else {
            "自动发现".to_owned()
        };

        card(ui, "", "", |ui| {
            let force_open = ui.ctx().data_mut(|data| {
                let id = egui::Id::new("show_connection_details");
                let open = data.get_temp::<bool>(id).unwrap_or(false);
                data.remove::<bool>(id);
                open
            });
            motion::animated_collapsing_with_summary(
                ui,
                ui.id().with("connection_details"),
                "高级连接与配对",
                Some(&summary),
                self.manual_connection,
                if force_open { Some(true) } else { None },
                reduced_motion,
                |ui| {
                    {
                        self.draw_local_addresses(ui, cfg);
                        ui.add_space(8.);
                    }
                    ui.add_space(4.0);
                    let wide_split = can_edit_mode && ui.available_width() >= 580.0;
                    if wide_split {
                        let gap = 14.0;
                        let left_w = (ui.available_width() - gap) * 0.56;
                        let right_w = ui.available_width() - gap - left_w;
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            ui.vertical(|ui| {
                                ui.set_width(left_w);
                                self.draw_connection_mode_panel(ui, cfg, now, reduced_motion);
                            });
                            ui.vertical(|ui| {
                                ui.set_width(right_w);
                                self.draw_pairing_reset_panel(ui);
                            });
                        });
                    } else {
                        if can_edit_mode {
                            self.draw_connection_mode_panel(ui, cfg, now, reduced_motion);
                            ui.add_space(10.0);
                        }
                        self.draw_pairing_reset_panel(ui);
                    }
                },
            );
        });
    }

    pub(super) fn draw_connection_mode_panel(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &mut Config,
        now: f64,
        reduced_motion: bool,
    ) {
        let transferring = transfers::center().has_active();
        surface_well(ui, |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 32.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(medium_text("连接方式", 14.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(clicked) = draw_segmented_pill(
                            ui,
                            &mut self.motion.discovery_pill,
                            &["自动发现", "手动 IP"],
                            Some(usize::from(self.manual_connection)),
                            Vec2::new(72.0, 26.0),
                            now,
                            reduced_motion,
                        ) {
                            self.manual_connection = clicked == 1;
                        }
                    });
                },
            );
            ui.add_space(6.0);
            let draft = if self.manual_connection {
                match config::normalize_peer_address(&self.peer_ip) {
                    Ok(Some(address)) => cfg.connect.as_deref() != Some(address.as_str()),
                    _ => true,
                }
            } else {
                cfg.connect.is_some()
            };
            if self.manual_connection {
                let btn_w = 104.0;
                let input_w = (ui.available_width() - btn_w - 8.0).max(160.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 34.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        let response = ui.add_sized(
                            [input_w, 34.0],
                            egui::TextEdit::singleline(&mut self.peer_ip)
                                .hint_text("192.168.1.20（端口默认 53728）")
                                .margin(egui::Margin::symmetric(10, 7)),
                        );
                        if response.lost_focus()
                            && let Ok(Some(address)) = config::normalize_peer_address(&self.peer_ip)
                        {
                            self.peer_ip = address;
                        }
                        let label = if self.handle.is_running() {
                            "应用并重连"
                        } else {
                            "保存并连接"
                        };
                        if ui
                            .add_enabled_ui(!transferring, |ui| compact_button(ui, label))
                            .inner
                            .clicked()
                        {
                            self.apply_connection(cfg, true);
                        }
                    },
                );
                if draft {
                    ui.add_space(4.0);
                    ui.label(RichText::new("地址修改尚未应用").size(12.0).color(AMBER));
                }
            } else {
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 28.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(
                            RichText::new("自动检索同局域网已配对设备并连接。")
                                .size(12.5)
                                .color(muted()),
                        );
                        if draft {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add_enabled_ui(!transferring, |ui| {
                                        compact_button(ui, "切回自动")
                                    })
                                    .inner
                                    .clicked()
                                {
                                    self.apply_connection(cfg, true);
                                }
                            });
                        }
                    },
                );
            }
            if transferring {
                ui.add_space(4.0);
                ui.label(
                    RichText::new("文件传输期间暂不可切换连接方式。")
                        .size(12.0)
                        .color(AMBER),
                );
            }
        });
    }

    pub(super) fn draw_pairing_reset_panel(&mut self, ui: &mut egui::Ui) {
        let transferring = transfers::center().has_active();
        surface_well(ui, |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 32.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(medium_text("配对与信任", 14.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let forget_resp = ui
                            .add_enabled_ui(!transferring, |ui| danger_button(ui, "忘记全部设备"))
                            .inner;
                        if forget_resp.clicked() {
                            self.motion
                                .forget_modal
                                .set_anchor(forget_resp.rect.center());
                            self.confirm_forget_devices = true;
                        }
                    });
                },
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new("更换电脑或需要重新核对配对码时，清除本机配对记录（本机身份保留）。")
                    .size(12.5)
                    .color(muted()),
            );
        });
    }

    pub(super) fn draw_device_workspace(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &mut Config,
        dirty: &mut bool,
    ) {
        let editable = self.can_initiate_here(cfg);
        let now = ui.ctx().input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        // Mac 的 cfg.side 不是 Windows 传来的布局，不能把它当成已同步的位置。
        let mut target_side = if editable {
            Side::from_config(&cfg.side)
        } else {
            Side::Right
        };
        let available_width = ui.available_width();
        let (height, height_animating) =
            self.motion
                .workspace
                .canvas_height(target_side, available_width, now, reduced_motion);
        let (canvas, _) =
            ui.allocate_exact_size(Vec2::new(available_width, height), egui::Sense::hover());
        let painter = ui.painter().with_clip_rect(canvas);
        painter.rect_filled(
            canvas,
            egui::CornerRadius {
                nw: 0,
                ne: 0,
                sw: CARD_RADIUS,
                se: CARD_RADIUS,
            },
            canvas_fill(),
        );
        for x in (0..(canvas.width() as i32)).step_by(20) {
            for y in (0..(canvas.height() as i32)).step_by(20) {
                painter.circle_filled(
                    canvas.left_top() + Vec2::new(x as f32 + 10.0, y as f32 + 10.0),
                    0.8,
                    if is_dark() {
                        Color32::from_rgb(52, 60, 80)
                    } else {
                        Color32::from_rgb(220, 224, 234)
                    },
                );
            }
        }
        let mut rects = workspace::device_rects(canvas, target_side);
        let drag_id = ui.id().with("mac_device_drag_origin");
        let interact_rect = self
            .motion
            .workspace
            .interact_mac_rect(rects.mac)
            .expand2(Vec2::new(7.0, 22.0));
        let response = ui.interact(
            interact_rect,
            ui.id().with("mac_device"),
            if editable {
                egui::Sense::drag()
            } else {
                egui::Sense::hover()
            },
        );
        if editable && response.drag_started() {
            let start_pos = response
                .interact_pointer_pos()
                .unwrap_or_else(|| rects.mac.center());
            ui.ctx()
                .data_mut(|data| data.insert_temp(drag_id, start_pos));
            self.motion
                .workspace
                .begin_drag(response.interact_pointer_pos(), now, reduced_motion);
        }
        let mut drag_pointer = None;
        let mut preview_target_mac = None;
        if editable
            && response.dragged()
            && let Some(pointer) = response.interact_pointer_pos()
        {
            drag_pointer = Some(pointer);
            let snapped = workspace::snapped_side(rects.windows.center(), pointer, target_side);
            preview_target_mac = Some(workspace::device_rects(canvas, snapped).mac);
        }
        if editable && response.drag_stopped() {
            if let Some(pointer) = response.interact_pointer_pos() {
                let origin = ui.ctx().data(|data| data.get_temp::<egui::Pos2>(drag_id));
                if origin.is_some_and(|origin| origin.distance(pointer) > 12.0) {
                    target_side = workspace::snapped_side(
                        rects.windows.center(),
                        pointer,
                        Side::from_config(&cfg.side),
                    );
                    cfg.side = target_side.key().to_owned();
                    *dirty = true;
                    rects = workspace::device_rects(canvas, target_side);
                }
            }
            ui.ctx().data_mut(|data| data.remove::<egui::Pos2>(drag_id));
            self.motion
                .workspace
                .end_drag(target_side, now, reduced_motion);
        }
        if editable {
            let cursor = if response.dragged() {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            };
            response.clone().on_hover_cursor(cursor);
        }

        let target_crossing = workspace::crossing_segment(rects.windows, target_side);
        let frame = self.motion.workspace.update(
            canvas,
            target_side,
            rects.windows,
            rects.mac,
            target_crossing,
            drag_pointer,
            preview_target_mac,
            now,
            reduced_motion,
        );

        if let Some(preview_rect) = frame.preview_rect {
            painter.rect_filled(preview_rect, 13, PURPLE.gamma_multiply(0.08));
            painter.rect_stroke(
                preview_rect,
                13,
                Stroke::new(1.5_f32, PURPLE),
                egui::StrokeKind::Inside,
            );
        }

        let connected = self.handle.status.connected();
        let state = self.handle.status.control_state();
        let local_active = connected && state != ControlState::Remote;
        let peer_active = connected && state == ControlState::Remote;
        let (local_weight, local_focus_anim) = self.motion.local_focus.update(
            if local_active { 1.0 } else { 0.0 },
            now,
            reduced_motion,
        );
        let (peer_weight, peer_focus_anim) =
            self.motion
                .peer_focus
                .update(if peer_active { 1.0 } else { 0.0 }, now, reduced_motion);
        let mac_ui = self.is_mac_ui();
        let screens = self.handle.status.screens();
        let aspect = |(w, h): (f32, f32)| (h > 0.0).then_some(w / h);
        let local_model = crate::device_model::local();
        let local_os = if mac_ui { "macOS" } else { "Windows" };
        // 空间排列只显示名字与系统；机型、电脑名等详情在「我的设备」里。
        let local_name = cfg.local_display_name();
        let local_battery = crate::battery::local();
        draw_screen(
            &painter,
            frame.windows_rect,
            &ScreenVisual {
                title: &local_name,
                badge: local_os,
                role: "本机",
                form: local_model.map_or(crate::device_model::DeviceForm::Display, |m| m.form),
                aspect: screens.and_then(|pair| aspect(pair.local)),
                battery: local_battery,
            },
            local_weight,
        );
        let active_record = cfg.devices.active();
        let peer_name = active_record.map_or("对端设备", |d| d.name.as_str());
        // v3 对端会报告真实机型；旧版本对端没有，按系统画成显示器。
        let peer_model = active_record
            .and_then(|record| record.id().ok())
            .and_then(|id| self.handle.status.peer_model(id.fingerprint()));
        let peer_battery = self.handle.status.active_peer_battery().or_else(|| {
            active_record.and_then(|record| {
                self.handle
                    .status
                    .battery_for_fingerprint(&record.fingerprint)
            })
        });
        // v9 对端会报告系统；旧版对端没有，按「另一种系统」显示（原 Win+Mac 组合）。
        let peer_os = match self.handle.status.peer_os() {
            Some(ms_proto::OS_WINDOWS) => "Windows",
            Some(ms_proto::OS_MACOS) => "macOS",
            Some(ms_proto::OS_LINUX) => "Linux",
            _ if mac_ui => "Windows",
            _ => "对端",
        };
        draw_screen(
            &painter,
            frame.mac_rect,
            &ScreenVisual {
                title: peer_name,
                badge: peer_os,
                role: "当前连接目标",
                form: peer_model
                    .as_ref()
                    .map_or(crate::device_model::DeviceForm::Display, |m| m.form),
                aspect: screens.and_then(|pair| aspect(pair.peer)),
                battery: peer_battery,
            },
            peer_weight,
        );
        if editable {
            painter.line_segment(frame.crossing_segment, Stroke::new(4.0_f32, purple()));
        }
        // 两台设备之间：点击弹出对齐调整卡片（F-1067 二期）。
        let between = between_point(frame.windows_rect, frame.mac_rect, target_side);
        let entry = ui.interact(
            egui::Rect::from_center_size(between, Vec2::new(72.0, 44.0)),
            ui.id().with("align_card_entry"),
            egui::Sense::click(),
        );
        if entry
            .clone()
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            self.motion.align_modal.set_anchor(between);
            self.align_card_open = true;
        }
        if frame.arrow_alpha > 0.01 && !target_side.vertical() {
            let start = if target_side == Side::Left {
                frame.windows_rect.left_center() - Vec2::new(10.0, 0.0)
            } else {
                frame.windows_rect.right_center() + Vec2::new(10.0, 0.0)
            };
            let end = if target_side == Side::Left {
                frame.mac_rect.right_center() + Vec2::new(10.0, 0.0)
            } else {
                frame.mac_rect.left_center() - Vec2::new(10.0, 0.0)
            };
            let beam_color = if connected {
                purple().gamma_multiply(frame.arrow_alpha)
            } else if is_dark() {
                Color32::from_rgb(76, 86, 110).gamma_multiply(frame.arrow_alpha)
            } else {
                Color32::from_rgb(196, 202, 214).gamma_multiply(frame.arrow_alpha)
            };
            painter.line_segment([start, end], Stroke::new(1.8_f32, beam_color));
            let mid = start.lerp(end, 0.5);
            // 延迟只在顶栏状态胶囊里显示一次；两台设备之间放对齐入口。
            let badge_text = connected.then(|| "调整对齐".to_owned());
            if let Some(label) = badge_text {
                let badge = egui::Rect::from_center_size(mid, Vec2::new(56., 22.));
                let badge_bg = if is_dark() {
                    Color32::from_rgba_unmultiplied(24, 29, 44, 238)
                } else {
                    Color32::WHITE
                };
                painter.rect_filled(badge, 11.0, badge_bg.gamma_multiply(frame.arrow_alpha));
                painter.rect_stroke(
                    badge,
                    11.0,
                    Stroke::new(1.0_f32, purple_border().gamma_multiply(frame.arrow_alpha)),
                    egui::StrokeKind::Inside,
                );
                painter.text(
                    mid,
                    egui::Align2::CENTER_CENTER,
                    label,
                    { FontId::proportional(11.) },
                    purple().gamma_multiply(frame.arrow_alpha),
                );
            } else {
                painter.arrow(start, end - start, Stroke::new(1.5_f32, beam_color));
            }
        }
        if height_animating || frame.animating || local_focus_anim || peer_focus_anim {
            ui.ctx().request_repaint();
        }
    }

    /// 对齐调整卡片（F-1067 二期）：按真实尺寸画两块屏，主控端沿边拖动另一台的屏幕调整对齐，
    /// 两块真实屏幕边缘同步显示参考线；被控端只读并提示到主控设备上调整。
    pub(super) fn draw_align_card(
        &mut self,
        ctx: &egui::Context,
        cfg: &mut Config,
        dirty: &mut bool,
    ) {
        let now = ctx.input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        let screen = ctx.screen_rect();
        let open = self.align_card_open;
        let frame = self
            .motion
            .align_modal
            .update(open, screen.center(), now, reduced_motion);
        if !frame.visible {
            return;
        }
        if frame.animating {
            ctx.request_repaint();
        }
        let editable = self.can_initiate_here(cfg);
        let side = if editable {
            Side::from_config(&cfg.side)
        } else {
            self.handle
                .status
                .physical_layout()
                .map_or(Side::Right, |(layout, _)| edge_side(layout.side))
        };
        let physical = physical_canvas_info(&self.handle.status, cfg, side);
        let mut close = false;

        egui::Area::new(egui::Id::new("align_card_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, response) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(
                    rect,
                    0.0,
                    Color32::from_rgba_unmultiplied(
                        24,
                        21,
                        34,
                        (74.0 * frame.backdrop_alpha).round() as u8,
                    ),
                );
                if open && response.clicked() {
                    close = true;
                }
            });

        egui::Area::new(egui::Id::new("align_card"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, frame.offset)
            .show(ctx, |ui| {
                let glass_idx = ui.painter().add(egui::Shape::Noop);
                let resp = ui.scope(|ui| {
                    if frame.content_alpha < 0.999 {
                        ui.multiply_opacity(frame.content_alpha);
                    }
                    egui::Frame::new()
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::new(
                            1.0_f32,
                            if is_dark() {
                                Color32::from_rgba_unmultiplied(255, 255, 255, 58)
                            } else {
                                Color32::from_rgba_unmultiplied(255, 255, 255, 230)
                            },
                        ))
                        .corner_radius(22)
                        .inner_margin(22)
                        .show(ui, |ui| {
                            ui.set_width(540.0);
                            eyebrow(ui, "ALIGN SCREENS");
                            ui.label(
                                RichText::new("调整两块屏幕的对齐")
                                    .size(19.0)
                                    .strong()
                                    .color(ink()),
                            );
                            ui.add_space(4.0);
                            if editable
                                && setting_toggle_row(
                                    ui,
                                    "按显示器真实尺寸对齐光标",
                                    "两块屏幕大小不同时，光标从同一物理高度穿过；读不到尺寸时自动按比例。",
                                    &mut cfg.physical_align,
                                )
                            {
                                *dirty = true;
                            }
                            ui.label(
                                RichText::new(crossing_mode_text(
                                    self.handle.status.crossing_mode(),
                                ))
                                .size(12.0)
                                .color(muted()),
                            );
                            ui.add_space(8.0);
                            match &physical {
                                None => {
                                    ui.label(
                                        RichText::new(align_unavailable_text(cfg, self.handle.status.crossing_mode()))
                                            .size(12.5)
                                            .color(muted()),
);
                                }
                                Some(p) => {
                                    ui.label(
                                        RichText::new(if !editable {
                                            "对齐只能在主控设备上调整，这里显示的是两块屏幕的真实大小。"
                                        } else if p.guide_supported {
                                            "沿边拖动另一台的屏幕；两块真实屏幕边缘的紫线连成一条直线即对准。"
                                        } else {
                                            "沿边拖动另一台的屏幕（另一台的版本较旧，只在本机显示参考线）。"
                                        })
                                        .size(12.5)
                                        .color(muted()),
                                    );
                                    ui.add_space(12.0);
                                    self.draw_align_canvas(ui, p, side, editable, cfg, dirty);
                                }
                            }
                            ui.add_space(14.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                if editable
                                    && physical.is_some()
                                    && secondary_button(ui, "恢复居中").clicked()
                                    && let Some(p) = &physical
                                {
                                    cfg.physical_align_pos = 0.5;
                                    *dirty = true;
                                    tracing::info!(target: "mouseshare::ui", "对齐卡片：恢复居中");
                                    self.request_guides(
                                        p,
                                        cfg,
                                        0.5,
                                        Some(std::time::Instant::now() + crate::status::GUIDE_HOLD),
                                    );
                                }
                                if primary_button(ui, "完成").clicked() {
                                    close = true;
                                }
                            });
                        });
                });
                let panel_rect = resp.response.rect;
                if panel_rect.is_finite()
                    && let Ok(engine) = self.motion.glass.lock()
                {
                    let pad = Vec2::new(22.0, 26.0);
                    let canvas_rect = egui::Rect::from_min_max(panel_rect.min - pad, panel_rect.max + pad);
                    let params = liquid_glass::LensDrawParams {
                        center_pt: panel_rect.center() - canvas_rect.min,
                        half_pt: panel_rect.size() * 0.5,
                        radius_pt: 22.0,
                        bevel_pt: 20.0,
                        refract_pt: 14.0,
                        mag: 0.0,
                        disp: 0.14,
                        blur_c: 1.5,
                        blur_e: 2.8,
                        blur_sigma_pt: 9.0,
                        frost: if is_dark() { 0.80 } else { 0.74 },
                        frost_center: if is_dark() {
                            [0.10, 0.13, 0.21]
                        } else {
                            [0.99, 0.995, 1.0]
                        },
                        frost_edge: if is_dark() {
                            [0.06, 0.08, 0.14]
                        } else {
                            [0.91, 0.93, 0.97]
                        },
                        surface_rgb: if is_dark() {
                            [0.08, 0.10, 0.17]
                        } else {
                            [0.93, 0.94, 0.97]
                        },
                        rim: if is_dark() { 0.56 } else { 0.72 },
                        caustic: if is_dark() { 0.05 } else { 0.07 },
                        inner: 0.06,
                        top_refl: if is_dark() { 0.14 } else { 0.18 },
                        shadow_opacity: if is_dark() { 0.36 } else { 0.18 },
                        shadow_soft_pt: 18.0,
                        shadow_off_pt: 9.0,
                        stretch: Vec2::splat(1.0),
                        shift_pt: Vec2::ZERO,
                        light_dir: Vec2::new(0.4, -0.9),
                        light_mix: 0.4,
                        press_light: [0.0; 4],
                        body_x_pt: 0.0,
                        droplet_pt: [0.0; 3],
                        near_count: 0,
                        near_boxes_pt: [[0.0; 4]; 2],
                        near_shapes_pt: [[0.0; 2]; 2],
                        alpha: frame.content_alpha,
                    };
                    ui.painter().set(glass_idx, engine.make_lens_shape(canvas_rect, params));
                }
                if (frame.scale - 1.0).abs() > 1e-3 && panel_rect.is_finite() {
                    let center = panel_rect.center().to_vec2();
                    let transform = egui::emath::TSTransform::from_translation(center * (1.0 - frame.scale))
                        * egui::emath::TSTransform::from_scaling(frame.scale);
                    ctx.transform_layer_shapes(ui.layer_id(), transform);
                }
            });
        if open && ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            close = true;
        }
        if close {
            self.align_card_open = false;
            if editable && physical.is_some() {
                self.hide_guides();
            }
        }
    }

    /// 卡片里的真实比例画布：主控端可沿边拖动另一台的屏幕，拖动中显示参考线，松手保存。
    pub(super) fn draw_align_canvas(
        &mut self,
        ui: &mut egui::Ui,
        p: &PhysicalCanvasInfo,
        side: Side,
        editable: bool,
        cfg: &mut Config,
        dirty: &mut bool,
    ) {
        let (canvas, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 300.0), egui::Sense::hover());
        let painter = ui.painter().with_clip_rect(canvas);
        painter.rect_filled(canvas, 16, background());
        let align_now = if editable {
            cfg.physical_align_pos
        } else {
            0.5
        };
        let start = |align: f64| {
            ms_core::physical::peer_start_mm(p.own.0.into(), p.peer.0.into(), align) as f32
        };
        let base = workspace::physical_rects(canvas, side, p.own, p.peer, start(align_now));
        let drag_id = ui.id().with("align_card_drag");
        let response = ui.interact(
            base.rects.mac,
            drag_id,
            if editable {
                egui::Sense::drag()
            } else {
                egui::Sense::hover()
            },
        );
        let mut align_shown = align_now;
        if editable
            && (response.dragged() || response.drag_stopped())
            && let Some(pointer) = response.interact_pointer_pos()
        {
            let candidate = p.candidate_align(canvas, side, align_now, pointer);
            align_shown = candidate;
            if response.drag_stopped() {
                cfg.physical_align_pos = candidate;
                *dirty = true;
                tracing::info!(target: "mouseshare::ui", align = candidate, "对齐卡片：已保存对齐位置");
                self.request_guides(
                    p,
                    cfg,
                    candidate,
                    Some(std::time::Instant::now() + crate::status::GUIDE_HOLD),
                );
            } else {
                self.request_guides(p, cfg, candidate, None);
            }
        }
        if editable {
            response.on_hover_cursor(if align_shown != align_now {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            });
        }
        let rects =
            workspace::physical_rects(canvas, side, p.own, p.peer, start(align_shown)).rects;
        let inches = |(along, across): (f32, f32)| along.hypot(across) / 25.4;
        let dark = is_dark();
        let own_fill = if dark {
            Color32::from_rgb(28, 34, 50)
        } else {
            Color32::WHITE
        };
        for (rect, label, fill, stroke) in [
            (
                rects.windows,
                format!("本机 · {:.1} 英寸", inches(p.own)),
                own_fill,
                border(),
            ),
            (
                rects.mac,
                format!("对端 · {:.1} 英寸", inches(p.peer)),
                purple_wash(),
                purple_border(),
            ),
        ] {
            painter.rect_filled(rect, 10, fill);
            painter.rect_stroke(
                rect,
                10,
                Stroke::new(1.5_f32, stroke),
                egui::StrokeKind::Inside,
            );
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                label,
                FontId::proportional(12.5),
                ink(),
            );
        }
        painter.line_segment(
            overlap_segment(rects.windows, rects.mac, side),
            Stroke::new(4.0_f32, purple()),
        );
        if !editable {
            let mask = if dark {
                Color32::from_rgba_unmultiplied(12, 15, 24, 155)
            } else {
                Color32::from_white_alpha(150)
            };
            painter.rect_filled(canvas, 16, mask);
            let pill = egui::Rect::from_center_size(
                canvas.center_bottom() - Vec2::new(0.0, 30.0),
                Vec2::new(176.0, 30.0),
            );
            painter.rect_filled(pill, 15.0, own_fill);
            painter.rect_stroke(
                pill,
                15.0,
                Stroke::new(1.0_f32, border()),
                egui::StrokeKind::Inside,
            );
            painter.text(
                pill.center(),
                egui::Align2::CENTER_CENTER,
                "请在主控设备上调整",
                FontId::proportional(13.5),
                ink(),
            );
        }
    }

    /// 拖动中 / 松手后：本机边缘显示参考线，对端 v12+ 时把对应位置发过去（F-1067 二期）。
    pub(super) fn request_guides(
        &mut self,
        p: &PhysicalCanvasInfo,
        cfg: &Config,
        align: f64,
        hold_until: Option<std::time::Instant>,
    ) {
        let snap = &p.snapshot;
        let Some(point) = ms_core::physical::guide_point(&snap.own, &snap.own_rect, p.side) else {
            return;
        };
        self.pending_guide = Some(super::GuideCommand::Show {
            placement: super::align_guide::GuidePlacement {
                edge: p.side,
                x: point.x,
                y: point.y,
            },
            hold_until,
        });
        if p.guide_supported
            && let Some(ratio) = ms_core::physical::physical_entry_ratio(
                &snap.own,
                &snap.peer,
                &snap.own_rect,
                &snap.peer_rect,
                point,
                p.side,
                cfg.display_offset,
                align,
            )
        {
            self.handle.status.push_align_guide(ms_proto::AlignGuide {
                edge: ms_core::layout::opposite(p.side),
                ratio,
                on: true,
            });
        }
    }

    /// 收起两块屏幕上的参考线（换边或没拖动）。
    pub(super) fn hide_guides(&mut self) {
        self.pending_guide = Some(super::GuideCommand::Hide);
        self.handle.status.push_align_guide(ms_proto::AlignGuide {
            edge: ms_proto::Edge::Left,
            ratio: 0.0,
            on: false,
        });
    }
}

/// 空间排列按真实比例画所需的信息（F-1067 二期）。
pub(super) struct PhysicalCanvasInfo {
    snapshot: ms_core::physical::LayoutSnapshot,
    guide_supported: bool,
    /// 本端 / 对端（沿相邻边毫米, 垂直相邻边毫米）。
    own: (f32, f32),
    peer: (f32, f32),
    side: ms_proto::Edge,
}

impl PhysicalCanvasInfo {
    /// 拖动中指针 → 候选对齐位置（已夹到允许范围）。
    pub(super) fn candidate_align(
        &self,
        canvas: egui::Rect,
        side: Side,
        align_now: f64,
        pointer: egui::Pos2,
    ) -> f64 {
        let start =
            ms_core::physical::peer_start_mm(self.own.0.into(), self.peer.0.into(), align_now);
        let layout = workspace::physical_rects(canvas, side, self.own, self.peer, start as f32);
        let start = workspace::peer_start_from_pointer(&layout, side, self.peer.0, pointer);
        ms_core::physical::align_for_peer_start(self.own.0.into(), self.peer.0.into(), start.into())
    }
}

pub(super) fn side_edge(side: Side) -> ms_proto::Edge {
    match side {
        Side::Left => ms_proto::Edge::Left,
        Side::Top => ms_proto::Edge::Top,
        Side::Right => ms_proto::Edge::Right,
        Side::Bottom => ms_proto::Edge::Bottom,
    }
}

/// 两端尺寸都已知、开关开着时返回按比例画所需信息；否则 None（空间排列保持原样）。
pub(super) fn physical_canvas_info(
    status: &crate::status::ConnStatus,
    cfg: &Config,
    side: Side,
) -> Option<PhysicalCanvasInfo> {
    use ms_core::physical::edge_extent;
    if !cfg.physical_align {
        return None;
    }
    let (snapshot, guide_supported) = status.physical_layout()?;
    let edge = side_edge(side);
    let own = edge_extent(&snapshot.own, &snapshot.own_rect, edge)?;
    let peer = edge_extent(
        &snapshot.peer,
        &snapshot.peer_rect,
        ms_core::layout::opposite(edge),
    )?;
    Some(PhysicalCanvasInfo {
        snapshot,
        guide_supported,
        own: (own.0 as f32, own.1 as f32),
        peer: (peer.0 as f32, peer.1 as f32),
        side: edge,
    })
}

pub(super) fn edge_side(edge: ms_proto::Edge) -> Side {
    match edge {
        ms_proto::Edge::Left => Side::Left,
        ms_proto::Edge::Top => Side::Top,
        ms_proto::Edge::Right => Side::Right,
        ms_proto::Edge::Bottom => Side::Bottom,
    }
}

/// 两台设备之间的点（对齐卡片入口、卡片生长锚点）。
pub(super) fn between_point(own: egui::Rect, peer: egui::Rect, side: Side) -> egui::Pos2 {
    match side {
        Side::Left => egui::pos2((peer.max.x + own.min.x) / 2.0, own.center().y),
        Side::Right => egui::pos2((own.max.x + peer.min.x) / 2.0, own.center().y),
        Side::Top => egui::pos2(own.center().x, (peer.max.y + own.min.y) / 2.0),
        Side::Bottom => egui::pos2(own.center().x, (own.max.y + peer.min.y) / 2.0),
    }
}

/// 对齐卡片在读不到尺寸 / 开关关闭时显示的原因。
pub(super) fn align_unavailable_text(
    cfg: &Config,
    mode: Option<ms_core::physical::CrossingMode>,
) -> String {
    use ms_core::physical::CrossingMode;
    if !cfg.physical_align {
        return "已在「使用偏好」中关闭「按显示器真实尺寸对齐光标」，当前按比例对齐。".to_string();
    }
    match mode {
        Some(CrossingMode::Ratio { reason }) => format!("{reason}，当前按比例对齐，暂时无法调整。"),
        Some(CrossingMode::Physical { .. }) => "正在读取两块屏幕的尺寸，请稍候。".to_string(),
        None => "连接设备后才能调整对齐。".to_string(),
    }
}

/// 两块屏相邻边上真正重叠（可穿越）的那一段；不重叠时取最近点的一小段。
pub(super) fn overlap_segment(own: egui::Rect, peer: egui::Rect, side: Side) -> [egui::Pos2; 2] {
    let (lo, hi) = if side.vertical() {
        (own.min.x.max(peer.min.x), own.max.x.min(peer.max.x))
    } else {
        (own.min.y.max(peer.min.y), own.max.y.min(peer.max.y))
    };
    let (lo, hi) = if hi > lo { (lo, hi) } else { (hi, hi + 2.0) };
    match side {
        Side::Left => [egui::pos2(own.min.x, lo), egui::pos2(own.min.x, hi)],
        Side::Right => [egui::pos2(own.max.x, lo), egui::pos2(own.max.x, hi)],
        Side::Top => [egui::pos2(lo, own.min.y), egui::pos2(hi, own.min.y)],
        Side::Bottom => [egui::pos2(lo, own.max.y), egui::pos2(hi, own.max.y)],
    }
}

/// 穿越手感卡片里的「当前换算方式」一行（F-1067）。
pub(super) fn crossing_mode_text(mode: Option<ms_core::physical::CrossingMode>) -> String {
    use ms_core::physical::CrossingMode;
    match mode {
        Some(CrossingMode::Physical {
            own_inches,
            peer_inches,
        }) => {
            format!("当前：按物理尺寸对齐 · 本机 {own_inches:.1} 英寸 · 对端 {peer_inches:.1} 英寸")
        }
        Some(CrossingMode::Ratio { reason }) => format!("当前：按比例对齐 · {reason}"),
        None => "连接设备后显示当前的对齐方式。".to_string(),
    }
}

/// 首次使用引导的步骤（F-1072）：还没有保存任何设备时显示在工作空间最上方。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GuideStep {
    /// macOS：授予辅助功能权限。
    Permission,
    /// 另一台电脑也打开 Fesilent Mouse（局域网里能发现它）。
    OtherSide,
    /// 两台各点一次配对并核对六位码。
    Pair,
}

impl GuideStep {
    fn title(self) -> &'static str {
        match self {
            Self::Permission => "允许 Fesilent Mouse 控制这台 Mac",
            Self::OtherSide => "在另一台电脑上也打开 Fesilent Mouse",
            Self::Pair => "两台各点一次「配对」，核对六位码",
        }
    }

    fn detail(self) -> &'static str {
        match self {
            Self::Permission => "系统设置 → 隐私与安全性 → 辅助功能，打开 Fesilent Mouse 的开关。",
            Self::OtherSide => "两台连在同一个网络即可，会自动出现在下方列表里。",
            Self::Pair => "配对后把另一台拖到它实际所在的方位，推鼠标过边缘就能用了。",
        }
    }
}

/// 按当前状态给出各步是否已完成；Windows 没有授权这一步。
pub(super) fn guide_steps(
    is_mac: bool,
    permission: bool,
    other_seen: bool,
    paired: bool,
) -> Vec<(GuideStep, bool)> {
    let mut steps = Vec::with_capacity(3);
    if is_mac {
        steps.push((GuideStep::Permission, permission));
    }
    steps.push((GuideStep::OtherSide, other_seen || paired));
    steps.push((GuideStep::Pair, paired));
    steps
}

/// 第一个还没完成的步骤（全部完成为 None）。
pub(super) fn current_step(steps: &[(GuideStep, bool)]) -> Option<GuideStep> {
    steps.iter().find(|(_, done)| !done).map(|(step, _)| *step)
}

/// 打开 macOS 的辅助功能设置页。
pub(in crate::ui) fn open_accessibility_settings() {
    #[cfg(target_os = "macos")]
    {
        let result = std::process::Command::new("open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
            .spawn();
        if let Err(error) = result {
            tracing::warn!(target: "mouseshare::ui", %error, "打开辅助功能设置失败");
        }
    }
}

impl App {
    /// 首次使用引导卡：三步（Windows 两步）逐项打勾，当前一步给出直接可点的操作。
    pub(super) fn draw_first_run_guide(&mut self, ui: &mut egui::Ui, cfg: &Config) {
        let is_mac = self.is_mac_ui();
        let permission = self.ui_preview || daemon::input_permission_granted();
        let steps = guide_steps(
            is_mac,
            permission,
            !self.handle.status.nearby().is_empty(),
            !cfg.devices.records.is_empty(),
        );
        let current = current_step(&steps);
        card(ui, "", "", |ui| {
            ui.label(medium_text("开始使用", 16.0));
            ui.add_space(2.0);
            ui.label(
                RichText::new("跟着做完这几步，就能用一套键鼠操作两台电脑。")
                    .size(12.5)
                    .color(muted()),
            );
            ui.add_space(10.0);
            for (index, (step, done)) in steps.iter().enumerate() {
                let active = current == Some(*step);
                surface_well(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (dot, _) =
                            ui.allocate_exact_size(Vec2::splat(22.0), egui::Sense::hover());
                        let painter = ui.painter();
                        if *done {
                            painter.circle_filled(dot.center(), 10.0, GREEN);
                            painter.text(
                                dot.center(),
                                egui::Align2::CENTER_CENTER,
                                "✓",
                                FontId::proportional(12.0),
                                Color32::WHITE,
                            );
                        } else {
                            painter.circle_stroke(
                                dot.center(),
                                9.5,
                                Stroke::new(1.5_f32, if active { purple() } else { muted() }),
                            );
                            painter.text(
                                dot.center(),
                                egui::Align2::CENTER_CENTER,
                                format!("{}", index + 1),
                                FontId::proportional(12.0),
                                if active { purple() } else { muted() },
                            );
                        }
                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(step.title()).size(13.5).color(if *done {
                                muted()
                            } else {
                                ink()
                            }));
                            if active {
                                ui.label(RichText::new(step.detail()).size(12.0).color(muted()));
                            }
                        });
                        if active {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| match step {
                                GuideStep::Permission => {
                                    if primary_button(ui, "打开系统设置").clicked() {
                                        open_accessibility_settings();
                                    }
                                }
                                GuideStep::OtherSide => {
                                    if !self.handle.is_running() {
                                        if primary_button(ui, "开始搜索").clicked() {
                                            self.handle.start();
                                        }
                                    } else {
                                        ui.label(
                                            RichText::new("正在局域网中寻找…")
                                                .size(12.0)
                                                .color(GREEN),
                                        );
                                    }
                                }
                                GuideStep::Pair => {
                                    ui.label(
                                        RichText::new("在下方列表里点「配对」")
                                            .size(12.0)
                                            .color(purple()),
                                    );
                                }
                            });
                        }
                    });
                });
                ui.add_space(6.0);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 锁着时状态条说出原因() {
        let status = ConnStatus::new();
        assert_eq!(control_text(&status), "当前使用本机键鼠");
        status.set_lock(true, None);
        assert_eq!(control_text(&status), "已临时锁在本机");
        status.set_lock(true, Some(Cause::Phone));
        assert_eq!(control_text(&status), "手机正在远程，暂不穿屏");
        let rule = "「Keynote」全屏中，已自动锁在本机";
        status.set_lock(true, Some(Cause::Rule(rule.into())));
        assert_eq!(control_text(&status), rule);
    }

    #[test]
    fn 首次使用三步_按实际状态逐步点亮() {
        use GuideStep::*;
        // 刚装好：只有本机。Mac 先要授权；Windows 跳过授权这一步。
        let s = guide_steps(true, false, false, false);
        assert_eq!(
            s,
            vec![(Permission, false), (OtherSide, false), (Pair, false)]
        );
        let s = guide_steps(false, false, false, false);
        assert_eq!(s, vec![(OtherSide, false), (Pair, false)]);
        // 授权好了、局域网里出现另一台：前两步完成，等配对。
        let s = guide_steps(true, true, true, false);
        assert_eq!(
            s,
            vec![(Permission, true), (OtherSide, true), (Pair, false)]
        );
        assert_eq!(current_step(&s), Some(Pair));
        assert_eq!(current_step(&guide_steps(true, true, true, true)), None);
    }

    #[test]
    fn 对齐卡片入口在两设备之间() {
        let own = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), Vec2::new(100.0, 80.0));
        let peer = egui::Rect::from_min_size(egui::pos2(140.0, 0.0), Vec2::new(100.0, 80.0));
        assert_eq!(
            between_point(own, peer, Side::Right),
            egui::pos2(120.0, 40.0)
        );
        assert_eq!(
            between_point(peer, own, Side::Left),
            egui::pos2(120.0, 40.0)
        );
    }

    #[test]
    fn 对齐卡片不可用原因() {
        use ms_core::physical::CrossingMode;
        let mut cfg = Config::default();
        assert_eq!(
            align_unavailable_text(&cfg, None),
            "连接设备后才能调整对齐。"
        );
        assert_eq!(
            align_unavailable_text(
                &cfg,
                Some(CrossingMode::Ratio {
                    reason: "对端尺寸未知"
                })
            ),
            "对端尺寸未知，当前按比例对齐，暂时无法调整。"
        );
        cfg.physical_align = false;
        assert!(align_unavailable_text(&cfg, None).contains("已在「使用偏好」中关闭"));
    }

    #[test]
    fn 穿屏换算说明文字() {
        use ms_core::physical::CrossingMode;
        assert_eq!(
            crossing_mode_text(Some(CrossingMode::Physical {
                own_inches: 13.6,
                peer_inches: 27.0
            })),
            "当前：按物理尺寸对齐 · 本机 13.6 英寸 · 对端 27.0 英寸"
        );
        assert_eq!(
            crossing_mode_text(Some(CrossingMode::Ratio {
                reason: "对端版本较旧"
            })),
            "当前：按比例对齐 · 对端版本较旧"
        );
        assert_eq!(crossing_mode_text(None), "连接设备后显示当前的对齐方式。");
    }
}
