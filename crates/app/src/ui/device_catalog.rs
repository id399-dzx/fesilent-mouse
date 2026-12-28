//! 已保存设备的本地管理；清单记录不代表设备在线。

use super::*;
use crate::devices::{DevicePlacement, DeviceRecord};
use ms_proto::Edge;

fn side_label(side: Option<Edge>) -> &'static str {
    match side {
        Some(Edge::Left) => "左侧",
        Some(Edge::Right) => "右侧",
        Some(Edge::Top) => "上方",
        Some(Edge::Bottom) => "下方",
        None => "未放置",
    }
}

fn side_key(side: Edge) -> &'static str {
    match side {
        Edge::Left => "left",
        Edge::Right => "right",
        Edge::Top => "top",
        Edge::Bottom => "bottom",
    }
}

impl App {
    pub(super) fn draw_device_catalog(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &mut Config,
        dirty: &mut bool,
    ) {
        let now = ui.ctx().input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        let transferring = transfers::center().has_active();
        // F-1082：只保存了一台电脑时，空间排列已经画出这两台，列表收成一行，点「管理」再展开。
        let expanded_id = egui::Id::new("device_catalog_expanded");
        let simple = cfg.devices.records.len() == 1 && !self.first_pairing(cfg);
        let expanded = ui
            .ctx()
            .data(|d| d.get_temp::<bool>(expanded_id))
            .unwrap_or(false);
        if simple && !expanded {
            card(ui, "", "", |ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 30.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.label(medium_text("我的设备", 16.0));
                        ui.label(
                            RichText::new(format!("本机与「{}」", cfg.devices.records[0].name))
                                .size(12.5)
                                .color(muted()),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if text_button(ui, "管理")
                                .on_hover_text("改名、调整方位与对齐、重新连接或添加设备")
                                .clicked()
                            {
                                ui.ctx().data_mut(|d| d.insert_temp(expanded_id, true));
                            }
                        });
                    },
                );
            });
            return;
        }
        card(ui, "", "", |ui| {
            // 顶部单行标题栏：左「我的设备」+数量徽标，右「+ 添加设备」紧凑按钮
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 30.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(medium_text("我的设备", 16.0));
                    tag_pill(
                        ui,
                        &format!("{} 台", cfg.devices.records.len() + 1),
                        muted(),
                        track(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let add_resp = ui
                            .add_enabled_ui(!transferring, |ui| compact_button(ui, "+ 添加设备"))
                            .inner
                            .on_hover_text(if transferring {
                                "文件传输期间暂不能添加或切换设备。"
                            } else {
                                "暂停当前连接并搜索新设备；两端各点一次再核对配对码。"
                            });
                        if add_resp.clicked() {
                            self.add_saved_device(cfg, dirty);
                        }
                        if simple && text_button(ui, "收起").clicked() {
                            ui.ctx().data_mut(|d| d.insert_temp(expanded_id, false));
                        }
                    });
                },
            );
            if cfg.devices.records.is_empty() {
                ui.add_space(2.0);
                ui.label(
                    RichText::new("点「添加设备」，在两台电脑上核对配对码。")
                        .size(12.5)
                        .color(muted()),
                );
            }
            ui.add_space(10.0);
            self.draw_local_device_row(ui, cfg, dirty);
            ui.add_space(6.0);

            let list_origin_y = ui.cursor().min.y;
            self.motion.device_list.begin_frame(
                ui.available_width(),
                cfg.devices.records.is_empty(),
                now,
            );
            if cfg.devices.records.is_empty() {
                let empty_alpha = self.motion.device_list.empty_alpha(now, reduced_motion);
                surface_well(ui, |ui| {
                    ui.label(
                        RichText::new("完成首次配对后，设备名称、地址与屏幕方位会保存在这里。")
                            .size(12.5)
                            .color(muted().gamma_multiply(empty_alpha)),
                    );
                });
            }

            let records = cfg.devices.records.clone();
            let editing_id = ui.id().with("editing_device");
            let mut editing = ui
                .ctx()
                .data_mut(|data| data.get_temp::<String>(editing_id));
            if editing
                .as_ref()
                .is_some_and(|fp| !records.iter().any(|r| &r.fingerprint == fp))
            {
                editing = None;
            }
            let mut active_keys = Vec::with_capacity(records.len());
            for (row_idx, record) in records.iter().enumerate() {
                let key = record.fingerprint.clone();
                let rel_y = ui.cursor().min.y - list_origin_y;
                let item_frame =
                    self.motion
                        .device_list
                        .item_frame(&key, rel_y, row_idx, now, reduced_motion);
                active_keys.push(key);
                ui.with_visual_transform(
                    egui::emath::TSTransform::from_translation(Vec2::new(0.0, item_frame.offset_y)),
                    |ui| {
                        if item_frame.alpha < 0.999 {
                            ui.multiply_opacity(item_frame.alpha);
                        }
                        ui.push_id(&record.fingerprint, |ui| {
                            let selected = cfg
                                .devices
                                .active()
                                .is_some_and(|active| active.fingerprint == record.fingerprint);
                            let open = editing.as_deref() == Some(record.fingerprint.as_str());
                            egui::Frame::new()
                                .fill(if selected {
                                    purple_wash()
                                } else {
                                    surface_subtle()
                                })
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if selected {
                                        purple_border()
                                    } else {
                                        border_subtle()
                                    },
                                ))
                                .corner_radius(12)
                                .inner_margin(egui::Margin::symmetric(12, 10))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    let toggle = self.draw_device_row_header(
                                        ui,
                                        cfg,
                                        dirty,
                                        record,
                                        selected,
                                        open,
                                        transferring,
                                    );
                                    if toggle {
                                        editing = if open {
                                            None
                                        } else {
                                            Some(record.fingerprint.clone())
                                        };
                                    }
                                    motion::animated_reveal(
                                        ui,
                                        ui.id().with("device_editor"),
                                        open,
                                        reduced_motion,
                                        |ui| {
                                            self.draw_device_editor(
                                                ui,
                                                cfg,
                                                dirty,
                                                record,
                                                selected,
                                                transferring,
                                                now,
                                                reduced_motion,
                                            );
                                        },
                                    );
                                });
                            ui.add_space(6.0);
                        });
                    },
                );
            }
            ui.ctx().data_mut(|data| match &editing {
                Some(fp) => data.insert_temp(editing_id, fp.clone()),
                None => data.remove::<String>(editing_id),
            });
            if self.motion.device_list.end_frame(&active_keys) {
                ui.ctx().request_repaint();
            }
        });
    }

    /// 当前是否正与这条记录对应的设备会话。
    fn connected_to(&self, record: &DeviceRecord) -> bool {
        self.handle.status.connected()
            && self
                .handle
                .status
                .peer_fingerprint()
                .zip(record.id().ok())
                .is_some_and(|(fp, id)| ms_core::topology::DeviceId::from_fingerprint(fp) == id)
    }

    /// 「我的设备」顶部的本机行：本机名字（可重命名）与机型、系统、电脑名等详情。
    fn draw_local_device_row(&mut self, ui: &mut egui::Ui, cfg: &mut Config, dirty: &mut bool) {
        let model = crate::device_model::local();
        let form = model.map_or(crate::device_model::DeviceForm::Display, |m| m.form);
        let editing_id = ui.id().with("local_name_editing");
        let editing = ui
            .ctx()
            .data_mut(|data| data.get_temp::<bool>(editing_id))
            .unwrap_or(false);
        let name = cfg.local_display_name();
        egui::Frame::new()
            .fill(surface_subtle())
            .stroke(Stroke::new(1.0_f32, border_subtle()))
            .corner_radius(12)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 40.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        device_glyph(ui, form, false);
                        ui.vertical(|ui| {
                            {
                                ui.set_width((ui.available_width() - 88.).max(90.));
                            }
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                {
                                    let w = (ui.available_width() - 119.).max(50.);
                                    ui.allocate_ui(Vec2::new(w, 20.), |ui| {
                                        ui.add(
                                            egui::Label::new(medium_text(&name, 14.)).truncate(),
                                        )
                                        .on_hover_text(&name);
                                    });
                                }
                                tag_pill(ui, "本机", PURPLE, Color32::WHITE);
                                if let Some((pct, charging)) = crate::battery::local() {
                                    battery_inline_pill(ui, pct, charging);
                                }
                            });
                            let os = if self.is_mac_ui() { "macOS" } else { "Windows" };
                            let mut parts = Vec::new();
                            if let Some(model) = model {
                                parts.push(model.name.clone());
                            }
                            parts.push(os.to_owned());
                            let computer = crate::device_model::computer_name();
                            if computer != name {
                                parts.push(format!("电脑名 {computer}"));
                            }
                            {
                                let detail = parts.join(" · ");
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&detail).size(12.).color(muted()),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(detail);
                            }
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if compact_button(ui, if editing { "完成" } else { "重命名" }).clicked()
                            {
                                ui.ctx()
                                    .data_mut(|data| data.insert_temp(editing_id, !editing));
                            }
                        });
                    },
                );
                if editing {
                    ui.add_space(8.0);
                    editor_row(ui, "名称", |ui| {
                        let draft_id = ui.id().with("local_name_draft");
                        let mut draft = ui
                            .ctx()
                            .data_mut(|data| data.get_temp::<String>(draft_id))
                            .unwrap_or_else(|| name.clone());
                        let response = ui.add_sized(
                            [ui.available_width(), 30.0],
                            egui::TextEdit::singleline(&mut draft)
                                .char_limit(40)
                                .hint_text("例如：书房 Mac"),
                        );
                        if response.changed() {
                            ui.ctx()
                                .data_mut(|data| data.insert_temp(draft_id, draft.clone()));
                        }
                        let cancel =
                            response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape));
                        if cancel {
                            ui.ctx().data_mut(|data| data.remove::<String>(draft_id));
                            response.surrender_focus();
                        } else if response.lost_focus() {
                            ui.ctx().data_mut(|data| data.remove::<String>(draft_id));
                            let trimmed = draft.trim();
                            // 清空或改回电脑名即恢复默认（跟随电脑名）。
                            let next = (!trimmed.is_empty()
                                && trimmed != crate::device_model::computer_name())
                            .then(|| trimmed.to_owned());
                            if next != cfg.device_name {
                                cfg.device_name = next;
                                *dirty = true;
                                let name = cfg.local_display_name();
                                // 已连接时把新名字告诉对方，对方的设备列表随之更新。
                                if self.handle.status.connected() {
                                    self.handle.status.queue_name(ms_proto::DeviceName {
                                        name: crate::devices::sanitize_device_name(&name),
                                        yours: false,
                                    });
                                }
                                self.connection_notice = Some(format!(
                                    "本机名称已改为「{name}」，已连接的设备会同步看到新名字。"
                                ));
                            }
                            ui.ctx()
                                .data_mut(|data| data.insert_temp(editing_id, false));
                        }
                    });
                }
            });
    }

    /// 设备行首行：状态点、名称、标签，右侧「编辑」「连接」。返回是否切换编辑区展开。
    #[allow(clippy::too_many_arguments)]
    fn draw_device_row_header(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &mut Config,
        dirty: &mut bool,
        record: &DeviceRecord,
        selected: bool,
        open: bool,
        transferring: bool,
    ) -> bool {
        let mut toggle = false;
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 28.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 7.0;
                let (dot, _) = ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                ui.painter().circle_filled(
                    dot.center(),
                    3.5,
                    if selected { PURPLE } else { border() },
                );
                let name = ui
                    .add(
                        egui::Label::new(medium_text(&record.name, 14.5))
                            .truncate()
                            .sense(egui::Sense::click()),
                    )
                    .on_hover_text("双击编辑名称与方位");
                if name.double_clicked() && !open {
                    toggle = true;
                }
                if selected {
                    tag_pill(ui, "当前", PURPLE, Color32::WHITE);
                }
                tag_pill(
                    ui,
                    side_label(record.placement.map(|place| place.side)),
                    muted(),
                    Color32::WHITE,
                );
                if let Some((pct, charging)) = self
                    .handle
                    .status
                    .battery_for_fingerprint(&record.fingerprint)
                {
                    battery_inline_pill(ui, pct, charging);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let blocked = self.switch_blocked(&record.fingerprint);
                    let btn_label = if selected { "重连" } else { "连接" };
                    let btn_label = if blocked == Some(windows_ui::BUSY) {
                        "使用中"
                    } else {
                        btn_label
                    };
                    if ui
                        .add_enabled_ui(
                            blocked.is_none() && !transferring && record.placement.is_some(),
                            |ui| compact_button(ui, btn_label),
                        )
                        .inner
                        .on_disabled_hover_text(if let Some(reason) = blocked {
                            reason
                        } else if transferring {
                            "请先完成或取消文件传输。"
                        } else {
                            "请先在「编辑」里设置屏幕方位。"
                        })
                        .clicked()
                    {
                        self.connect_saved_device(cfg, dirty, &record.fingerprint);
                    }
                    if compact_button(ui, if open { "完成" } else { "编辑" }).clicked() {
                        toggle = true;
                    }
                });
            },
        );
        ui.add_space(2.0);
        let model = record
            .id()
            .ok()
            .and_then(|id| self.handle.status.peer_model(id.fingerprint()));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if let Some(model) = &model {
                ui.label(RichText::new(&model.name).size(12.0).color(ink()));
                ui.label(RichText::new("·").size(12.0).color(muted()));
            }
            let summary = match &record.address {
                Some(address) => RichText::new(address).monospace().size(12.0),
                None => RichText::new("局域网自动发现 · 按设备身份连接").size(12.0),
            };
            ui.label(summary.color(muted()));
        });
        toggle
    }

    /// 展开的编辑区：名称（回车/失焦即保存，Esc 还原）、方位四向切换（点已占用方向即互换）、
    /// 对齐方式（按比例 / 自定义拖拽预览）、指纹与移除配对。
    #[allow(clippy::too_many_arguments)]
    fn draw_device_editor(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &mut Config,
        dirty: &mut bool,
        record: &DeviceRecord,
        selected: bool,
        transferring: bool,
        now: f64,
        reduced_motion: bool,
    ) {
        let locked = transferring && selected;
        ui.add_space(8.0);
        let rule_y = ui.cursor().min.y;
        ui.painter().hline(
            ui.max_rect().x_range(),
            rule_y,
            Stroke::new(1.0_f32, border_subtle()),
        );
        ui.add_space(10.0);

        // —— 名称 ——
        editor_row(ui, "名称", |ui| {
            let name_id = ui.id().with("name_draft");
            let mut name = ui.ctx().data_mut(|data| {
                data.get_temp::<String>(name_id)
                    .unwrap_or_else(|| record.name.clone())
            });
            let response = ui.add_sized(
                [ui.available_width(), 30.0],
                egui::TextEdit::singleline(&mut name)
                    .char_limit(40)
                    .hint_text("例如：书房 PC"),
            );
            if response.changed() {
                ui.ctx()
                    .data_mut(|data| data.insert_temp(name_id, name.clone()));
            }
            let cancel = response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape));
            if cancel {
                ui.ctx().data_mut(|data| data.remove::<String>(name_id));
                response.surrender_focus();
            } else if response.lost_focus() {
                ui.ctx().data_mut(|data| data.remove::<String>(name_id));
                let trimmed = crate::devices::sanitize_device_name(&name);
                if trimmed.is_empty() {
                    self.form_error = Some("设备名称不能为空，已恢复原名称。".into());
                } else if cfg.devices.rename(&record.fingerprint, &trimmed) {
                    self.form_error = None;
                    *dirty = true;
                    // 名字跟着设备走：已连接就立刻推给对方；未连接则记为待同步，下次连上推送。
                    if self.connected_to(record) {
                        self.handle.status.queue_name(ms_proto::DeviceName {
                            name: trimmed.clone(),
                            yours: true,
                        });
                        self.connection_notice =
                            Some(format!("已重命名为「{trimmed}」，正在同步给对方。"));
                    } else {
                        self.connection_notice =
                            Some(format!("已重命名为「{trimmed}」，下次连接时同步给对方。"));
                    }
                }
            }
        });
        ui.add_space(8.0);

        // —— 方位 ——
        const SIDES: [Edge; 4] = [Edge::Left, Edge::Top, Edge::Right, Edge::Bottom];
        let owner_of = |side: Edge| {
            cfg.devices
                .records
                .iter()
                .find(|other| {
                    other.fingerprint != record.fingerprint
                        && other.placement.is_some_and(|place| place.side == side)
                })
                .map(|other| other.name.clone())
        };
        let owners: Vec<Option<String>> = SIDES.iter().map(|side| owner_of(*side)).collect();
        let current_side = record.placement.map(|place| place.side);
        editor_row(ui, "方位", |ui| {
            ui.horizontal(|ui| {
                let marked: Vec<bool> = owners.iter().map(Option::is_some).collect();
                let selected_idx =
                    current_side.and_then(|side| SIDES.iter().position(|s| *s == side));
                let clicked = ui
                    .add_enabled_ui(!locked, |ui| {
                        draw_segmented_pill_with(
                            ui,
                            &mut self.motion.device_side_pill,
                            &["左", "上", "右", "下"],
                            selected_idx,
                            &marked,
                            Vec2::new(34.0, 26.0),
                            now,
                            reduced_motion,
                        )
                    })
                    .inner;
                if let Some(idx) = clicked.filter(|idx| Some(*idx) != selected_idx) {
                    let side = SIDES[idx];
                    if owners[idx].is_some() {
                        self.swap_saved_device_side(cfg, dirty, &record.fingerprint, side);
                    } else {
                        let offset = carry_offset(record.placement, side);
                        self.place_saved_device(
                            cfg,
                            dirty,
                            &record.fingerprint,
                            Some(DevicePlacement {
                                side,
                                offset_px: offset,
                            }),
                        );
                    }
                }
            });
            let hint = if locked {
                "文件传输期间不能调整当前设备的方位。".to_owned()
            } else if let Some(name) = owners.iter().flatten().next() {
                format!("淡色方向已有设备（如「{name}」），点它可与本设备互换位置。")
            } else {
                "另一台的屏幕在本机哪一侧，鼠标就从哪条边穿过去。".to_owned()
            };
            ui.add_space(2.0);
            ui.label(RichText::new(hint).size(11.5).color(muted()));
        });

        // —— 对齐 ——
        if let Some(placement) = record.placement {
            ui.add_space(8.0);
            editor_row(ui, "对齐", |ui| {
                let custom = placement.offset_px != 0.0;
                let screens = self.handle.status.screens();
                let local = screens.map_or((1920.0, 1080.0), |pair| pair.local);
                let peer = screens
                    .filter(|_| selected)
                    .map_or((1920.0, 1080.0), |pair| pair.peer);
                let along = |size: (f32, f32)| match placement.side {
                    Edge::Left | Edge::Right => size.1,
                    Edge::Top | Edge::Bottom => size.0,
                };
                let clicked = ui
                    .add_enabled_ui(!locked, |ui| {
                        draw_segmented_pill(
                            ui,
                            &mut self.motion.device_align_pill,
                            &["按比例", "自定义"],
                            Some(usize::from(custom)),
                            Vec2::new(64.0, 26.0),
                            now,
                            reduced_motion,
                        )
                    })
                    .inner;
                if let Some(idx) = clicked.filter(|idx| *idx != usize::from(custom)) {
                    let offset = if idx == 0 {
                        0.0
                    } else {
                        nonzero_offset(((along(local) - along(peer)) * 0.5).round() as f64)
                    };
                    self.place_saved_device(
                        cfg,
                        dirty,
                        &record.fingerprint,
                        Some(DevicePlacement {
                            offset_px: offset,
                            ..placement
                        }),
                    );
                }
                ui.add_space(6.0);
                let draft_id = ui.id().with("offset_draft");
                let shown = ui
                    .ctx()
                    .data_mut(|data| data.get_temp::<f64>(draft_id))
                    .unwrap_or(placement.offset_px);
                let outcome =
                    alignment_preview(ui, placement.side, local, peer, shown, custom && !locked);
                match outcome {
                    PreviewDrag::Dragging(offset) => {
                        ui.ctx().data_mut(|data| data.insert_temp(draft_id, offset));
                    }
                    PreviewDrag::Released(offset) => {
                        ui.ctx().data_mut(|data| data.remove::<f64>(draft_id));
                        self.place_saved_device(
                            cfg,
                            dirty,
                            &record.fingerprint,
                            Some(DevicePlacement {
                                offset_px: offset,
                                ..placement
                            }),
                        );
                    }
                    PreviewDrag::Idle => {}
                }
                let estimate = screens.is_none() || !selected;
                let text = if !custom {
                    "整条边按比例对应：从本机边缘任意位置穿过，都落在另一台的同一相对位置。"
                        .to_owned()
                } else {
                    let dir = match placement.side {
                        Edge::Left | Edge::Right => ("下移", "上移"),
                        Edge::Top | Edge::Bottom => ("右移", "左移"),
                    };
                    let edge = match placement.side {
                        Edge::Left | Edge::Right => "顶端",
                        Edge::Top | Edge::Bottom => "左端",
                    };
                    if shown.abs() <= 1.0 {
                        format!("拖动预览里另一台的屏幕调整位置 · 两屏{edge}对齐")
                    } else {
                        let (word, value) = if shown > 0.0 {
                            (dir.0, shown)
                        } else {
                            (dir.1, -shown)
                        };
                        format!(
                            "拖动预览里另一台的屏幕调整位置 · 另一台比本机{edge}{word} {value:.0} 像素"
                        )
                    }
                };
                ui.add_space(4.0);
                ui.label(RichText::new(text).size(11.5).color(muted()));
                if estimate {
                    ui.label(
                        RichText::new("尚未与这台设备连接过，屏幕比例按 1920×1080 预估。")
                            .size(11.0)
                            .color(muted().gamma_multiply(0.8)),
                    );
                }
            });
        }
        ui.add_space(10.0);

        // —— 指纹与移除 ——
        let forget_id = ui.id().with("forget_saved_device");
        let confirming = ui
            .ctx()
            .data_mut(|data| data.get_temp::<bool>(forget_id).unwrap_or(false));
        let fp_preview = record.fingerprint.chars().take(16).collect::<String>();
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 28.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                if compact_button(ui, "复制指纹")
                    .on_hover_text(format!("SHA-256: {fp_preview}…"))
                    .clicked()
                {
                    ui.ctx().copy_text(record.fingerprint.clone());
                    self.connection_notice = Some("已复制设备证书指纹".into());
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !confirming
                        && ui
                            .add_enabled_ui(!transferring, |ui| danger_button(ui, "移除配对…"))
                            .inner
                            .clicked()
                    {
                        ui.ctx().data_mut(|data| data.insert_temp(forget_id, true));
                    }
                });
            },
        );
        motion::animated_reveal(
            ui,
            forget_id.with("reveal"),
            confirming,
            reduced_motion,
            |ui| {
                ui.add_space(6.0);
                ui.label(
                    RichText::new("将暂停连接并撤销本机配对，另一端需分别移除。")
                        .size(12.0)
                        .color(AMBER),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled_ui(!transferring, |ui| danger_button(ui, "确认移除"))
                        .inner
                        .clicked()
                    {
                        self.forget_saved_device(cfg, dirty, &record.fingerprint);
                        ui.ctx().data_mut(|data| data.remove::<bool>(forget_id));
                    }
                    if compact_button(ui, "取消").clicked() {
                        ui.ctx().data_mut(|data| data.remove::<bool>(forget_id));
                    }
                });
            },
        );
    }

    /// 把设备移到已被占用的方向：两台设备互换方位（各自保留对齐偏移）。
    fn swap_saved_device_side(
        &mut self,
        cfg: &mut Config,
        dirty: &mut bool,
        fingerprint: &str,
        side: Edge,
    ) {
        let Some(record) = cfg.devices.record(fingerprint).cloned() else {
            return;
        };
        let Some(other) = cfg
            .devices
            .records
            .iter()
            .find(|other| {
                other.fingerprint != record.fingerprint
                    && other.placement.is_some_and(|place| place.side == side)
            })
            .cloned()
        else {
            return;
        };
        let active = cfg.devices.active_target.clone();
        let other_active = cfg
            .devices
            .active()
            .is_some_and(|a| a.fingerprint == other.fingerprint);
        if record.placement.is_none() && other_active {
            self.form_error = Some(format!(
                "「{}」是当前连接设备，请先给本设备设置一个空闲方向。",
                other.name
            ));
            return;
        }
        if transfers::center().has_active()
            && cfg.devices.active().is_some_and(|a| {
                a.fingerprint == record.fingerprint || a.fingerprint == other.fingerprint
            })
        {
            self.form_error = Some("请先完成或取消文件传输，再更改当前设备的方位。".into());
            return;
        }
        let mut next = cfg.clone();
        let other_offset = record
            .placement
            .map_or(0.0, |place| carry_offset(other.placement, place.side));
        let result = next
            .devices
            .set_placement(&other.fingerprint, None)
            .and_then(|()| {
                next.devices.set_placement(
                    &record.fingerprint,
                    Some(DevicePlacement {
                        side,
                        offset_px: carry_offset(record.placement, side),
                    }),
                )
            })
            .and_then(|()| {
                next.devices.set_placement(
                    &other.fingerprint,
                    record.placement.map(|place| DevicePlacement {
                        side: place.side,
                        offset_px: other_offset,
                    }),
                )
            });
        if let Err(error) = result {
            self.form_error = Some(error);
            return;
        }
        // 先置空再放回会清掉当前目标，这里恢复原选择并同步当前方位。
        next.devices.active_target = active;
        if let Some(placement) = next.devices.active().and_then(|a| a.placement) {
            next.side = side_key(placement.side).into();
            next.display_offset = placement.offset_px;
        }
        *cfg = next;
        *dirty = true;
        self.form_error = None;
        self.connection_notice = Some(format!("已与「{}」互换位置", other.name));
    }

    /// 「附近的设备」：同一局域网里正在广播的 Fesilent Mouse。只用于展示与选择；
    /// 连接仍走已配对校验或两端核对配对码。
    /// 附近还没有配对保存的设备数（决定首页是否显示「附近未配对的设备」）。
    pub(super) fn unpaired_nearby_count(&self, cfg: &Config) -> usize {
        self.handle
            .status
            .nearby()
            .iter()
            .filter(|p| {
                p.device_id.is_empty()
                    || !cfg
                        .devices
                        .records
                        .iter()
                        .any(|r| r.fingerprint.starts_with(&p.device_id))
            })
            .count()
    }

    pub(super) fn draw_nearby_devices(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &mut Config,
        dirty: &mut bool,
    ) {
        let running = self.handle.is_running();
        let peers = self.handle.status.nearby();
        let transferring = transfers::center().has_active();
        let connected_fp = self
            .handle
            .status
            .connected()
            .then(|| self.handle.status.peer_fingerprint())
            .flatten()
            .map(|fp| ms_core::topology::DeviceId::from_fingerprint(fp).to_string());
        let pair_target = self.handle.status.pair_target();
        // 当前连接 → 已配对 → 可连接 → 使用中，同组按名称。
        let mut peers = peers;
        {
            peers.retain(|p| {
                p.device_id.is_empty()
                    || !cfg
                        .devices
                        .records
                        .iter()
                        .any(|r| r.fingerprint.starts_with(&p.device_id))
            });
        }
        peers.sort_by_key(|peer| {
            let current = connected_fp
                .as_deref()
                .is_some_and(|fp| fp.starts_with(&peer.device_id));
            let paired = cfg
                .devices
                .records
                .iter()
                .any(|r| r.fingerprint.starts_with(&peer.device_id));
            (!current, !paired, peer.busy, peer.name.clone())
        });
        card(ui, "", "", |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 30.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(medium_text("附近未配对的设备", 16.0));
                    tag_pill(ui, &format!("{} 台", peers.len()), muted(), track());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (text, color) = if running {
                            ("正在局域网中搜索", GREEN)
                        } else {
                            ("启用互控后开始搜索", muted())
                        };
                        ui.label(RichText::new(text).size(12.0).color(color));
                        let (dot, _) =
                            ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                        let pulse = if running {
                            let t = ui.ctx().input(|i| i.time);
                            // Windows：圆点完全滚出裁剪区时不为它唤醒整个设置窗口。
                            // 仍按绝对时间计算相位，重新可见时立即接续。留出抗锯齿边缘。
                            if ui.is_rect_visible(dot.expand(1.0)) {
                                ui.ctx()
                                    .request_repaint_after(std::time::Duration::from_millis(60));
                            }
                            0.55 + 0.45 * ((t * 2.4).sin() as f32 * 0.5 + 0.5)
                        } else {
                            1.0
                        };
                        ui.painter()
                            .circle_filled(dot.center(), 3.5, color.gamma_multiply(pulse));
                    });
                },
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new({
                    "在两台电脑上打开 Fesilent Mouse，选择配对并核对配对码。"
                })
                .size(12.5)
                .color(muted()),
            );
            ui.add_space(10.0);
            if peers.is_empty() {
                surface_well(ui, |ui| {
                    ui.label(
                        RichText::new(if running {
                            "尚未发现未配对设备。可在高级连接与配对里填写 IP。"
                        } else {
                            "点上方“添加设备”开始搜索。"
                        })
                        .size(12.5)
                        .color(muted()),
                    );
                });
                return;
            }
            for peer in &peers {
                let record = cfg
                    .devices
                    .records
                    .iter()
                    .find(|r| r.fingerprint.starts_with(&peer.device_id))
                    .cloned();
                let is_current = connected_fp
                    .as_deref()
                    .is_some_and(|fp| fp.starts_with(&peer.device_id));
                let pairing_this = pair_target.as_deref() == Some(peer.device_id.as_str());
                ui.push_id(&peer.device_id, |ui| {
                    egui::Frame::new()
                        .fill(if is_current {
                            purple_wash()
                        } else {
                            surface_subtle()
                        })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if is_current {
                                purple_border()
                            } else {
                                border_subtle()
                            },
                        ))
                        .corner_radius(12)
                        .inner_margin(egui::Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), 40.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    let form = peer.form.map_or(
                                        crate::device_model::DeviceForm::Display,
                                        crate::device_model::DeviceForm::from_code,
                                    );
                                    device_glyph(ui, form, is_current);
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 2.0;
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            let name = if peer.name.is_empty() {
                                                "Fesilent Mouse"
                                            } else {
                                                peer.name.as_str()
                                            };
                                            ui.add(
                                                egui::Label::new(medium_text(name, 14.0))
                                                    .truncate(),
                                            );
                                            if is_current {
                                                tag_pill(ui, "当前连接", PURPLE, Color32::WHITE);
                                            } else if peer.busy {
                                                tag_pill(ui, "使用中", AMBER, Color32::WHITE);
                                            }
                                            if peer.proto_ver != ms_proto::PROTO_VER {
                                                tag_pill(ui, "版本不同", AMBER, Color32::WHITE);
                                            }
                                            if record.is_some() {
                                                tag_pill(ui, "已配对", GREEN, Color32::WHITE);
                                            } else if pairing_this {
                                                tag_pill(ui, "等待配对", PURPLE, Color32::WHITE);
                                            } else {
                                                tag_pill(ui, "未配对", muted(), Color32::WHITE);
                                            }
                                            if let Some((pct, charging)) = peer.battery {
                                                battery_inline_pill(ui, pct, charging);
                                            }
                                        });
                                        ui.label(
                                            RichText::new(nearby_summary(peer))
                                                .size(12.0)
                                                .color(muted()),
                                        );
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        self.nearby_action(
                                            ui,
                                            cfg,
                                            dirty,
                                            peer,
                                            record.as_ref(),
                                            is_current,
                                            pairing_this,
                                            transferring || !running,
                                        );
                                    });
                                },
                            );
                        });
                    ui.add_space(6.0);
                });
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn nearby_action(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &mut Config,
        dirty: &mut bool,
        peer: &ms_net::PeerInfo,
        record: Option<&DeviceRecord>,
        is_current: bool,
        pairing_this: bool,
        blocked: bool,
    ) {
        if is_current {
            ui.label(RichText::new("已连接").size(12.5).color(PURPLE));
            return;
        }
        let blocked_reason = if !self.handle.is_running() {
            Some("先启用互控。")
        } else if blocked {
            Some("请先完成或取消文件传输。")
        } else if peer.proto_ver != ms_proto::PROTO_VER {
            Some("两台电脑上的软件版本不同，请都更新到最新版。")
        } else if peer.busy {
            Some("这台电脑正在与其他设备互控，结束后再试。")
        } else {
            None
        };
        match record {
            Some(record) => {
                let reason = blocked_reason.or_else(|| {
                    record
                        .placement
                        .is_none()
                        .then_some("先在「我的设备」里为它设置屏幕方位。")
                });
                if ui
                    .add_enabled_ui(reason.is_none(), |ui| compact_button(ui, "连接"))
                    .inner
                    .on_disabled_hover_text(reason.unwrap_or_default())
                    .clicked()
                {
                    let fingerprint = record.fingerprint.clone();
                    self.connect_saved_device(cfg, dirty, &fingerprint);
                }
            }
            None if pairing_this => {
                if compact_button(ui, "取消配对").clicked() {
                    self.handle.status.allow_add_device(false);
                    self.connection_notice = Some("已取消配对。".into());
                }
            }
            None => {
                if ui
                    .add_enabled_ui(blocked_reason.is_none(), |ui| compact_button(ui, "配对"))
                    .inner
                    .on_disabled_hover_text(blocked_reason.unwrap_or_default())
                    .on_hover_text(
                        "在另一台电脑的「附近的设备」里也点「配对」，然后核对两端的 6 位配对码。",
                    )
                    .clicked()
                {
                    self.add_saved_device(cfg, dirty);
                    self.handle
                        .status
                        .set_pair_target(Some(peer.device_id.clone()));
                    let name = if peer.name.is_empty() {
                        "这台电脑"
                    } else {
                        peer.name.as_str()
                    };
                    self.connection_notice = Some(format!(
                        "正在与「{name}」配对：请在那台电脑的「附近的设备」里也点「配对」，再核对两端配对码。"
                    ));
                }
            }
        }
    }

    pub(in crate::ui) fn connect_saved_device(
        &mut self,
        cfg: &mut Config,
        dirty: &mut bool,
        fingerprint: &str,
    ) {
        if let Some(reason) = self.switch_blocked(fingerprint) {
            self.form_error = Some(reason.into());
            return;
        }
        let mut next = cfg.clone();
        if let Err(error) = next.devices.select(fingerprint) {
            self.form_error = Some(error);
            return;
        }
        let Some(record) = next.devices.active().cloned() else {
            return;
        };
        let Some(placement) = record.placement else {
            return;
        };
        next.connect = record.address;
        next.side = side_key(placement.side).into();
        next.display_offset = placement.offset_px;
        if !self.store_config(&next) {
            return;
        }
        *cfg = next;
        *dirty = false;
        self.peer_ip = cfg.connect.clone().unwrap_or_default();
        self.manual_connection = cfg.connect.is_some();
        self.handle.stop();
        self.handle.status.allow_add_device(false);
        self.handle.status.clear_error();
        self.handle.start();
        self.form_error = None;
        self.connection_notice = Some(format!("正在连接 {}。", record.name));
    }

    fn place_saved_device(
        &mut self,
        cfg: &mut Config,
        dirty: &mut bool,
        fingerprint: &str,
        placement: Option<DevicePlacement>,
    ) {
        let selected = cfg
            .devices
            .active()
            .is_some_and(|record| record.fingerprint == fingerprint);
        let mut next = cfg.clone();
        if let Err(error) = next.devices.set_placement(fingerprint, placement) {
            self.form_error = Some(error);
            return;
        }
        if selected {
            if let Some(placement) = placement {
                next.side = side_key(placement.side).into();
                next.display_offset = placement.offset_px;
            } else {
                next.connect = None;
                if !self.store_config(&next) {
                    return;
                }
                self.handle.stop();
                self.handle.status.allow_add_device(false);
                self.manual_connection = false;
                self.peer_ip.clear();
            }
        }
        *cfg = next;
        *dirty = !selected || placement.is_some();
        self.form_error = None;
    }

    fn add_saved_device(&mut self, cfg: &mut Config, dirty: &mut bool) {
        if transfers::center().has_active() {
            self.form_error = Some("请先完成或取消文件传输，再添加设备。".into());
            return;
        }
        let mut next = cfg.clone();
        next.devices.select_local();
        next.connect = None;
        self.handle.stop();
        if !self.store_config(&next) {
            return;
        }
        *cfg = next;
        *dirty = false;
        self.manual_connection = false;
        self.peer_ip.clear();
        self.handle.status.allow_add_device(true);
        self.handle.status.clear_error();
        self.handle.start();
        self.form_error = None;
        self.connection_notice = Some("正在查找新设备，请在另一台电脑启用互控。".into());
    }

    fn forget_saved_device(&mut self, cfg: &mut Config, _dirty: &mut bool, fingerprint: &str) {
        if transfers::center().has_active() || self.pending_forget_device.is_some() {
            self.form_error = Some("请先完成文件传输或当前设备操作。".into());
            return;
        }
        let Some(record) = cfg.devices.record(fingerprint) else {
            return;
        };
        let id = match record.id() {
            Ok(id) => id,
            Err(error) => {
                self.form_error = Some(error);
                return;
            }
        };
        if self.ui_preview {
            self.connection_notice = Some("预览模式：未撤销实际设备信任。".into());
            return;
        }
        // 撤销成功后才在主线程删除清单；写信任失败仍保留记录供重试。
        self.pending_forget_device = Some(fingerprint.to_owned());
        self.handle.status.allow_add_device(false);
        self.handle.forget_device(id.fingerprint());
        self.form_error = None;
        self.connection_notice = Some("正在移除本机的设备配对。".into());
    }
}

