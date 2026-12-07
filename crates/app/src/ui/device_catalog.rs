//! 已保存设备的本地管理；清单记录不代表设备在线。

use super::*;
use crate::devices::DevicePlacement;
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
                        &format!("{} 台", cfg.devices.records.len()),
                        MUTED,
                        TRACK,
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
                    });
                },
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new("点击设备即可切换连接目标，展开下方可编辑名称与方位。")
                    .size(12.5)
                    .color(MUTED),
            );
            ui.add_space(10.0);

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
                            .color(MUTED.gamma_multiply(empty_alpha)),
                    );
                });
            }

            let records = cfg.devices.records.clone();
            let mut active_keys = Vec::with_capacity(records.len());
            for (row_idx, record) in records.into_iter().enumerate() {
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
                            egui::Frame::new()
                                .fill(if selected {
                                    PURPLE_WASH
                                } else {
                                    SURFACE_SUBTLE
                                })
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if selected {
                                        PURPLE_BORDER
                                    } else {
                                        BORDER_SUBTLE
                                    },
                                ))
                                .corner_radius(12)
                                .inner_margin(egui::Margin::symmetric(12, 10))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    // 第 1 行：左（状态点 + 名称 + 胶囊标签），右（紧凑连接按钮）
                                    ui.allocate_ui_with_layout(
                                        Vec2::new(ui.available_width(), 28.0),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 7.0;
                                            let (dot, _) = ui.allocate_exact_size(
                                                Vec2::splat(8.0),
                                                egui::Sense::hover(),
                                            );
                                            ui.painter().circle_filled(
                                                dot.center(),
                                                3.5,
                                                if selected { PURPLE } else { BORDER },
                                            );
                                            ui.label(medium_text(&record.name, 14.5));
                                            if selected {
                                                tag_pill(ui, "当前", PURPLE, Color32::WHITE);
                                            }
                                            tag_pill(
                                                ui,
                                                side_label(
                                                    record.placement.map(|place| place.side),
                                                ),
                                                MUTED,
                                                Color32::WHITE,
                                            );
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    let btn_label =
                                                        if selected { "重连" } else { "连接" };
                                                    if ui
                                                        .add_enabled_ui(
                                                            !transferring
                                                                && record.placement.is_some(),
                                                            |ui| compact_button(ui, btn_label),
                                                        )
                                                        .inner
                                                        .on_disabled_hover_text(if transferring {
                                                            "请先完成或取消文件传输。"
                                                        } else {
                                                            "请先在下方设置屏幕方位。"
                                                        })
                                                        .clicked()
                                                    {
                                                        self.connect_saved_device(
                                                            cfg,
                                                            dirty,
                                                            &record.fingerprint,
                                                        );
                                                    }
                                                },
                                            );
                                        },
                                    );
                                    // 第 2 行：连接方式摘要
                                    ui.add_space(2.0);
                                    if let Some(address) = &record.address {
                                        ui.label(
                                            RichText::new(address)
                                                .monospace()
                                                .size(12.0)
                                                .color(MUTED),
                                        );
                                    } else {
                                        ui.label(
                                            RichText::new("局域网自动发现 · 按设备身份连接")
                                                .size(12.0)
                                                .color(MUTED),
                                        );
                                    }
                                    ui.add_space(4.0);
                                    // 第 3 行：精简扁平的编辑折叠区（去掉二层嵌套折叠）
                                    motion::animated_collapsing(
                                        ui,
                                        ui.id().with("saved_device_settings"),
                                        "编辑名称与方位",
                                        false,
                                        None,
                                        reduced_motion,
                                        |ui| {
                                            ui.add_space(2.0);
                                            let name_id = ui.id().with("name_draft");
                                            let mut name = ui.ctx().data_mut(|data| {
                                                data.get_temp::<String>(name_id)
                                                    .unwrap_or_else(|| record.name.clone())
                                            });
                                            let edited = name.trim() != record.name;
                                            let save_w = 64.0;
                                            let input_w =
                                                (ui.available_width() - save_w - 8.0).max(120.0);
                                            ui.allocate_ui_with_layout(
                                                Vec2::new(ui.available_width(), 32.0),
                                                Layout::left_to_right(Align::Center),
                                                |ui| {
                                                    let changed = ui
                                                        .add_sized(
                                                            [input_w, 32.0],
                                                            egui::TextEdit::singleline(&mut name)
                                                                .char_limit(80)
                                                                .hint_text("设备名称，例如：书房 PC"),
                                                        )
                                                        .changed();
                                                    if changed {
                                                        ui.ctx().data_mut(|data| {
                                                            data.insert_temp(name_id, name.clone())
                                                        });
                                                    }
                                                    if ui
                                                        .add_enabled_ui(edited, |ui| {
                                                            compact_button(ui, "保存")
                                                        })
                                                        .inner
                                                        .clicked()
                                                    {
                                                        if name.trim().is_empty() {
                                                            self.form_error =
                                                                Some("设备名称不能为空。".into());
                                                        } else if let Some(saved) = cfg
                                                            .devices
                                                            .records
                                                            .iter_mut()
                                                            .find(|saved| {
                                                                saved.fingerprint
                                                                    == record.fingerprint
                                                            })
                                                        {
                                                            saved.name = name.trim().to_string();
                                                            ui.ctx().data_mut(|data| {
                                                                data.remove::<String>(name_id)
                                                            });
                                                            self.form_error = None;
                                                            *dirty = true;
                                                        }
                                                    }
                                                },
                                            );
                                            ui.add_space(6.0);
                                            // 方位与沿边偏移同行排布
                                            ui.horizontal_wrapped(|ui| {
                                                ui.label(
                                                    RichText::new("方位").size(12.5).color(MUTED),
                                                );
                                                let mut side =
                                                    record.placement.map(|place| place.side);
                                                let previous_side = side;
                                                egui::ComboBox::from_id_salt("saved_device_side")
                                                    .width(84.0)
                                                    .selected_text(side_label(side))
                                                    .show_ui(ui, |ui| {
                                                        for option in [
                                                            None,
                                                            Some(Edge::Left),
                                                            Some(Edge::Right),
                                                            Some(Edge::Top),
                                                            Some(Edge::Bottom),
                                                        ] {
                                                            ui.selectable_value(
                                                                &mut side,
                                                                option,
                                                                side_label(option),
                                                            );
                                                        }
                                                    });
                                                if side != previous_side {
                                                    let placement = side.map(|side| {
                                                        DevicePlacement {
                                                            side,
                                                            offset_px: record.placement.map_or(
                                                                0.0,
                                                                |place| place.offset_px,
                                                            ),
                                                        }
                                                    });
                                                    if transferring && selected {
                                                        self.form_error = Some(
                                                            "请先完成或取消文件传输，再更改当前设备的方位。"
                                                                .into(),
                                                        );
                                                    } else {
                                                        self.place_saved_device(
                                                            cfg,
                                                            dirty,
                                                            &record.fingerprint,
                                                            placement,
                                                        );
                                                    }
                                                }
                                                if let Some(placement) = record.placement {
                                                    ui.add_space(4.0);
                                                    ui.label(
                                                        RichText::new("偏移")
                                                            .size(12.5)
                                                            .color(MUTED),
                                                    );
                                                    let mut offset = placement.offset_px;
                                                    if ui
                                                        .add_enabled(
                                                            !transferring || !selected,
                                                            egui::DragValue::new(&mut offset)
                                                                .speed(5.0)
                                                                .range(-100_000.0..=100_000.0)
                                                                .suffix(" px"),
                                                        )
                                                        .on_hover_text(
                                                            "0 为按比例对齐；非零按实际像素对齐，向下或向右为正。",
                                                        )
                                                        .changed()
                                                    {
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
                                                }
                                            });
                                            ui.add_space(6.0);
                                            // 底部操作条：左复制证书指纹，右移除配对
                                            let forget_id = ui.id().with("forget_saved_device");
                                            let confirming = ui.ctx().data_mut(|data| {
                                                data.get_temp::<bool>(forget_id).unwrap_or(false)
                                            });
                                            let fp_preview = record
                                                .fingerprint
                                                .chars()
                                                .take(16)
                                                .collect::<String>();
                                            ui.allocate_ui_with_layout(
                                                Vec2::new(ui.available_width(), 28.0),
                                                Layout::left_to_right(Align::Center),
                                                |ui| {
                                                    if compact_button(ui, "复制指纹")
                                                        .on_hover_text(format!(
                                                            "SHA-256: {fp_preview}…"
                                                        ))
                                                        .clicked()
                                                    {
                                                        ui.ctx()
                                                            .copy_text(record.fingerprint.clone());
                                                        self.connection_notice =
                                                            Some("已复制设备证书指纹".into());
                                                    }
                                                    ui.with_layout(
                                                        Layout::right_to_left(Align::Center),
                                                        |ui| {
                                                            if !confirming
                                                                && ui
                                                                    .add_enabled_ui(
                                                                        !transferring,
                                                                        |ui| {
                                                                            danger_button(
                                                                                ui,
                                                                                "移除配对…",
                                                                            )
                                                                        },
                                                                    )
                                                                    .inner
                                                                    .clicked()
                                                            {
                                                                ui.ctx().data_mut(|data| {
                                                                    data.insert_temp(
                                                                        forget_id, true,
                                                                    )
                                                                });
                                                            }
                                                        },
                                                    );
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
                                                        RichText::new(
                                                            "将暂停连接并撤销本机配对，另一端需分别移除。",
                                                        )
                                                        .size(12.0)
                                                        .color(AMBER),
                                                    );
                                                    ui.add_space(4.0);
                                                    ui.horizontal(|ui| {
                                                        if ui
                                                            .add_enabled_ui(!transferring, |ui| {
                                                                danger_button(ui, "确认移除")
                                                            })
                                                            .inner
                                                            .clicked()
                                                        {
                                                            self.forget_saved_device(
                                                                cfg,
                                                                dirty,
                                                                &record.fingerprint,
                                                            );
                                                            ui.ctx().data_mut(|data| {
                                                                data.remove::<bool>(forget_id)
                                                            });
                                                        }
                                                        if compact_button(ui, "取消").clicked() {
                                                            ui.ctx().data_mut(|data| {
                                                                data.remove::<bool>(forget_id)
                                                            });
                                                        }
                                                    });
                                                },
                                            );
                                        },
                                    );
                                });
                            ui.add_space(6.0);
                        });
                    },
                );
            }
            if self.motion.device_list.end_frame(&active_keys) {
                ui.ctx().request_repaint();
            }
        });
    }

    fn connect_saved_device(&mut self, cfg: &mut Config, dirty: &mut bool, fingerprint: &str) {
        if transfers::center().has_active() {
            self.form_error = Some("请先完成或取消文件传输，再切换设备。".into());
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
