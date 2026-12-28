//! 胶囊展开态：剪贴板、设备快切、传输与待发文件各行的绘制（从 status_capsule.rs 拆出，F-1072）。

use super::*;

pub(super) struct ExpandedOut {
    pub(super) action: CapsuleAction,
    pub(super) collapse: bool,
    pub(super) focus_input: bool,
    /// 页面里有动画没走完，下一帧马上接着画。
    pub(super) animating: bool,
    pub(super) drag_started: bool,
    pub(super) dragged: bool,
    pub(super) drag_stopped: bool,
}

impl ExpandedOut {
    /// 什么都没做。
    pub(super) const fn new() -> Self {
        Self {
            action: CapsuleAction::None,
            collapse: false,
            focus_input: false,
            animating: false,
            drag_started: false,
            dragged: false,
            drag_stopped: false,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_expanded_deck(
    ui: &mut egui::Ui,
    screen: Rect,
    snap: &CapsuleSnapshot,
    clips: &[Entry],
    transfer: Option<&ActiveTransferBrief>,
    recent_transfers: &[Transfer],
    alpha: f32,
    file_drop_hover: bool,
    deck_tab: &mut DeckTab,
    expanded_display_id: &mut Option<String>,
    pending_input_confirm: &mut Option<(String, u16, Instant)>,
    #[cfg(target_os = "macos")] phone_picker: &mut Option<ModelPicker>,
    now: Instant,
    search_open: &mut bool,
    search_query: &mut String,
    filter: &mut ClipFilter,
    selected_idx: &mut usize,
    focus_search_once: &mut bool,
    adding_phrase: &mut bool,
    phrase_draft: &mut String,
    phrase_note: &mut String,
    editing_note: &mut Option<(u64, String)>,
    thumb_cache: &mut HashMap<u64, egui::TextureHandle>,
) -> ExpandedOut {
    let mut out = ExpandedOut::new();

    let panel = if NATIVE_BLUR {
        screen
    } else {
        screen.shrink(10.0)
    };
    paint_frosted_shell(ui.painter(), panel, 22.0, alpha, false);
    if file_drop_hover {
        ui.painter().rect_stroke(
            panel.shrink(2.0),
            CornerRadius::same(20),
            Stroke::new(2.0_f32, c_blue()),
            egui::StrokeKind::Inside,
        );
    }

    let filtered: Vec<&Entry> = clips
        .iter()
        .filter(|e| filter.matches(e) && cliphist::matches_query(e, search_query))
        .collect();
    if filtered.is_empty() {
        *selected_idx = 0;
    } else if *selected_idx >= filtered.len() {
        *selected_idx = filtered.len() - 1;
    }

    // 键盘全导航（Esc 分层收起，Tab 切类，↑/↓ 选条，Enter 一键直贴）
    let clipboard = *deck_tab == DeckTab::Clipboard;
    let typing_modal = *adding_phrase || editing_note.is_some();
    // 手机屏页的名单自己管退出键：先清搜索，再收名单
    #[cfg(target_os = "macos")]
    let choosing = *deck_tab == DeckTab::Phone && phone_picker.is_some();
    #[cfg(not(target_os = "macos"))]
    let choosing = false;
    let confirming = super::super::windows_ui::clearing(ui.ctx());
    ui.ctx().input(|input| {
        if confirming {
            return;
        }
        if input.key_pressed(egui::Key::Escape) && !choosing {
            if !clipboard {
                out.collapse = true;
            } else if *adding_phrase {
                *adding_phrase = false;
            } else if editing_note.is_some() {
                *editing_note = None;
            } else if !search_query.is_empty() {
                search_query.clear();
            } else if *search_open {
                *search_open = false;
            } else {
                out.collapse = true;
            }
        }
        if clipboard && !typing_modal {
            if input.key_pressed(egui::Key::Tab) {
                *filter = filter.next();
                *selected_idx = 0;
            }
            if input.key_pressed(egui::Key::ArrowDown) && !filtered.is_empty() {
                *selected_idx = (*selected_idx + 1).min(filtered.len() - 1);
            }
            if input.key_pressed(egui::Key::ArrowUp) && !filtered.is_empty() {
                *selected_idx = selected_idx.saturating_sub(1);
            }
            if input.key_pressed(egui::Key::Enter)
                && let Some(entry) = filtered.get(*selected_idx)
                && entry.refill.is_some()
            {
                out.action = match snap.click_action {
                    ClipClickAction::Paste => CapsuleAction::PasteClip {
                        id: entry.id,
                        plain_text: false,
                    },
                    ClipClickAction::CopyOnly => CapsuleAction::CopyClip {
                        id: entry.id,
                        plain_text: false,
                    },
                };
            }
        }
    });

    let inner = panel.shrink2(Vec2::new(22.0, 16.0));
    let (accent, status_label, rtt) = status_accent(snap);

    // ── 1. 顶部极简导航栏：左状态胶囊 | 中间页签 | 右侧矢量图标 ──
    let top_bar = Rect::from_min_size(inner.min, Vec2::new(inner.width(), 32.0));
    let (tab_bar, tabs) = place_tabs(ui.painter(), top_bar.center());
    let charge = snap.active_device_battery.map(|(pct, _)| pct);
    let room = tab_bar.left() - 8.0 - top_bar.left();
    let label = fit_status(ui.painter(), &status_label, rtt.as_deref(), charge, room);
    // 只有左侧状态徽章能拖动胶囊。整条顶栏都可拖时，页签和图标按钮下面也是拖动区：
    // 点按钮时手一抖、或切页签后窗口重新定位让光标相对位置变化，都会被当成拖动，
    // 胶囊跟着光标跑（用户回报，2026-12-16）。

    ui.scope_builder(egui::UiBuilder::new().max_rect(top_bar), |ui| {
        ui.horizontal_centered(|ui| {
            // 左侧状态徽章（晶莹液态玻璃小胶囊 + 彩色圆环 + 设备名；本身也可按住拖动整个胶囊）
            let status_resp = egui::Frame::new()
                .fill(c_glass_chip(false))
                .stroke(Stroke::new(1.0_f32, c_glass_rim()))
                .corner_radius(11)
                .inner_margin(egui::Margin::symmetric(10, 5))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 7.0;
                        let (r_rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                        paint_status_ring(ui.painter(), r_rect.center(), 5.5, 0.78, accent);
                        ui.label(
                            RichText::new(&label)
                                .font(medium_font(12.5))
                                .color(c_primary()),
                        );
                        if let Some(ms) = &rtt {
                            ui.label(RichText::new(ms).monospace().size(11.0).color(c_muted()));
                        }
                        if let Some((pct, charging)) = snap.active_device_battery {
                            draw_capsule_battery(ui, pct, charging, 1.0);
                        }
                    });
                })
                .response
                .interact(Sense::drag())
                .on_hover_text(if label == status_label {
                    "按住这里拖动胶囊位置".to_owned()
                } else {
                    format!("{status_label}\n按住这里拖动胶囊位置")
                })
                .on_hover_cursor(egui::CursorIcon::Grab);
            out.drag_started |= status_resp.drag_started();
            out.dragged |= status_resp.dragged();
            out.drag_stopped |= status_resp.drag_stopped();

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                // 设置齿轮（打开主工作空间）
                if icon_button(
                    ui,
                    "open_ws",
                    "打开主工作空间",
                    c_secondary(),
                    false,
                    draw_gear_icon,
                )
                .clicked()
                {
                    out.action = CapsuleAction::OpenWorkspace;
                    out.collapse = true;
                }
                // 快速隐藏 / 切换触碰边界唤出
                let edge_peek_on = snap.mode == CapsuleMode::EdgePeek;
                let hide_tip = if edge_peek_on {
                    "当前为触碰边界唤出（点击恢复常驻）"
                } else {
                    "切换为自动隐藏（鼠标触碰边界时浮现）"
                };
                if icon_button(
                    ui,
                    "toggle_edge_peek",
                    hide_tip,
                    if edge_peek_on {
                        c_blue()
                    } else {
                        c_secondary()
                    },
                    edge_peek_on,
                    |p, c, col| draw_eye_icon(p, c, col, edge_peek_on),
                )
                .clicked()
                {
                    if edge_peek_on {
                        out.action = CapsuleAction::SetMode(CapsuleMode::AlwaysVisible);
                    } else {
                        out.action = CapsuleAction::SetMode(CapsuleMode::EdgePeek);
                        out.collapse = true;
                    }
                }
                // 临时锁在本机
                let lock_col = if snap.locked {
                    ACCENT_AMBER
                } else {
                    c_secondary()
                };
                let lock_tip = if snap.locked {
                    if let Some(cause) = &snap.auto_lock {
                        format!("{}（点击解锁）", cause.text())
                    } else {
                        "已锁在本机（点击解锁）".to_owned()
                    }
                } else {
                    "临时锁在本机".to_owned()
                };
                if icon_button(
                    ui,
                    "toggle_lock",
                    &lock_tip,
                    lock_col,
                    snap.locked,
                    |p, c, col| draw_lock_icon(p, c, col, snap.locked),
                )
                .clicked()
                {
                    out.action = CapsuleAction::ToggleLock;
                }
                if *deck_tab == DeckTab::Clipboard {
                    // 搜索切换图标
                    let search_active = *search_open || !search_query.is_empty();
                    let search_col = if search_active {
                        c_blue()
                    } else {
                        c_secondary()
                    };
                    if icon_button(
                        ui,
                        "toggle_search",
                        "搜索剪贴板（快捷键呼出自动开启）",
                        search_col,
                        search_active,
                        draw_search_icon,
                    )
                    .clicked()
                    {
                        *search_open = !*search_open;
                        if *search_open {
                            *focus_search_once = true;
                            out.focus_input = true;
                        } else {
                            search_query.clear();
                        }
                    }
                } else if *deck_tab == DeckTab::Screen
                    // 屏幕与外设页：一键刷新亮度与外设电量
                    && icon_button(
                        ui,
                        "refresh_displays",
                        "刷新显示器参数与外设电量",
                        c_secondary(),
                        false,
                        draw_refresh_icon,
                    )
                    .clicked()
                {
                    out.action = CapsuleAction::RefreshDisplays;
                }
            });
        });
    });

    if let Some(tab) = draw_tabs(ui, tab_bar, &tabs, *deck_tab) {
        *deck_tab = tab;
        match tab {
            DeckTab::Clipboard => {}
            DeckTab::Screen => {
                if (snap.displays.is_empty() || snap.peripherals.is_empty())
                    && !snap.displays_loading
                {
                    out.action = CapsuleAction::RefreshDisplays;
                } else if out.action == CapsuleAction::None
                    && snap.local_read.is_some_and(|t| t.elapsed().as_secs() >= 60)
                {
                    out.action = CapsuleAction::RefreshBatteries;
                }
            }
            #[cfg(target_os = "macos")]
            DeckTab::Phone => out.action = CapsuleAction::Phone(PhoneAction::Peek),
        }
    }

    #[cfg(target_os = "macos")]
    if *deck_tab == DeckTab::Phone {
        capsule_phone::draw_phone_deck(ui, panel, &snap.phone, phone_picker, &mut out);
        return out;
    }

    // ── 2. 双栏内容区 ──
    let body = Rect::from_min_max(Pos2::new(inner.left(), top_bar.bottom() + 12.0), inner.max);
    if *deck_tab == DeckTab::Screen {
        draw_screen_deck(
            ui,
            body,
            snap,
            expanded_display_id,
            pending_input_confirm,
            now,
            &mut out,
        );
        return out;
    }
    let split_x = body.left() + (body.width() * 0.615).round();
    let left_rect = Rect::from_min_max(body.min, Pos2::new(split_x - 14.0, body.bottom()));
    let right_rect = Rect::from_min_max(Pos2::new(split_x + 14.0, body.top()), body.max);

    // 极细竖分割线
    ui.painter().line_segment(
        [
            Pos2::new(split_x, body.top() + 2.0),
            Pos2::new(split_x, body.bottom() - 4.0),
        ],
        Stroke::new(1.0_f32, c_hairline()),
    );

    // ── 左栏：跨机剪贴板 ──
    let unpinned_count = clips.iter().filter(|e| !e.pinned).count();
    super::super::windows_ui::confirm_clear(ui.ctx());
    ui.scope_builder(egui::UiBuilder::new().max_rect(left_rect), |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;

        // 标题 + 下划线分类栏 + 右侧 `+` 与垃圾桶矢量图标（统一 26pt 光学基线对齐）
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 26.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.label(
                    RichText::new("剪贴板")
                        .font(medium_font(14.0))
                        .color(c_primary()),
                );
                // 细竖分隔符
                let (sep, _) = ui.allocate_exact_size(Vec2::new(1.0, 13.0), Sense::hover());
                ui.painter().line_segment(
                    [sep.center_top(), sep.center_bottom()],
                    Stroke::new(1.0_f32, rgba(18, 24, 42, 34)),
                );
                for f in ClipFilter::ALL {
                    if draw_underline_tab(ui, f.label(), f.dot_color(), *filter == f).clicked() {
                        *filter = f;
                        *selected_idx = 0;
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if unpinned_count > 0
                        && icon_button(
                            ui,
                            "clear_unpinned",
                            "清空普通历史（保留收藏）",
                            c_muted(),
                            false,
                            draw_trash_icon,
                        )
                        .clicked()
                    {
                        super::super::windows_ui::request_clear(ui.ctx(), clips);
                    }
                    let plus_col = if *adding_phrase {
                        c_blue()
                    } else {
                        c_secondary()
                    };
                    if icon_button(
                        ui,
                        "add_phrase_btn",
                        "新建常用短语",
                        plus_col,
                        *adding_phrase,
                        draw_plus_icon,
                    )
                    .clicked()
                    {
                        *adding_phrase = !*adding_phrase;
                        if *adding_phrase {
                            out.focus_input = true;
                        }
                    }
                });
            },
        );

        // 内联搜索条（通透液态玻璃内凹槽）
        if *search_open || !search_query.is_empty() {
            egui::Frame::new()
                .fill(c_glass_chip(true))
                .stroke(Stroke::new(1.0_f32, rgba(255, 255, 255, 200)))
                .corner_radius(9)
                .inner_margin(egui::Margin::symmetric(10, 4))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let resp = ui.add_sized(
                            Vec2::new((ui.available_width() - 22.0).max(120.0), 20.0),
                            egui::TextEdit::singleline(search_query)
                                .frame(false)
                                .hint_text(
                                    RichText::new("搜索正文、备注、域名或颜色…").color(c_muted()),
                                )
                                .text_color(c_primary()),
                        );
                        if *focus_search_once {
                            resp.request_focus();
                            *focus_search_once = false;
                        }
                        if resp.clicked() || resp.has_focus() {
                            out.focus_input = true;
                        }
                        if !search_query.is_empty()
                            && icon_button(
                                ui,
                                "clear_q",
                                "清空搜索",
                                c_muted(),
                                false,
                                draw_close_icon,
                            )
                            .clicked()
                        {
                            search_query.clear();
                        }
                    });
                });
        }

        // 内联新建常用短语表单
        if *adding_phrase {
            egui::Frame::new()
                .fill(rgba(255, 255, 255, 96))
                .stroke(Stroke::new(1.0_f32, rgba(79, 70, 229, 85)))
                .corner_radius(10)
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    let r1 = ui.add_sized(
                        Vec2::new(ui.available_width(), 38.0),
                        egui::TextEdit::multiline(phrase_draft)
                            .frame(false)
                            .hint_text(RichText::new("输入常用短语或命令…").color(c_muted()))
                            .text_color(c_primary()),
                    );
                    let r2 = ui.add_sized(
                        Vec2::new(ui.available_width(), 20.0),
                        egui::TextEdit::singleline(phrase_note)
                            .frame(false)
                            .hint_text(RichText::new("备注（可选，支持检索）").color(c_muted()))
                            .text_color(c_secondary()),
                    );
                    if r1.has_focus() || r2.has_focus() {
                        out.focus_input = true;
                    }
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("永久保存至收藏").size(11.0).color(c_muted()));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let can_save = !phrase_draft.trim().is_empty();
                            if dark_pill_button(ui, "保存", can_save) && can_save {
                                let _ = cliphist::add_phrase(
                                    phrase_draft,
                                    (!phrase_note.trim().is_empty()).then(|| phrase_note.clone()),
                                );
                                phrase_draft.clear();
                                phrase_note.clear();
                                *adding_phrase = false;
                            }
                        });
                    });
                });
        }

        // 极简无边框剪贴板列表
        egui::ScrollArea::vertical()
            .id_salt("obsidian_clip_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                if filtered.is_empty() {
                    ui.add_space(46.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(if search_query.trim().is_empty() {
                                "暂无跨机剪贴板记录"
                            } else {
                                "未找到匹配条目"
                            })
                            .size(13.0)
                            .color(c_secondary()),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("跨机复制文本、代码或截图会自动同步到这里")
                                .size(11.5)
                                .color(c_muted()),
                        );
                    });
                    return;
                }

                for (idx, entry) in filtered.iter().enumerate() {
                    let row_out = draw_obsidian_clip_row(
                        ui,
                        entry,
                        idx == *selected_idx,
                        snap.click_action,
                        editing_note,
                        thumb_cache,
                    );
                    if row_out.hovered {
                        *selected_idx = idx;
                    }
                    if row_out.focus_input {
                        out.focus_input = true;
                    }
                    if row_out.action != CapsuleAction::None {
                        out.action = row_out.action;
                    }
                }
            });
    });

    // ── 右栏：设备快切 + 传输动态 ──
    ui.scope_builder(egui::UiBuilder::new().max_rect(right_rect), |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;

        // 设备标题 + 连接/暂停轻按钮（与左侧 26pt 基线齐平）
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 26.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.label(
                    RichText::new("设备")
                        .font(medium_font(14.0))
                        .color(c_primary()),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if snap.devices.len() > 3 && dark_pill_button(ui, "全部设备", false) {
                        out.action = CapsuleAction::OpenWorkspace;
                    }
                    let label = if snap.phase == ConnectionPhase::Reconnecting {
                        "停止重试"
                    } else if snap.running {
                        "暂停"
                    } else {
                        "连接"
                    };
                    if dark_pill_button(ui, label, !snap.running) {
                        out.action = CapsuleAction::ToggleRunning;
                    }
                });
            },
        );

        // 设备列表（无边框极简行，点击一步切换活动目标）
        if snap.devices.is_empty() {
            ui.label(
                RichText::new("尚未配对设备，点击右上齿轮打开工作空间配对。")
                    .size(12.0)
                    .color(c_muted()),
            );
        } else {
            for dev in snap.devices.iter().take(3) {
                let active = snap.active_device_id.as_deref() == Some(dev.id.as_str());
                if draw_obsidian_device_row(
                    ui,
                    &dev.name,
                    active,
                    snap.phase,
                    snap.rtt_ms,
                    dev.battery,
                    dev.busy,
                ) && !active
                {
                    out.action = CapsuleAction::SelectDevice(dev.id.clone());
                }
            }
        }

        // 细横分割线
        ui.add_space(4.0);
        let div_y = ui.cursor().top();
        ui.painter().line_segment(
            [
                Pos2::new(right_rect.left(), div_y),
                Pos2::new(right_rect.right(), div_y),
            ],
            Stroke::new(1.0_f32, c_hairline()),
        );
        ui.add_space(4.0);

        // 文件中转架与传输标题
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 24.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.label(
                    RichText::new(if file_drop_hover {
                        "松手加入待发文件"
                    } else {
                        "待发文件"
                    })
                    .font(medium_font(14.0))
                    .color(if file_drop_hover {
                        c_blue()
                    } else {
                        c_primary()
                    }),
                );
                if transfer.is_some() {
                    ui.label(RichText::new("传输中").size(11.0).color(c_blue()));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if snap.phase == ConnectionPhase::Connected {
                        let count = snap
                            .shelf_items
                            .iter()
                            .filter(|i| !i.missing && !i.is_dir)
                            .count();
                        if count > 0 {
                            let target = truncate_chars(
                                snap.active_device_name.as_deref().unwrap_or("对端"),
                                6,
                            );
                            if dark_pill_button(ui, &format!("发 {count} 个至 {target}"), true) {
                                out.action = CapsuleAction::SendBatch(
                                    super::super::windows_ui::batch_paths(&snap.shelf_items),
                                );
                            }
                        }
                    }
                });
            },
        );

        if let Some(tr) = transfer {
            draw_obsidian_active_transfer(ui, tr, &mut out.action);
        }
        if !snap.shelf_items.is_empty() {
            egui::ScrollArea::vertical()
                .id_salt("capsule_shelf_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for item in snap.shelf_items.iter().take({ snap.shelf_items.len() }) {
                        if let Some(act) =
                            draw_shelf_row(ui, item, snap.phase == ConnectionPhase::Connected)
                        {
                            out.action = act;
                        }
                    }
                });
        } else if !recent_transfers.is_empty() {
            for item in recent_transfers.iter().take(3) {
                draw_obsidian_recent_transfer(ui, item);
            }
        } else {
            ui.add_space(8.0);
            ui.label(
                RichText::new("把文件拖到胶囊上暂存（不复制原文件），一键发往对端")
                    .size(11.8)
                    .color(c_muted()),
            );
        }
    });

    out
}