/// 附近设备第二行：型号 · 系统 · 地址。
fn nearby_summary(peer: &ms_net::PeerInfo) -> String {
    let mut parts = Vec::new();
    parts.extend(peer.model.clone());
    match peer.os.as_deref() {
        Some("macos") => parts.push("macOS".to_owned()),
        Some("windows") => parts.push("Windows".to_owned()),
        _ => {}
    }
    if let Some(addr) = peer.addrs.first() {
        parts.push(addr.to_string());
    }
    parts.join(" · ")
}

/// 列表里的小号设备外观图标（与工作区同一套外观分类）。
fn device_glyph(ui: &mut egui::Ui, form: crate::device_model::DeviceForm, active: bool) {
    use crate::device_model::DeviceForm;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(34.0, 30.0), egui::Sense::hover());
    let painter = ui.painter();
    let line = if active {
        PURPLE
    } else {
        Color32::from_rgb(150, 158, 178)
    };
    let stroke = Stroke::new(1.4_f32, line);
    let c = rect.center();
    match form {
        DeviceForm::Laptop => {
            let screen =
                egui::Rect::from_center_size(c - Vec2::new(0.0, 3.0), Vec2::new(22.0, 14.0));
            painter.rect_stroke(screen, 2.5, stroke, egui::StrokeKind::Inside);
            painter.line_segment(
                [
                    egui::pos2(screen.left() - 4.0, screen.bottom() + 3.0),
                    egui::pos2(screen.right() + 4.0, screen.bottom() + 3.0),
                ],
                Stroke::new(2.0_f32, line),
            );
        }
        DeviceForm::AllInOne => {
            let screen =
                egui::Rect::from_center_size(c - Vec2::new(0.0, 4.0), Vec2::new(22.0, 16.0));
            painter.rect_stroke(screen, 2.5, stroke, egui::StrokeKind::Inside);
            painter.line_segment(
                [
                    egui::pos2(screen.left(), screen.bottom() - 4.0),
                    egui::pos2(screen.right(), screen.bottom() - 4.0),
                ],
                Stroke::new(1.0_f32, line),
            );
            painter.line_segment(
                [
                    screen.center_bottom(),
                    screen.center_bottom() + Vec2::new(0.0, 5.0),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    screen.center_bottom() + Vec2::new(-5.0, 5.0),
                    screen.center_bottom() + Vec2::new(5.0, 5.0),
                ],
                stroke,
            );
        }
        _ => {
            let shift = if matches!(form, DeviceForm::CompactDesktop | DeviceForm::Tower) {
                -4.0
            } else {
                0.0
            };
            let screen =
                egui::Rect::from_center_size(c + Vec2::new(shift, -4.0), Vec2::new(20.0, 14.0));
            painter.rect_stroke(screen, 2.5, stroke, egui::StrokeKind::Inside);
            painter.line_segment(
                [
                    screen.center_bottom(),
                    screen.center_bottom() + Vec2::new(0.0, 4.0),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    screen.center_bottom() + Vec2::new(-5.0, 4.0),
                    screen.center_bottom() + Vec2::new(5.0, 4.0),
                ],
                stroke,
            );
            match form {
                DeviceForm::CompactDesktop => {
                    let mini = egui::Rect::from_min_size(
                        egui::pos2(screen.right() + 2.0, screen.bottom()),
                        Vec2::new(9.0, 4.0),
                    );
                    painter.rect_stroke(mini, 1.5, stroke, egui::StrokeKind::Inside);
                }
                DeviceForm::Tower => {
                    let tower = egui::Rect::from_min_size(
                        egui::pos2(screen.right() + 3.0, screen.top() + 2.0),
                        Vec2::new(6.0, 16.0),
                    );
                    painter.rect_stroke(tower, 1.5, stroke, egui::StrokeKind::Inside);
                }
                _ => {}
            }
        }
    }
}

