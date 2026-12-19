//! 共享记录页：文件传输、待发文件与剪贴板工作台（从 views.rs 拆出，F-1072）。

use super::*;

impl App {
    pub(super) fn draw_transfers(&mut self, ui: &mut egui::Ui) {
        let now = ui.ctx().input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        let (highlight_alpha, mut transfer_anim) = self
            .motion
            .progress
            .transfer_highlight_alpha(now, reduced_motion);
        let items = transfers::center().snapshot();
        let active_ids: Vec<u64> = items
            .iter()
            .filter(|item| item.phase == Phase::Active)
            .map(|item| item.id)
            .collect();
        self.motion.progress.retain_items(&active_ids);
        let active_count = active_ids.len();
        let card_resp = ui.scope(|ui| {
            card(ui, "", "", |ui| {
                // 顶部单行标题栏：左「文件传输」+状态药丸，右「打开接收目录」
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 30.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.label(medium_text("文件传输", 16.0));
                        if active_count > 0 {
                            tag_pill(ui, &format!("进行中 {active_count}"), PURPLE, purple_wash());
                        } else {
                            tag_pill(ui, "空闲", muted(), track());
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if compact_button(ui, "打开接收目录").clicked() {
                                self.open_receive_directory();
                            }
                        });
                    },
                );
                ui.add_space(2.0);
                ui.label(
                    RichText::new("复制文件后切换到另一台电脑粘贴，大于 1 GB 会在发送前确认。")
                        .size(12.5)
                        .color(muted()),
                );
                ui.add_space(10.0);

                if !items.is_empty() {
                    surface_well(ui, |ui| {
                        ui.add_space(4.0);
                        ui.label(medium_text("暂无进行中的文件传输", 13.5));
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(
                                "跨屏复制并粘贴文件后，实时进度与大文件确认会显示在这里。",
                            )
                            .size(12.5)
                            .color(muted()),
                        );
                        ui.add_space(4.0);
                    });
                }

                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        ui.add_space(8.0);
                    }
                    let direction = if item.dir == Dir::Send {
                        "发送"
                    } else {
                        "接收"
                    };
                    let highlight = matches!(item.phase, Phase::Active | Phase::Confirm);
                    egui::Frame::new()
                        .fill(if highlight {
                            purple_wash()
                        } else {
                            surface_subtle()
                        })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if highlight {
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
                                Vec2::new(ui.available_width(), 28.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 7.0;
                                    ui.label(medium_text(&item.name, 14.0));
                                    tag_pill(ui, direction, PURPLE, Color32::WHITE);
                                    tag_pill(ui, &human_size(item.total), muted(), Color32::WHITE);
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        match item.phase {
                                            Phase::Active => {
                                                if danger_button(ui, "取消传输").clicked() {
                                                    transfers::center().cancel(item.id);
                                                }
                                            }
                                            Phase::Done => {
                                                if item.dir == Dir::Recv
                                                    && compact_button(ui, "打开位置").clicked()
                                                {
                                                    self.open_receive_directory();
                                                }
                                                tag_pill(
                                                    ui,
                                                    "已完成",
                                                    GREEN,
                                                    GREEN.gamma_multiply(0.12),
                                                );
                                            }
                                            Phase::Failed => {
                                                tag_pill(
                                                    ui,
                                                    "失败",
                                                    ERROR,
                                                    ERROR.gamma_multiply(0.10),
                                                );
                                            }
                                            Phase::Cancelled => {
                                                tag_pill(ui, "已取消", muted(), track());
                                            }
                                            Phase::Confirm => {
                                                tag_pill(
                                                    ui,
                                                    "待确认",
                                                    AMBER,
                                                    AMBER.gamma_multiply(0.14),
                                                );
                                            }
                                        }
                                    });
                                },
                            );
                            match item.phase {
                                Phase::Confirm => {
                                    ui.add_space(6.0);
                                    ui.allocate_ui_with_layout(
                                        Vec2::new(ui.available_width(), 36.0),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new("大于 1 GB，确认后开始发送。")
                                                    .size(12.5)
                                                    .color(AMBER),
                                            );
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    if primary_button(ui, "确认发送").clicked()
                                                    {
                                                        transfers::center().decide(item.id, true);
                                                    }
                                                    if secondary_button(ui, "取消").clicked() {
                                                        transfers::center().decide(item.id, false);
                                                    }
                                                },
                                            );
                                        },
                                    );
                                }
                                Phase::Active => {
                                    let fraction = if item.total == 0 {
                                        0.0
                                    } else {
                                        (item.transferred as f32 / item.total as f32)
                                            .clamp(0.0, 1.0)
                                    };
                                    let (smooth_fraction, anim) = self.motion.progress.update_item(
                                        item.id,
                                        fraction,
                                        now,
                                        reduced_motion,
                                    );
                                    transfer_anim |= anim;
                                    ui.add_space(6.0);
                                    progress_bar_sleek(ui, smooth_fraction);
                                    ui.add_space(5.0);
                                    let mut text = format!(
                                        "{} / {}",
                                        human_size(item.transferred),
                                        human_size(item.total)
                                    );
                                    if item.rate_bps > 0.0 {
                                        text.push_str(&format!(
                                            " · {}/s",
                                            human_size(item.rate_bps as u64)
                                        ));
                                    }
                                    if let Some(eta) = item.eta_secs {
                                        text.push_str(&format!(" · 剩余 {}", human_secs(eta)));
                                    }
                                    ui.label(
                                        RichText::new(text).monospace().size(12.0).color(muted()),
                                    );
                                }
                                Phase::Failed => {
                                    ui.add_space(5.0);
                                    if let Some(error) = &item.error {
                                        ui.label(RichText::new(error).size(12.5).color(ERROR));
                                    }
                                    ui.label(
                                        RichText::new("检查连接后，重新复制文件并粘贴以重试。")
                                            .size(12.0)
                                            .color(muted()),
                                    );
                                }
                                Phase::Done | Phase::Cancelled => {}
                            }
                        });
                }

                let history = transfers::center().history();
                if !history.is_empty() {
                    ui.add_space(10.0);
                    let summary = format!("{} 条", history.len());
                    motion::animated_collapsing_with_summary(
                        ui,
                        ui.id().with("recent_transfers_history"),
                        "最近传输记录",
                        Some(&summary),
                        false,
                        None,
                        reduced_motion,
                        |ui| {
                            ui.add_space(4.0);
                            for (idx, item) in history.iter().enumerate() {
                                if idx > 0 {
                                    ui.add_space(6.0);
                                }
                                let (outcome, outcome_fg, outcome_bg) = match item.outcome {
                                    Phase::Done => ("完成", GREEN, GREEN.gamma_multiply(0.10)),
                                    Phase::Failed => ("失败", ERROR, ERROR.gamma_multiply(0.10)),
                                    _ => ("取消", muted(), track()),
                                };
                                let direction = if item.dir == Dir::Send {
                                    "发送"
                                } else {
                                    "接收"
                                };
                                surface_well(ui, |ui| {
                                    ui.allocate_ui_with_layout(
                                        Vec2::new(ui.available_width(), 28.0),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 7.0;
                                            ui.label(medium_text(&item.name, 13.5));
                                            tag_pill(ui, direction, muted(), Color32::WHITE);
                                            ui.label(
                                                RichText::new(format!(
                                                    "{} · {}",
                                                    human_size(item.bytes),
                                                    human_secs(item.secs)
                                                ))
                                                .size(12.0)
                                                .color(muted()),
                                            );
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    if item.dir == Dir::Recv
                                                        && item.outcome == Phase::Done
                                                        && compact_button(ui, "所在位置").clicked()
                                                    {
                                                        self.open_receive_directory();
                                                    }
                                                    tag_pill(ui, outcome, outcome_fg, outcome_bg);
                                                },
                                            );
                                        },
                                    );
                                    if let Some(error) = &item.error {
                                        ui.add_space(3.0);
                                        ui.label(RichText::new(error).size(12.0).color(ERROR));
                                    }
                                });
                            }
                        },
                    );
                }
            });
        });
        if highlight_alpha > 0.01 {
            ui.painter().rect_stroke(
                card_resp.response.rect,
                16,
                Stroke::new(2.0_f32, PURPLE.gamma_multiply(highlight_alpha * 0.7)),
                egui::StrokeKind::Inside,
            );
        }
        if transfer_anim {
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn open_receive_directory(&mut self) {
        if self.ui_preview {
            self.form_error = Some("预览模式：未打开系统文件夹。".into());
            return;
        }
        match ms_net::transfer::default_receive_dir() {
            Some(path) => {
                if let Err(error) = open_path(&path) {
                    self.form_error = Some(error);
                }
            }
            None => self.form_error = Some("暂时无法确定文件接收目录。".into()),
        }
    }

    pub(super) fn draw_sharing(&mut self, ui: &mut egui::Ui, cfg: &mut Config, dirty: &mut bool) {
        let active_transfer = transfers::center().has_active();
        {
            let now = ui.ctx().input(|input| input.time);
            let reduced = self.motion.prefers_reduced_motion(now);
            if let Some(idx) = draw_segmented_pill(
                ui,
                &mut self.motion.sharing_pill,
                &["剪贴板", "文件"],
                Some(usize::from(self.sharing_files)),
                Vec2::new(82., 26.),
                now,
                reduced,
            ) {
                self.sharing_files = idx == 1;
            }
            ui.add_space(8.0);
            if active_transfer || self.sharing_files {
                self.draw_transfers(ui);
                ui.add_space(12.);
            }
            if self.sharing_files {
                self.draw_file_shelf(ui);
                return;
            }
        }
        let now = ui.ctx().input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        let clips = cliphist::snapshot();
        // 清理已移除条目的缩略图纹理缓存
        let live_ids: std::collections::HashSet<u64> = clips.iter().map(|e| e.id).collect();
        self.clip_thumbs.retain(|id, _| live_ids.contains(id));

        let unpinned_count = clips.iter().filter(|e| !e.pinned).count();
        if windows_ui::confirm_clear(ui.ctx()) {
            self.clip_result = None;
        }
        let pinned_count = clips.iter().filter(|e| e.pinned).count();
        let image_count = clips
            .iter()
            .filter(|e| e.kind == cliphist::Kind::Png)
            .count();
        let peer_count = clips.iter().filter(|e| e.from_peer).count();

        let mut pending_clip_action: Option<(u64, bool, bool)> = None;
        // F-1084：用设备名代替「对端」。
        let peer_name = cfg
            .devices
            .active_target
            .as_deref()
            .and_then(|fp| cfg.devices.records.iter().find(|r| r.fingerprint == fp))
            .map(|r| super::status_capsule::truncate_chars(&r.name, 6))
            .unwrap_or_else(|| "另一台".into());
        // F-1084：同步开关、保留天数等设置默认收起，剪贴板内容顶到最上面。
        let settings_id = egui::Id::new("clip_settings_open");
        let settings_open = ui
            .ctx()
            .data(|d| d.get_temp::<bool>(settings_id))
            .unwrap_or(false);

        card(ui, "", "", |ui| {
            // 顶部单行标题栏：左「剪贴板工作台」+数量胶囊，右「+ 常用短语」与「清空历史」
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 30.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(medium_text("剪贴板工作台", 16.0));
                    tag_pill(ui, &format!("{} 条", clips.len()), muted(), track());
                    if pinned_count > 0 {
                        tag_pill(
                            ui,
                            &format!("★ {} 收藏", pinned_count),
                            AMBER,
                            AMBER.gamma_multiply(0.14),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if text_button(
                            ui,
                            if settings_open {
                                "收起设置"
                            } else {
                                "设置"
                            },
                        )
                        .on_hover_text("剪贴板同步开关与历史保留时间")
                        .clicked()
                        {
                            ui.ctx()
                                .data_mut(|d| d.insert_temp(settings_id, !settings_open));
                        }
                        if unpinned_count > 0 && text_button(ui, "清空普通历史").clicked() {
                            windows_ui::request_clear(ui.ctx(), &clips);
                        }
                        if compact_button(
                            ui,
                            if self.clip_adding_phrase {
                                "收起表单"
                            } else {
                                "+ 常用短语"
                            },
                        )
                        .clicked()
                        {
                            self.clip_adding_phrase = !self.clip_adding_phrase;
                        }
                    });
                },
            );
            if !cfg.clipboard {
                ui.add_space(6.0);
                notice(
                    ui,
                    "剪贴板同步已关闭：两台之间不会互相同步复制的内容。",
                    AMBER,
                );
            }
            if settings_open {
                ui.add_space(2.0);
                ui.label(
                RichText::new(
                    "普通历史默认退出清空（可改保留 1/7/30 天）；收藏与常用短语本地持久保存，不受清空影响。",
                )
                .size(12.5)
                .color(muted()),
            );
                ui.add_space(10.0);

                // 同步开关行
                let toggled = ui
                    .add_enabled_ui(!active_transfer, |ui| {
                        setting_toggle_row(
                            ui,
                            "同步两台电脑的剪贴板",
                            "关闭后也会暂停复制粘贴式文件传输；更改后会自动重新连接。",
                            &mut cfg.clipboard,
                        )
                    })
                    .inner;
                if toggled {
                    *dirty = true;
                }
                if active_transfer {
                    ui.add_space(6.0);
                    notice(ui, "文件传输期间暂不能更改剪贴板同步开关。", AMBER);
                }

                // 保留周期与点击行为栏
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    ui.label(
                        RichText::new("普通历史保留")
                            .font(medium_font(12.5))
                            .color(muted()),
                    );
                    let ret_labels: Vec<&str> = cliphist::ClipRetention::ALL
                        .iter()
                        .map(|r| r.label())
                        .collect();
                    let ret_idx = cliphist::ClipRetention::ALL
                        .iter()
                        .position(|r| *r == cfg.clip_retention);
                    if let Some(chosen) = draw_segmented_pill(
                        ui,
                        &mut self.motion.clip_retention_pill,
                        &ret_labels,
                        ret_idx,
                        Vec2::new(66.0, 26.0),
                        now,
                        reduced_motion,
                    ) && let Some(&next_ret) = cliphist::ClipRetention::ALL.get(chosen)
                        && next_ret != cfg.clip_retention
                    {
                        cfg.clip_retention = next_ret;
                        *dirty = true;
                    }
                });
            }

            // 内联新建常用短语
            if self.clip_adding_phrase {
                ui.add_space(8.0);
                surface_well(ui, |ui| {
                    ui.label(medium_text("新建常用短语", 13.5));
                    ui.add_space(5.0);
                    ui.add_sized(
                        Vec2::new(ui.available_width(), 54.0),
                        egui::TextEdit::multiline(&mut self.clip_phrase_draft)
                            .hint_text("输入常用文本、命令、邮箱或回复模板…"),
                    );
                    ui.add_space(5.0);
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            Vec2::new((ui.available_width() - 96.0).max(160.0), 28.0),
                            egui::TextEdit::singleline(&mut self.clip_phrase_note)
                                .hint_text("备注（可选，检索时自动匹配）"),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let can_save = !self.clip_phrase_draft.trim().is_empty();
                            if ui
                                .add_enabled(can_save, |ui: &mut egui::Ui| {
                                    primary_button(ui, "保存短语")
                                })
                                .clicked()
                            {
                                let _ = cliphist::add_phrase(
                                    &self.clip_phrase_draft,
                                    (!self.clip_phrase_note.trim().is_empty())
                                        .then(|| self.clip_phrase_note.clone()),
                                );
                                self.clip_phrase_draft.clear();
                                self.clip_phrase_note.clear();
                                self.clip_adding_phrase = false;
                                self.clip_result = Some("已保存常用短语并置顶收藏。".into());
                            }
                        });
                    });
                });
            }

            // 搜索框 + 分类筛选胶囊
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                let search_w = (ui.available_width() * 0.48).clamp(180.0, 300.0);
                ui.add_sized(
                    Vec2::new(search_w, 30.0),
                    egui::TextEdit::singleline(&mut self.clip_search)
                        .hint_text("搜索正文、备注、域名或颜色…")
                        .margin(egui::Margin::symmetric(10, 6)),
                );
                let filter_labels = [
                    format!("全部 {}", clips.len()),
                    format!("收藏 {pinned_count}"),
                    format!("图片 {image_count}"),
                    format!("{peer_name} {peer_count}"),
                ];
                let filter_refs: Vec<&str> = filter_labels.iter().map(String::as_str).collect();
                if let Some(chosen) = draw_segmented_pill(
                    ui,
                    &mut self.motion.clip_filter_pill,
                    &filter_refs,
                    Some(self.clip_filter),
                    Vec2::new(58.0, 28.0),
                    now,
                    reduced_motion,
                ) {
                    self.clip_filter = chosen;
                }
            });

            let filtered: Vec<cliphist::Entry> = clips
                .into_iter()
                .filter(|entry| {
                    let pass_tab = match self.clip_filter {
                        1 => entry.pinned,
                        2 => entry.kind == cliphist::Kind::Png,
                        3 => entry.from_peer,
                        _ => true,
                    };
                    pass_tab && cliphist::matches_query(entry, &self.clip_search)
                })
                .collect();

            ui.add_space(10.0);
            let list_origin_y = ui.cursor().min.y;
            self.motion
                .clip_list
                .begin_frame(ui.available_width(), filtered.is_empty(), now);
            if filtered.is_empty() {
                let empty_alpha = self.motion.clip_list.empty_alpha(now, reduced_motion);
                surface_well(ui, |ui| {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(if self.clip_search.trim().is_empty() {
                            "暂无共享内容"
                        } else {
                            "没有找到匹配的剪贴板记录"
                        })
                        .font(medium_font(13.5))
                        .color(ink().gamma_multiply(empty_alpha)),
                    );
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(
                            "连接设备后，跨机复制的文本、代码、颜色或截图缩略图会自动出现在这里。",
                        )
                        .size(12.5)
                        .color(muted().gamma_multiply(empty_alpha)),
                    );
                    ui.add_space(4.0);
                });
            }

            let mut active_keys = Vec::with_capacity(filtered.len());
            for (row_idx, entry) in filtered.into_iter().enumerate() {
                if row_idx > 0 {
                    ui.add_space(8.0);
                }
                let key = format!("clip#{}", entry.id);
                let rel_y = ui.cursor().min.y - list_origin_y;
                let item_frame =
                    self.motion
                        .clip_list
                        .item_frame(&key, rel_y, row_idx, now, reduced_motion);
                active_keys.push(key);
                ui.with_visual_transform(
                    egui::emath::TSTransform::from_translation(Vec2::new(0.0, item_frame.offset_y)),
                    |ui| {
                        if item_frame.alpha < 0.999 {
                            ui.multiply_opacity(item_frame.alpha);
                        }
                        // 操作按钮只在鼠标停在这一条上（或正在写备注）时出现，列表平时保持干净。
                        let rect_id = ui.id().with(("clip_row_rect", entry.id));
                        let row_hot = ui
                            .ctx()
                            .data(|d| d.get_temp::<egui::Rect>(rect_id))
                            .is_some_and(|r| ui.rect_contains_pointer(r))
                            || self
                                .clip_editing_note
                                .as_ref()
                                .is_some_and(|(id, _)| *id == entry.id);
                        let row_top = ui.cursor().min.y;
                        surface_well(ui, |ui| {
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), 28.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    if entry.pinned {
                                        tag_pill(
                                            ui,
                                            if entry.phrase { "短语" } else { "收藏" },
                                            AMBER,
                                            AMBER.gamma_multiply(0.14),
                                        );
                                    }
                                    if entry.from_peer {
                                        tag_pill(
                                            ui,
                                            &format!("来自 {peer_name}"),
                                            PURPLE,
                                            purple_wash(),
                                        );
                                    } else if !entry.phrase {
                                        tag_pill(ui, "本机发出", ink(), Color32::WHITE);
                                    }
                                    if let cliphist::SemanticKind::Link { domain } = &entry.semantic
                                    {
                                        tag_pill(ui, domain, PURPLE, PURPLE.gamma_multiply(0.10));
                                    }
                                    ui.label(
                                        RichText::new(format!(
                                            "{} · {}",
                                            human_size(entry.bytes as u64),
                                            cliphist::relative_time(entry.created_unix_ms)
                                        ))
                                        .monospace()
                                        .size(11.5)
                                        .color(muted()),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.spacing_mut().item_spacing.x = 5.0;
                                        if !row_hot {
                                            return;
                                        }
                                        if compact_button(ui, "删除").clicked() {
                                            cliphist::remove(entry.id);
                                        }
                                        if compact_button(
                                            ui,
                                            if entry.pinned {
                                                "★ 已藏"
                                            } else {
                                                "☆ 收藏"
                                            },
                                        )
                                        .clicked()
                                        {
                                            cliphist::toggle_pin(entry.id);
                                        }
                                        if compact_button(ui, "备注").clicked() {
                                            self.clip_editing_note = Some((
                                                entry.id,
                                                entry.note.clone().unwrap_or_default(),
                                            ));
                                        }
                                        if entry.refill.is_some() {
                                            if entry.kind == cliphist::Kind::Html
                                                && compact_button(ui, "纯文本").clicked()
                                            {
                                                pending_clip_action = Some((entry.id, false, true));
                                            }
                                            if compact_button(ui, "复制到本机").clicked() {
                                                pending_clip_action =
                                                    Some((entry.id, false, false));
                                            }
                                        } else {
                                            tag_pill(ui, "仅预览", muted(), track());
                                        }
                                    });
                                },
                            );
                            ui.add_space(6.0);
                            match &entry.semantic {
                                cliphist::SemanticKind::Image { width, height } => {
                                    ui.horizontal(|ui| {
                                        if let Some(thumb) = &entry.thumbnail {
                                            let tex = self
                                                .clip_thumbs
                                                .entry(entry.id)
                                                .or_insert_with(|| {
                                                    let img =
                                                        egui::ColorImage::from_rgba_unmultiplied(
                                                            [
                                                                thumb.width as usize,
                                                                thumb.height as usize,
                                                            ],
                                                            &thumb.rgba,
                                                        );
                                                    ui.ctx().load_texture(
                                                        format!("main_clip_thumb_{}", entry.id),
                                                        img,
                                                        egui::TextureOptions::LINEAR,
                                                    )
                                                });
                                            let h = 68.0_f32;
                                            let w = (h * thumb.width as f32
                                                / thumb.height.max(1) as f32)
                                                .clamp(44.0, 152.0);
                                            let (rect, _) = ui.allocate_exact_size(
                                                Vec2::new(w, h),
                                                egui::Sense::hover(),
                                            );
                                            ui.painter().image(
                                                tex.id(),
                                                rect,
                                                egui::Rect::from_min_max(
                                                    egui::Pos2::ZERO,
                                                    egui::Pos2::new(1.0, 1.0),
                                                ),
                                                Color32::WHITE,
                                            );
                                            ui.painter().rect_stroke(
                                                rect,
                                                8.0,
                                                Stroke::new(1.0_f32, border()),
                                                egui::StrokeKind::Inside,
                                            );
                                        }
                                        ui.vertical(|ui| {
                                            let dim = if *width > 0 && *height > 0 {
                                                format!("图片 {width} × {height}")
                                            } else {
                                                "图片".into()
                                            };
                                            ui.label(medium_text(&dim, 13.5));
                                            ui.label(
                                                RichText::new(human_size(entry.bytes as u64))
                                                    .monospace()
                                                    .size(12.0)
                                                    .color(muted()),
                                            );
                                        });
                                    });
                                }
                                cliphist::SemanticKind::Color { rgb, label } => {
                                    ui.horizontal(|ui| {
                                        let (rect, _) = ui.allocate_exact_size(
                                            Vec2::splat(24.0),
                                            egui::Sense::hover(),
                                        );
                                        ui.painter().rect_filled(
                                            rect,
                                            6.0,
                                            Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
                                        );
                                        ui.painter().rect_stroke(
                                            rect,
                                            6.0,
                                            Stroke::new(1.0_f32, border()),
                                            egui::StrokeKind::Inside,
                                        );
                                        ui.label(
                                            RichText::new(label)
                                                .monospace()
                                                .size(13.5)
                                                .color(ink()),
                                        );
                                    });
                                }
                                cliphist::SemanticKind::Code => {
                                    egui::Frame::new()
                                        .fill(track())
                                        .corner_radius(8)
                                        .inner_margin(egui::Margin::symmetric(10, 6))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.label(
                                                RichText::new(&entry.excerpt)
                                                    .monospace()
                                                    .size(12.0)
                                                    .color(ink()),
                                            );
                                        });
                                }
                                cliphist::SemanticKind::Link { .. } => {
                                    ui.label(
                                        RichText::new(&entry.preview).size(13.5).color(PURPLE),
                                    );
                                }
                                cliphist::SemanticKind::PlainText => {
                                    ui.label(RichText::new(&entry.excerpt).size(13.5).color(ink()));
                                }
                            }
                            if let Some((edit_id, draft)) = &mut self.clip_editing_note
                                && *edit_id == entry.id
                            {
                                ui.add_space(6.0);
                                let mut done = false;
                                ui.horizontal(|ui| {
                                    ui.add_sized(
                                        Vec2::new((ui.available_width() - 120.0).max(160.0), 26.0),
                                        egui::TextEdit::singleline(draft).hint_text("输入备注…"),
                                    );
                                    if compact_button(ui, "保存").clicked() {
                                        cliphist::set_note(entry.id, Some(draft.clone()));
                                        done = true;
                                    }
                                    if compact_button(ui, "取消").clicked() {
                                        done = true;
                                    }
                                });
                                if done {
                                    self.clip_editing_note = None;
                                }
                            } else if let Some(note) = &entry.note {
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(format!("备注：{note}"))
                                        .size(12.0)
                                        .color(muted()),
                                );
                            }
                        });
                        let row_rect = egui::Rect::from_min_max(
                            egui::pos2(ui.min_rect().left(), row_top),
                            egui::pos2(ui.max_rect().right(), ui.cursor().min.y),
                        );
                        ui.ctx().data_mut(|d| d.insert_temp(rect_id, row_rect));
                    },
                );
            }
            if self.motion.clip_list.end_frame(&active_keys) {
                ui.ctx().request_repaint();
            }
            let clip_notice = self.clip_result.clone();
            motion::animated_reveal(
                ui,
                ui.id().with("clip_result_notice"),
                clip_notice.is_some(),
                reduced_motion,
                |ui| {
                    if let Some(result) = &clip_notice {
                        ui.add_space(8.0);
                        notice(ui, result, PURPLE);
                    }
                },
            );
        });

        if let Some((id, paste, plain_text)) = pending_clip_action {
            self.trigger_clip_action(id, paste, plain_text, false);
        }
    }

    pub(super) fn draw_file_shelf(&mut self, ui: &mut egui::Ui) {
        let items = crate::shelf::snapshot(self.ui_preview);
        let connected = self.handle.status.connected() || self.ui_preview;
        let peer = self.handle.status.peer_fingerprint();
        let recipient = peer
            .and_then(|fp| {
                let cfg = self.config.lock().ok()?;
                cfg.devices
                    .record(&ms_core::topology::DeviceId::from_fingerprint(fp).to_string())
                    .map(|r| r.name.clone())
            })
            .or_else(|| self.handle.status.peer_address())
            .unwrap_or_else(|| "另一台".into());
        let recipient = super::status_capsule::truncate_chars(&recipient, 12);
        let mut pending_send: Option<Vec<PathBuf>> = None;

        card(ui, "", "", |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 30.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(medium_text("待发文件", 16.));
                    tag_pill(ui, &format!("{} 项", items.len()), muted(), track());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if !items.is_empty() && compact_button(ui, "清空列表").clicked() {
                            crate::shelf::clear();
                        }
                        {
                            let sendable = items.iter().filter(|s| !s.missing && !s.is_dir).count();
                            if connected
                                && sendable > 0
                                && compact_button(ui, &format!("发送 {sendable} 个至 {recipient}"))
                                    .clicked()
                            {
                                pending_send = Some(windows_ui::batch_paths(&items));
                            }
                        }
                    });
                },
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new("拖入文件即可暂存路径，不会复制原文件。")
                    .size(12.5)
                    .color(muted()),
            );
            ui.add_space(10.0);
            if items.is_empty() {
                surface_well(ui, |ui| {
                    ui.label(medium_text("还没有待发文件", 13.5));
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new("从访达 / 资源管理器把任意文件拖到这里或顶部胶囊即可加入。")
                            .size(12.0)
                            .color(muted()),
                    );
                });
            } else {
                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        ui.add_space(6.0);
                    }
                    surface_well(ui, |ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), 28.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                {
                                    let width = (ui.available_width() - 268.).max(70.);
                                    ui.allocate_ui(Vec2::new(width, 22.), |ui| {
                                        ui.add(
                                            egui::Label::new(medium_text(&item.name, 13.5))
                                                .truncate(),
                                        )
                                        .on_hover_text(&item.name);
                                    });
                                }
                                if item.missing {
                                    tag_pill(ui, "原文件已移动", ERROR, ERROR.gamma_multiply(0.12));
                                } else if item.is_dir {
                                    tag_pill(ui, "文件夹", muted(), track());
                                } else {
                                    ui.label(
                                        RichText::new(human_size(item.size))
                                            .monospace()
                                            .size(12.0)
                                            .color(muted()),
                                    );
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0;
                                    if compact_button(ui, "移除").clicked() {
                                        crate::shelf::remove(item.id);
                                    }
                                    if connected
                                        && !item.missing
                                        && !item.is_dir
                                        && compact_button(ui, &format!("发往 {recipient}"))
                                            .clicked()
                                    {
                                        pending_send = Some(vec![item.path.clone()]);
                                    }
                                });
                            },
                        );
                    });
                }
            }
        });

        if let Some(paths) = pending_send {
            self.send_shelf_to(peer, paths);
        }
    }
}