pub(super) struct ClipRowOut {
    pub(super) action: CapsuleAction,
    pub(super) hovered: bool,
    pub(super) focus_input: bool,
}

/// BrimDeck 风格单行极简剪贴板条目：无卡片边框、纯排版语义高亮、悬停才浮现操作图标。
pub(super) fn draw_obsidian_clip_row(
    ui: &mut egui::Ui,
    entry: &Entry,
    selected: bool,
    click_action: ClipClickAction,
    editing_note: &mut Option<(u64, String)>,
    thumb_cache: &mut HashMap<u64, egui::TextureHandle>,
) -> ClipRowOut {
    let mut out = ClipRowOut {
        action: CapsuleAction::None,
        hovered: false,
        focus_input: false,
    };

    let row_h = if entry.kind == Kind::Png { 40.0 } else { 36.0 };
    let (row_rect, row_resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h), Sense::click());
    let hovered = row_resp.hovered() || ui.rect_contains_pointer(row_rect);
    out.hovered = hovered;

    // 悬停或键盘选中时的晶莹玻璃片浮起高亮（静止态完全无框）
    if hovered || selected {
        let fill = if hovered {
            c_glass_chip(true)
        } else {
            c_glass_chip(false)
        };
        ui.painter().rect_filled(row_rect, 9.0, fill);
        ui.painter().rect_stroke(
            row_rect,
            9.0,
            Stroke::new(1.0_f32, c_glass_rim()),
            egui::StrokeKind::Inside,
        );
        if selected && !hovered {
            let bar = Rect::from_min_size(
                Pos2::new(row_rect.left() + 2.0, row_rect.top() + 8.0),
                Vec2::new(2.4, row_rect.height() - 16.0),
            );
            ui.painter().rect_filled(bar, 1.5, c_blue());
        }
    }

    // 左侧内容区与右侧时间/操作区
    let right_w = if hovered { 54.0 } else { 72.0 };
    let content_rect = Rect::from_min_max(
        Pos2::new(row_rect.left() + 10.0, row_rect.top()),
        Pos2::new(
            (row_rect.right() - right_w).max(row_rect.left() + 80.0),
            row_rect.bottom(),
        ),
    );
    let meta_rect = Rect::from_min_max(
        Pos2::new(content_rect.right() + 4.0, row_rect.top()),
        Pos2::new(row_rect.right() - 8.0, row_rect.bottom()),
    );

    // 渲染主内容（语义化视觉呈现）
    ui.scope_builder(egui::UiBuilder::new().max_rect(content_rect), |ui| {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            match &entry.semantic {
                SemanticKind::Image { width, height } => {
                    if let Some(thumb) = &entry.thumbnail {
                        let tex = thumb_cache.entry(entry.id).or_insert_with(|| {
                            let rounded =
                                round_rgba_corners(&thumb.rgba, thumb.width, thumb.height, 14.0);
                            let img = egui::ColorImage::from_rgba_unmultiplied(
                                [thumb.width as usize, thumb.height as usize],
                                &rounded,
                            );
                            ui.ctx().load_texture(
                                format!("obsidian_thumb_{}", entry.id),
                                img,
                                egui::TextureOptions::LINEAR,
                            )
                        });
                        let (img_r, _) =
                            ui.allocate_exact_size(Vec2::new(40.0, 24.0), Sense::hover());
                        ui.painter().image(
                            tex.id(),
                            img_r,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                        ui.painter().rect_stroke(
                            img_r,
                            5.0,
                            Stroke::new(1.0_f32, rgba(18, 24, 42, 32)),
                            egui::StrokeKind::Inside,
                        );
                    }
                    ui.label(RichText::new("图片").size(13.0).color(c_primary()));
                    let dim = if *width > 0 && *height > 0 {
                        format!("{width}×{height}")
                    } else {
                        super::super::human_size(entry.bytes as u64)
                    };
                    ui.label(RichText::new(dim).size(12.0).color(c_secondary()));
                }
                SemanticKind::Color { rgb, label } => {
                    let (sw, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                    ui.painter()
                        .rect_filled(sw, 4.0, Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
                    ui.painter().rect_stroke(
                        sw,
                        4.0,
                        Stroke::new(1.0_f32, rgba(18, 24, 42, 38)),
                        egui::StrokeKind::Inside,
                    );
                    ui.label(
                        RichText::new(label)
                            .font(medium_font(13.0))
                            .color(c_primary()),
                    );
                }
                SemanticKind::Link { domain } => {
                    let path_part = extract_url_path(&entry.preview, domain);
                    let mut job = egui::text::LayoutJob::default();
                    job.append(
                        domain,
                        0.0,
                        egui::TextFormat {
                            font_id: medium_font(13.0),
                            color: c_primary(),
                            ..Default::default()
                        },
                    );
                    if !path_part.is_empty() {
                        job.append(
                            &truncate_chars(path_part, 28),
                            0.0,
                            egui::TextFormat {
                                font_id: FontId::proportional(12.8),
                                color: c_secondary(),
                                ..Default::default()
                            },
                        );
                    }
                    ui.add(egui::Label::new(job).truncate());
                }
                SemanticKind::Code => {
                    ui.add(
                        egui::Label::new(
                            RichText::new(truncate_chars(&entry.preview, 40))
                                .monospace()
                                .size(12.4)
                                .color(c_primary()),
                        )
                        .truncate(),
                    );
                }
                SemanticKind::PlainText => {
                    let extra_lines = entry.excerpt.lines().count().saturating_sub(1);
                    let mut job = egui::text::LayoutJob::default();
                    job.append(
                        &truncate_chars(&entry.preview, 32),
                        0.0,
                        egui::TextFormat {
                            font_id: FontId::proportional(13.2),
                            color: c_primary(),
                            ..Default::default()
                        },
                    );
                    if let Some(note) = &entry.note {
                        job.append(
                            &format!("  {note}"),
                            0.0,
                            egui::TextFormat {
                                font_id: FontId::proportional(11.5),
                                color: c_muted(),
                                ..Default::default()
                            },
                        );
                    } else if extra_lines > 0 {
                        job.append(
                            &format!("  +{extra_lines} 行"),
                            0.0,
                            egui::TextFormat {
                                font_id: FontId::proportional(11.5),
                                color: c_muted(),
                                ..Default::default()
                            },
                        );
                    }
                    ui.add(egui::Label::new(job).truncate());
                }
            }
        });
    });

    // 右侧：静止显示语义小圆点 + 相对时间；悬停切换为极简星标 + 删除矢量图标
    let mut icon_clicked = false;
    ui.scope_builder(egui::UiBuilder::new().max_rect(meta_rect), |ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if hovered {
                if tiny_vector_action(
                    ui,
                    ("del", entry.id),
                    "删除",
                    c_muted(),
                    ACCENT_RED,
                    draw_close_icon,
                ) {
                    cliphist::remove(entry.id);
                    icon_clicked = true;
                }
                let star_col = if entry.pinned {
                    ACCENT_AMBER
                } else {
                    c_muted()
                };
                if tiny_vector_action(
                    ui,
                    ("pin", entry.id),
                    if entry.pinned {
                        "取消收藏"
                    } else {
                        "收藏置顶"
                    },
                    star_col,
                    ACCENT_AMBER,
                    |p, c, col| draw_star_icon(p, c, col, entry.pinned),
                ) {
                    cliphist::toggle_pin(entry.id);
                    icon_clicked = true;
                }
            } else {
                ui.label(
                    RichText::new(short_relative_time(entry.created_unix_ms))
                        .size(11.5)
                        .color(c_muted()),
                );
                let dot_color = if entry.pinned {
                    ACCENT_AMBER
                } else if entry.from_peer {
                    ACCENT_PURPLE
                } else {
                    ACCENT_GREEN
                };
                let (d_rect, _) = ui.allocate_exact_size(Vec2::splat(6.0), Sense::hover());
                ui.painter().circle_filled(d_rect.center(), 2.8, dot_color);
            }
        });
    });

    let row_resp = row_resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if row_resp.clicked() && !icon_clicked && entry.refill.is_some() {
        out.action = match click_action {
            ClipClickAction::Paste => CapsuleAction::PasteClip {
                id: entry.id,
                plain_text: false,
            },
            ClipClickAction::CopyOnly => CapsuleAction::CopyClip {
                id: entry.id,
                plain_text: false,
            },
        };
    }

    row_resp.context_menu(|ui| {
        if entry.refill.is_some() {
            if ui.button("一键直贴到原窗口").clicked() {
                out.action = CapsuleAction::PasteClip {
                    id: entry.id,
                    plain_text: false,
                };
                ui.close();
            }
            if ui.button("粘贴为纯文本").clicked() {
                out.action = CapsuleAction::PasteClip {
                    id: entry.id,
                    plain_text: true,
                };
                ui.close();
            }
            if ui.button("仅复制到本机剪贴板").clicked() {
                out.action = CapsuleAction::CopyClip {
                    id: entry.id,
                    plain_text: false,
                };
                ui.close();
            }
            ui.separator();
        }
        if ui
            .button(if entry.pinned {
                "取消收藏"
            } else {
                "收藏置顶"
            })
            .clicked()
        {
            cliphist::toggle_pin(entry.id);
            ui.close();
        }
        if ui.button("编辑备注…").clicked() {
            *editing_note = Some((entry.id, entry.note.clone().unwrap_or_default()));
            out.focus_input = true;
            ui.close();
        }
        if ui.button("删除").clicked() {
            cliphist::remove(entry.id);
            ui.close();
        }
    });

    // 内联备注编辑条
    if let Some((edit_id, draft)) = editing_note
        && *edit_id == entry.id
    {
        let mut close_edit = false;
        egui::Frame::new()
            .fill(rgba(255, 255, 255, 150))
            .stroke(Stroke::new(1.0_f32, c_hairline()))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let r = ui.add_sized(
                        Vec2::new((ui.available_width() - 88.0).max(100.0), 20.0),
                        egui::TextEdit::singleline(draft)
                            .frame(false)
                            .hint_text(RichText::new("输入备注…").color(c_muted()))
                            .text_color(c_primary()),
                    );
                    if r.has_focus() {
                        out.focus_input = true;
                    }
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if dark_pill_button(ui, "保存", true) || enter {
                        cliphist::set_note(entry.id, Some(draft.clone()));
                        close_edit = true;
                    }
                    if dark_pill_button(ui, "取消", false) {
                        close_edit = true;
                    }
                });
            });
        if close_edit {
            *editing_note = None;
        }
    }

    out
}