/// 编辑区一行：左侧固定宽度小标题，右侧内容。
fn editor_row(ui: &mut egui::Ui, title: &str, content: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let (label_rect, _) = ui.allocate_exact_size(Vec2::new(34.0, 28.0), egui::Sense::hover());
        ui.painter().text(
            label_rect.left_center(),
            egui::Align2::LEFT_CENTER,
            title,
            medium_font(12.5),
            muted(),
        );
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            content(ui);
        });
    });
}

/// 自定义对齐不能是 0（0 表示按比例），四舍五入后为 0 时取 1 像素。
fn nonzero_offset(offset: f64) -> f64 {
    if offset.abs() < 1.0 {
        if offset.is_sign_negative() { -1.0 } else { 1.0 }
    } else {
        offset.round()
    }
}

/// 对齐偏移的有效范围：至少保留两边较短边长 10% 的共同边，保证仍能穿越。
fn offset_range(side: Edge, local: (f32, f32), peer: (f32, f32)) -> (f64, f64) {
    let along = |size: (f32, f32)| match side {
        Edge::Left | Edge::Right => f64::from(size.1),
        Edge::Top | Edge::Bottom => f64::from(size.0),
    };
    let (l, p) = (along(local), along(peer));
    let keep = l.min(p) * 0.1;
    (-(p - keep), l - keep)
}