pub(super) fn draw_capsule_battery(ui: &mut egui::Ui, percent: u8, charging: bool, alpha: f32) {
    let pct = percent.min(100);
    let col = if charging {
        if c_dark() {
            Color32::from_rgb(74, 222, 128)
        } else {
            ACCENT_GREEN
        }
    } else if pct <= 15 {
        ACCENT_RED
    } else if pct <= 25 {
        ACCENT_AMBER
    } else {
        c_secondary()
    };
    let tip = if charging {
        format!("充电中 · {pct}%")
    } else {
        format!("剩余电量 {pct}%")
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.5;
        let (icon_rect, r1) = ui.allocate_exact_size(Vec2::new(17.5, 9.2), Sense::hover());
        super::super::views::paint_battery_icon(
            ui.painter(),
            icon_rect,
            pct,
            charging,
            c_secondary(),
            c_dark(),
            alpha,
        );
        let r2 = ui.label(
            RichText::new(format!("{pct}%"))
                .monospace()
                .size(10.8)
                .color(col.gamma_multiply(alpha)),
        );
        let _ = r1.on_hover_text(&tip);
        let _ = r2.on_hover_text(tip);
    });
}

pub(super) fn draw_obsidian_device_row(
    ui: &mut egui::Ui,
    name: &str,
    active: bool,
    phase: ConnectionPhase,
    rtt_ms: Option<u32>,
    battery: Option<(u8, bool)>,
    busy: bool,
) -> bool {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 42.0), Sense::click());
    let hovered = resp.hovered();
    if active || hovered {
        let fill = if active {
            c_glass_chip(true)
        } else {
            c_glass_chip(false)
        };
        ui.painter().rect_filled(rect, 10.0, fill);
        if active {
            ui.painter().rect_stroke(
                rect,
                10.0,
                Stroke::new(1.0_f32, c_glass_rim()),
                egui::StrokeKind::Inside,
            );
        }
    }

    let icon_c = Pos2::new(rect.left() + 18.0, rect.center().y);
    draw_device_icon(
        ui.painter(),
        icon_c,
        if active { c_primary() } else { c_secondary() },
    );

    let right_reserved = match (active, battery.is_some()) {
        (true, true) => 70.0,
        (false, true) => 56.0,
        (true, false) => 22.0,
        (false, false) => 12.0,
    };
    let text_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 36.0, rect.top() + 5.0),
        Pos2::new(
            (rect.right() - right_reserved).max(rect.left() + 80.0),
            rect.bottom() - 5.0,
        ),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(text_rect), |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.add(
            egui::Label::new(
                RichText::new(truncate_chars(name, 14))
                    .font(medium_font(13.0))
                    .color(if active { c_primary() } else { c_secondary() }),
            )
            .truncate(),
        );
        let sub = if active {
            if phase == ConnectionPhase::Connected {
                match rtt_ms {
                    Some(ms) => format!("已连接 · {ms}ms"),
                    None => "已连接".into(),
                }
            } else {
                "当前目标".into()
            }
        } else if TRANSFERS.has_active() {
            "传输中，暂不可切换".into()
        } else if busy {
            "使用中，暂不可切换".into()
        } else {
            "点击切换目标".into()
        };
        ui.label(RichText::new(sub).size(11.0).color(c_muted()));
    });

    if let Some((pct, charging)) = battery {
        let bat_right = if active {
            rect.right() - 22.0
        } else {
            rect.right() - 10.0
        };
        let bat_rect = Rect::from_min_max(
            Pos2::new(bat_right - 48.0, rect.top()),
            Pos2::new(bat_right, rect.bottom()),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(bat_rect), |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                draw_capsule_battery(ui, pct, charging, 1.0);
            });
        });
    }

    if active {
        let dot_col = if phase == ConnectionPhase::Connected {
            ACCENT_GREEN
        } else {
            c_blue()
        };
        ui.painter().circle_filled(
            Pos2::new(rect.right() - 12.0, rect.center().y),
            3.2,
            dot_col,
        );
    }

    if !active && (busy || TRANSFERS.has_active()) {
        return false;
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

pub(super) fn draw_obsidian_active_transfer(
    ui: &mut egui::Ui,
    tr: &ActiveTransferBrief,
    action: &mut CapsuleAction,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 54.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, 10.0, rgba(255, 255, 255, 145));
    ui.painter().rect_stroke(
        rect,
        10.0,
        Stroke::new(1.0_f32, c_glass_rim()),
        egui::StrokeKind::Inside,
    );
    let inner = rect.shrink2(Vec2::new(10.0, 7.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        ui.spacing_mut().item_spacing.y = 5.0;
        ui.horizontal(|ui| {
            let dir = if tr.dir == Dir::Outgoing {
                "↑"
            } else {
                "↓"
            };
            ui.label(RichText::new(dir).color(c_blue()).size(12.0));
            ui.add(
                egui::Label::new(
                    RichText::new(truncate_chars(&tr.name, 15))
                        .font(medium_font(12.2))
                        .color(c_primary()),
                )
                .truncate(),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if tr.phase == Phase::Asking {
                    if dark_pill_button(ui, "发送", true) {
                        *action = CapsuleAction::DecideTransfer(tr.id, true);
                    }
                    if dark_pill_button(ui, "取消", false) {
                        *action = CapsuleAction::DecideTransfer(tr.id, false);
                    }
                } else if tiny_vector_action(
                    ui,
                    ("cancel_tr", tr.id),
                    "取消传输",
                    c_muted(),
                    ACCENT_RED,
                    draw_close_icon,
                ) {
                    *action = CapsuleAction::CancelTransfer(tr.id);
                }
            });
        });
        // 纤细进度条
        let (bar_r, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 3.0), Sense::hover());
        ui.painter().rect_filled(bar_r, 1.5, c_hairline());
        let fill_w = bar_r.width() * tr.progress.clamp(0.0, 1.0);
        if fill_w > 1.0 {
            ui.painter().rect_filled(
                Rect::from_min_size(bar_r.min, Vec2::new(fill_w, 3.0)),
                1.5,
                c_blue(),
            );
        }
        let pct = (tr.progress * 100.0).round() as u32;
        let speed = if tr.rate_bps > 0.0 {
            format!(" · {}/s", super::super::human_size(tr.rate_bps as u64))
        } else {
            String::new()
        };
        ui.label(
            RichText::new(format!("{pct}%{speed}"))
                .monospace()
                .size(10.8)
                .color(c_muted()),
        );
    });
}

pub(super) fn draw_obsidian_recent_transfer(ui: &mut egui::Ui, item: &Transfer) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 38.0), Sense::hover());
    draw_file_icon(
        ui.painter(),
        Pos2::new(rect.left() + 14.0, rect.center().y),
        match item.phase {
            Phase::Done => c_primary(),
            Phase::Failed => ACCENT_RED,
            _ => c_muted(),
        },
    );
    let text_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 30.0, rect.top() + 3.0),
        Pos2::new(rect.right(), rect.bottom() - 3.0),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(text_rect), |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.add(
            egui::Label::new(
                RichText::new(truncate_chars(&item.name, 18))
                    .font(medium_font(12.2))
                    .color(c_primary()),
            )
            .truncate(),
        );
        let dir = if item.dir == Dir::Outgoing {
            "已发送"
        } else {
            "已接收"
        };
        ui.label(
            RichText::new(format!(
                "{} · {dir}",
                super::super::human_size(item.transferred)
            ))
            .size(11.0)
            .color(c_muted()),
        );
    });
}

// ───────────────────────── 极简控件与手绘矢量图标 ─────────────────────────

pub(super) fn draw_underline_tab(
    ui: &mut egui::Ui,
    label: &str,
    dot: Option<Color32>,
    active: bool,
) -> egui::Response {
    let text_col = if active { c_primary() } else { c_secondary() };
    let galley =
        ui.painter()
            .layout_no_wrap(label.to_owned(), FontId::proportional(13.0), text_col);
    let dot_w = if dot.is_some() { 11.0 } else { 0.0 };
    let size = Vec2::new(galley.size().x + dot_w + 4.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered();
    let mut x = rect.left() + 2.0;
    if let Some(col) = dot {
        ui.painter()
            .circle_filled(Pos2::new(x + 3.0, rect.center().y), 2.8, col);
        x += 10.0;
    }
    let col = if active || hovered {
        c_primary()
    } else {
        c_secondary()
    };
    ui.painter().text(
        Pos2::new(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        if active {
            medium_font(13.0)
        } else {
            FontId::proportional(13.0)
        },
        col,
    );
    if active {
        let line_y = rect.bottom() - 1.5;
        ui.painter().line_segment(
            [
                Pos2::new(rect.left() + 2.0, line_y),
                Pos2::new(rect.right() - 2.0, line_y),
            ],
            Stroke::new(2.0_f32, c_blue()),
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(super) fn draw_shelf_row(
    ui: &mut egui::Ui,
    item: &crate::shelf::ShelfItem,
    connected: bool,
) -> Option<CapsuleAction> {
    let mut action = None;
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::hover());
    let hovered = resp.hovered() || ui.rect_contains_pointer(rect);
    if hovered {
        ui.painter().rect_filled(rect, 9.0, c_glass_chip(true));
        ui.painter().rect_stroke(
            rect,
            9.0,
            Stroke::new(1.0_f32, c_glass_rim()),
            egui::StrokeKind::Inside,
        );
    }
    draw_file_icon(
        ui.painter(),
        Pos2::new(rect.left() + 14.0, rect.center().y),
        if item.missing {
            ACCENT_RED
        } else {
            c_primary()
        },
    );
    let right_w = if hovered { 72.0 } else { 12.0 };
    let text_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 28.0, rect.top() + 3.0),
        Pos2::new(
            (rect.right() - right_w).max(rect.left() + 60.0),
            rect.bottom() - 3.0,
        ),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(text_rect), |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add(
            egui::Label::new(
                RichText::new(truncate_chars(&item.name, 16))
                    .font(medium_font(12.0))
                    .color(if item.missing {
                        ACCENT_RED
                    } else {
                        c_primary()
                    }),
            )
            .truncate(),
        );
        let sub = if item.missing {
            "原文件已移动".into()
        } else if item.is_dir {
            "文件夹".into()
        } else {
            super::super::human_size(item.size)
        };
        ui.label(RichText::new(sub).size(10.5).color(c_muted()));
    });
    if hovered {
        let act_rect = Rect::from_min_max(
            Pos2::new(rect.right() - 70.0, rect.top()),
            Pos2::new(rect.right() - 4.0, rect.bottom()),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(act_rect), |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                if tiny_vector_action(
                    ui,
                    ("rm_shelf", item.id),
                    "移出列表（不删原文件）",
                    c_muted(),
                    ACCENT_RED,
                    draw_close_icon,
                ) {
                    crate::shelf::remove(item.id);
                }
                if connected && !item.missing && !item.is_dir && dark_pill_button(ui, "发送", true)
                {
                    action = Some(CapsuleAction::SendShelfFile(item.id));
                }
            });
        });
    }
    action
}