enum PreviewDrag {
    Idle,
    Dragging(f64),
    Released(f64),
}

/// 两块屏幕的等比缩略预览；`editable` 时可沿公共边拖动对端屏幕。
/// 偏移 0 时按比例模式居中示意。
fn alignment_preview(
    ui: &mut egui::Ui,
    side: Edge,
    local: (f32, f32),
    peer: (f32, f32),
    offset: f64,
    editable: bool,
) -> PreviewDrag {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(width, if editable { 150.0 } else { 96.0 }),
        if editable {
            egui::Sense::drag()
        } else {
            egui::Sense::hover()
        },
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(
        rect,
        10.0,
        Color32::from_rgba_unmultiplied(255, 255, 255, 120),
    );
    painter.rect_stroke(
        rect,
        10.0,
        Stroke::new(1.0_f32, border_subtle()),
        egui::StrokeKind::Inside,
    );

    let (lw, lh) = (f64::from(local.0), f64::from(local.1));
    let (pw, ph) = (f64::from(peer.0), f64::from(peer.1));
    let horizontal = matches!(side, Edge::Left | Edge::Right);
    let (lo, hi) = offset_range(side, local, peer);
    let place = |off: f64| -> (f64, f64) {
        let cross = if off == 0.0 {
            if horizontal {
                (lh - ph) * 0.5
            } else {
                (lw - pw) * 0.5
            }
        } else {
            off
        };
        match side {
            Edge::Right => (lw, cross),
            Edge::Left => (-pw, cross),
            Edge::Bottom => (cross, lh),
            Edge::Top => (cross, -ph),
        }
    };
    // 可拖动时把范围两端算进包围盒，拖到极限时预览也不出界。
    let mut min = (0.0_f64, 0.0_f64);
    let mut max = (lw, lh);
    let extents: &[f64] = if editable {
        &[lo, hi, offset]
    } else {
        &[offset]
    };
    for &off in extents {
        let (x, y) = place(off);
        min = (min.0.min(x), min.1.min(y));
        max = (max.0.max(x + pw), max.1.max(y + ph));
    }
    let inner = rect.shrink(10.0);
    let scale = (f64::from(inner.width()) / (max.0 - min.0))
        .min(f64::from(inner.height()) / (max.1 - min.1));
    let span = egui::vec2(
        ((max.0 - min.0) * scale) as f32,
        ((max.1 - min.1) * scale) as f32,
    );
    let origin = inner.center() - span * 0.5;
    let to_screen = |x: f64, y: f64, w: f64, h: f64| {
        egui::Rect::from_min_size(
            origin + egui::vec2(((x - min.0) * scale) as f32, ((y - min.1) * scale) as f32),
            egui::vec2((w * scale) as f32, (h * scale) as f32),
        )
    };

    let mut current = offset;
    let mut outcome = PreviewDrag::Idle;
    if editable && (response.dragged() || response.drag_stopped()) {
        let delta = response.drag_delta();
        let along_delta = if horizontal { delta.y } else { delta.x };
        current = (offset + f64::from(along_delta) / scale).clamp(lo, hi);
        current = nonzero_offset(current);
        outcome = if response.drag_stopped() {
            PreviewDrag::Released(current)
        } else {
            PreviewDrag::Dragging(current)
        };
    }

    let local_rect = to_screen(0.0, 0.0, lw, lh);
    painter.rect_filled(local_rect, 4.0, Color32::from_rgb(234, 238, 246));
    painter.rect_stroke(
        local_rect,
        4.0,
        Stroke::new(1.0_f32, Color32::from_rgb(198, 205, 220)),
        egui::StrokeKind::Inside,
    );
    painter.text(
        local_rect.center(),
        egui::Align2::CENTER_CENTER,
        "本机",
        FontId::proportional(11.0),
        muted(),
    );
    let (px, py) = place(current);
    let peer_rect = to_screen(px, py, pw, ph);
    let hot = editable && (response.hovered() || response.dragged());
    painter.rect_filled(
        peer_rect,
        4.0,
        PURPLE.gamma_multiply(if hot { 0.16 } else { 0.10 }),
    );
    painter.rect_stroke(
        peer_rect,
        4.0,
        Stroke::new(if hot { 1.6_f32 } else { 1.2_f32 }, PURPLE),
        egui::StrokeKind::Inside,
    );
    painter.text(
        peer_rect.center(),
        egui::Align2::CENTER_CENTER,
        "对端",
        medium_font(11.0),
        PURPLE,
    );
    // 公共边高亮：真正可穿越的那一段
    let shared = local_rect.intersect(peer_rect.expand(1.0));
    if shared.is_positive() {
        let seg = if horizontal {
            let x = if side == Edge::Right {
                local_rect.right()
            } else {
                local_rect.left()
            };
            [egui::pos2(x, shared.top()), egui::pos2(x, shared.bottom())]
        } else {
            let y = if side == Edge::Bottom {
                local_rect.bottom()
            } else {
                local_rect.top()
            };
            [egui::pos2(shared.left(), y), egui::pos2(shared.right(), y)]
        };
        painter.line_segment(seg, Stroke::new(3.0_f32, PURPLE));
    }
    if editable {
        response.on_hover_cursor(if horizontal {
            egui::CursorIcon::ResizeVertical
        } else {
            egui::CursorIcon::ResizeHorizontal
        });
    }
    outcome
}