/// 页签里的字离页签两边多远；三个都一样，切换时谁也不动。
const TAB_PAD: f32 = 14.0;

fn tab_font() -> FontId {
    medium_font(14.0)
}

fn text_width(painter: &egui::Painter, text: &str, font: FontId) -> f32 {
    let galley = painter.layout_no_wrap(text.to_owned(), font, Color32::WHITE);
    galley.size().x
}

/// 整排页签的底和每个页签的位置，以 `center` 为中心，宽度按字量。
fn place_tabs(painter: &egui::Painter, center: Pos2) -> (Rect, Vec<Rect>) {
    let widths: Vec<f32> = DeckTab::ALL
        .iter()
        .map(|(_, title)| (text_width(painter, title, tab_font()) + 2.0 * TAB_PAD).round())
        .collect();
    let bar = Rect::from_center_size(center, Vec2::new(widths.iter().sum::<f32>() + 6.0, 36.0));
    let mut left = bar.left() + 3.0;
    let tabs = widths.into_iter().map(|width| {
        let tab = Rect::from_min_size(Pos2::new(left, bar.top() + 3.0), Vec2::new(width, 30.0));
        left = tab.right();
        tab
    });
    let tabs = tabs.collect();
    (bar, tabs)
}

/// 返回点到的页签。
fn draw_tabs(ui: &egui::Ui, bar: Rect, tabs: &[Rect], current: DeckTab) -> Option<DeckTab> {
    let painter = ui.painter();
    let (track, thumb) = if c_dark() {
        (rgba(255, 255, 255, 16), rgba(255, 255, 255, 40))
    } else {
        (rgba(20, 28, 60, 16), rgba(255, 255, 255, 235))
    };
    painter.rect_filled(bar, bar.height() / 2.0, track);
    let mut clicked = None;
    for (&(tab, title), &rect) in DeckTab::ALL.iter().zip(tabs) {
        let resp = ui
            .interact(rect, ui.id().with(("deck_tab", title)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let ink = if tab == current {
            if !c_dark() {
                let shadow = egui::epaint::Shadow {
                    offset: [0, 2],
                    blur: 9,
                    spread: 0,
                    color: rgba(23, 28, 60, 70),
                };
                painter.add(shadow.as_shape(rect.shrink(1.0), 15.0));
            }
            painter.rect_filled(rect, 15.0, thumb);
            c_primary()
        } else if resp.hovered() {
            c_primary()
        } else {
            c_secondary()
        };
        let center = egui::Align2::CENTER_CENTER;
        painter.text(rect.center(), center, title, tab_font(), ink);
        if resp.clicked() {
            clicked = Some(tab);
        }
    }
    clicked
}

/// 状态徽章里的名字截到放得下：`room` 是徽章最多能多宽，圆环、延迟、电量先占掉它们的。
fn fit_status(
    painter: &egui::Painter,
    label: &str,
    rtt: Option<&str>,
    charge: Option<u8>,
    room: f32,
) -> String {
    const GAP: f32 = 7.0;
    let mut room = room - 20.0 - 14.0 - GAP;
    if let Some(rtt) = rtt {
        room -= GAP + text_width(painter, rtt, FontId::monospace(11.0));
    }
    if let Some(charge) = charge {
        let number = text_width(painter, &format!("{charge}%"), FontId::monospace(10.8));
        room -= GAP + 17.5 + 3.5 + number;
    }
    fit_to_width(painter, label, medium_font(12.5), room)
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::super::super::headless::{Headless, click, key};
    use super::*;

    /// 不开窗口跑整个展开面板。
    struct Deck {
        screen: Headless,
        snap: CapsuleSnapshot,
        clips: Vec<Entry>,
        tab: DeckTab,
        picker: Option<ModelPicker>,
        query: String,
        out: ExpandedOut,
    }

    impl Deck {
        fn new(tab: DeckTab) -> Self {
            let snap = CapsuleSnapshot {
                dark: false,
                mode: CapsuleMode::AlwaysVisible,
                edge: CapsuleEdge::Top,
                anchor_x: 0.5,
                monitor: None,
                click_action: ClipClickAction::Paste,
                shortcut_label: String::new(),
                running: true,
                phase: ConnectionPhase::Connected,
                control_state: ControlState::Controlled,
                locked: false,
                auto_lock: None,
                rtt_ms: Some(38),
                peer: None,
                active_device_id: None,
                active_device_name: Some("书房里那台很大的电脑".into()),
                active_device_battery: Some((100, true)),
                devices: Vec::new(),
                shelf_items: Vec::new(),
                displays: Vec::new(),
                displays_loading: true,
                peripherals: Vec::new(),
                peripherals_loading: false,
                local_read: None,
                keep_awake: false,
                display_modes: Default::default(),
                phone: Default::default(),
            };
            let mut deck = Self {
                screen: Headless::new(Vec2::new(680.0, 368.0)),
                snap,
                clips: vec![cliphist::test_entry("要粘贴的字")],
                tab,
                picker: None,
                query: String::new(),
                out: ExpandedOut::new(),
            };
            deck.frame(vec![]);
            deck
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.out = self.screen.frame(events, |ui| {
                draw_expanded_deck(
                    ui,
                    ui.max_rect(),
                    &self.snap,
                    &self.clips,
                    None,
                    &[],
                    1.0,
                    false,
                    &mut self.tab,
                    &mut None,
                    &mut None,
                    &mut self.picker,
                    Instant::now(),
                    &mut false,
                    &mut self.query,
                    &mut ClipFilter::All,
                    &mut 0,
                    &mut false,
                    &mut false,
                    &mut String::new(),
                    &mut String::new(),
                    &mut None,
                    &mut HashMap::new(),
                )
            });
        }

        fn click(&mut self, text: &str) {
            for events in click(self.screen.find(text).center()) {
                self.frame(events);
            }
        }
    }

    #[test]
    fn 收起的胶囊_看得见的内容变了才要重画() {
        let look = |change: fn(&mut CapsuleSnapshot)| {
            let mut snap = Deck::new(DeckTab::Clipboard).snap;
            change(&mut snap);
            CompactLook::of(&snap)
        };
        let before = look(|_| {});
        // 上面不显示的：内容照旧，不用画
        assert_eq!(before, look(|s| s.displays_loading = false));
        assert_eq!(before, look(|s| s.keep_awake = true));
        // 显示出来的，一样变了都要画
        let shown: [fn(&mut CapsuleSnapshot); 9] = [
            |s| s.dark = true,
            |s| s.edge = CapsuleEdge::Left,
            |s| s.phase = ConnectionPhase::Reconnecting,
            |s| s.control_state = ControlState::Local,
            |s| s.locked = true,
            |s| s.rtt_ms = Some(52),
            |s| s.active_device_name = Some("客厅的电脑".into()),
            |s| s.active_device_battery = Some((99, true)),
            |s| {
                s.peripherals.push(CapsulePeripheral {
                    name: "MX Master 3S Mouse".into(),
                    percent: Some(15),
                    estimated: false,
                    wired: false,
                    from_peer: false,
                    stale: false,
                });
            },
        ];
        for (at, change) in shown.into_iter().enumerate() {
            assert_ne!(before, look(change), "第 {at} 样");
        }
        // 延迟不高时不显示数字，小幅波动不用画
        assert_eq!(look(|s| s.rtt_ms = Some(3)), look(|s| s.rtt_ms = Some(4)));
    }

    #[test]
    fn 回车只在剪贴板页粘贴() {
        for &(tab, title) in DeckTab::ALL {
            let mut deck = Deck::new(tab);
            deck.frame(key(egui::Key::Enter));
            let pasted = matches!(deck.out.action, CapsuleAction::PasteClip { .. });
            assert_eq!(pasted, tab == DeckTab::Clipboard, "{title}");
        }
    }

    #[test]
    fn 切到手机屏页就去问现在的设置() {
        let mut deck = Deck::new(DeckTab::Clipboard);
        deck.click("手机屏");
        assert_eq!(deck.out.action, CapsuleAction::Phone(PhoneAction::Peek));
        assert_eq!(deck.tab, DeckTab::Phone);
        deck.frame(vec![]);
        assert!(deck.screen.shows("手机屏关着"));
    }

    #[test]
    fn 退出键先清搜索_再收名单_最后收胶囊() {
        let mut deck = Deck::new(DeckTab::Phone);
        deck.snap.phone = crate::phone_screen::Snapshot {
            phase: crate::phone_screen::Phase::Waiting,
            settings: Some(Default::default()),
            ..Default::default()
        };
        deck.picker = Some(ModelPicker {
            query: "mate".into(),
            ..ModelPicker::open()
        });
        deck.frame(key(egui::Key::Escape));
        assert_eq!(deck.picker.as_ref().map(|p| p.query.as_str()), Some(""));
        deck.frame(vec![egui::Event::Text("17".into())]);
        assert_eq!(
            deck.picker.as_ref().map(|p| p.query.as_str()),
            Some("17"),
            "清掉以后还能接着打字"
        );
        deck.frame(key(egui::Key::Escape));
        deck.frame(key(egui::Key::Escape));
        assert!(deck.picker.is_none());
        assert!(!deck.out.collapse);
        deck.frame(key(egui::Key::Escape));
        assert!(deck.out.collapse);
    }

    #[test]
    fn 切页签时顶栏不动_左边的名字不压到页签() {
        let places = |tab| {
            let deck = Deck::new(tab);
            let tabs = DeckTab::ALL.iter().map(|(_, title)| {
                // 「剪贴板」下面还有同名的小标题，页签先画
                let rect = deck.screen.find(title);
                (rect.min.x, rect.center().y)
            });
            (tabs.collect::<Vec<_>>(), deck)
        };
        let (first, deck) = places(DeckTab::Clipboard);
        for &(tab, title) in DeckTab::ALL {
            assert_eq!(places(tab).0, first, "{title}");
        }
        let battery = deck.screen.find("100%");
        assert!(
            battery.max.x + 16.0 <= first[0].0,
            "名字再长也要给页签让出来：{battery:?} {first:?}"
        );
    }
}