/// 换方向时沿用原偏移仅限同一轴（左右↔左右、上下↔上下）；换轴后偏移含义不同，回到按比例。
fn carry_offset(previous: Option<DevicePlacement>, side: Edge) -> f64 {
    let vertical = |edge: Edge| matches!(edge, Edge::Top | Edge::Bottom);
    previous
        .filter(|place| vertical(place.side) == vertical(side))
        .map_or(0.0, |place| place.offset_px)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 同轴换向保留偏移_换轴回到按比例() {
        let right = Some(DevicePlacement {
            side: Edge::Right,
            offset_px: 120.0,
        });
        assert_eq!(carry_offset(right, Edge::Left), 120.0);
        assert_eq!(carry_offset(right, Edge::Top), 0.0);
        assert_eq!(carry_offset(None, Edge::Left), 0.0);
    }

    #[test]
    fn 自定义偏移不会落到零() {
        assert_eq!(nonzero_offset(0.0), 1.0);
        assert_eq!(nonzero_offset(-0.4), -1.0);
        assert_eq!(nonzero_offset(57.6), 58.0);
    }

    #[test]
    fn 偏移范围保留共同边() {
        let (lo, hi) = offset_range(Edge::Right, (1920.0, 1080.0), (2560.0, 1440.0));
        assert_eq!(lo, -(1440.0 - 108.0));
        assert_eq!(hi, 1080.0 - 108.0);
    }
}
