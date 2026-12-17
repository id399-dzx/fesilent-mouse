//! 关于与诊断页，以及配对、忘记设备两个弹窗（从 views.rs 拆出，F-1072）。

use super::*;

impl App {
    pub(super) fn draw_about(&mut self, ui: &mut egui::Ui, cfg: &mut Config, _dirty: &mut bool) {
        let now = ui.ctx().input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        let running = self.handle.is_running();
        let connected = self.handle.status.connected() && running;
        let (_status_label, _status_fg, _status_bg) = if connected {
            ("已连接", GREEN, GREEN.gamma_multiply(0.10))
        } else if running {
            ("等待连接", PURPLE, purple_wash())
        } else {
            ("未连接", muted(), track())
        };
        let port = cfg.port.unwrap_or(config::DEFAULT_PEER_PORT);
        let addresses = local_network::connection_addresses(&self.local_ips, port);
        let primary_addr = addresses
            .first()
            .cloned()
            .unwrap_or_else(|| format!("UDP :{port}"));
        let log_dir = self
            .args
            .log_dir
            .clone()
            .or_else(crate::logging::default_log_dir);

        // 1. 运行与连接诊断 Bento 卡片
        card(ui, "", "", |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(medium_text("运行与连接诊断", 16.0));

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if primary_button(ui, "导出诊断包").clicked() {
                            self.diag_result = Some(if self.ui_preview {
                                "预览模式：未导出用户日志。".into()
                            } else {
                                match diag::export(self.args.log_dir.as_deref()) {
                                    Ok(path) => format!("已导出到：{}", path.display()),
                                    Err(error) => format!("导出失败：{error}"),
                                }
                            });
                        }
                        if let Some(dir) = &log_dir
                            && compact_button(ui, "打开日志目录").clicked()
                        {
                            if self.ui_preview {
                                self.diag_result = Some("预览模式：未打开日志目录。".into());
                            } else if !dir.exists() {
                                self.diag_result = Some("日志目录尚未创建。".into());
                            } else if let Err(error) = open_path(dir) {
                                self.diag_result = Some(error);
                            }
                        }
                    });
                },
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new({
                    "导出到桌面，包含最近 7 天的日志、设备配置和版本信息。"
                })
                .size(12.5)
                .color(muted()),
            );
            ui.add_space(10.0);

            let status_summary = self.handle.status_summary();
            let devices_summary = format!(
                "{} 台 · {}",
                cfg.devices.records.len(),
                if cfg.auto_start {
                    "自动连接已开"
                } else {
                    "手动连接"
                }
            );
            let draw_metric = |ui: &mut egui::Ui, label: &str, value: &str, mono: bool| {
                surface_well(ui, |ui| {
                    ui.label(RichText::new(label).size(11.5).color(muted()));
                    ui.add_space(3.0);
                    if mono {
                        ui.label(RichText::new(value).monospace().size(13.0).color(ink()));
                    } else {
                        ui.label(medium_text(value, 13.5));
                    }
                });
            };
            if ui.available_width() >= 600.0 {
                let gap = 10.0;
                let col_w = (ui.available_width() - gap * 2.0) / 3.0;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    ui.vertical(|ui| {
                        ui.set_width(col_w);
                        draw_metric(ui, "当前状态", &status_summary, false);
                    });
                    ui.vertical(|ui| {
                        ui.set_width(col_w);
                        draw_metric(ui, "本机监听地址", &primary_addr, true);
                    });
                    ui.vertical(|ui| {
                        ui.set_width(col_w);
                        draw_metric(ui, "已保存设备 · 连接方式", &devices_summary, false);
                    });
                });
            } else {
                draw_metric(ui, "当前状态", &status_summary, false);
                ui.add_space(6.0);
                draw_metric(ui, "本机监听地址", &primary_addr, true);
                ui.add_space(6.0);
                draw_metric(ui, "已保存设备 · 连接方式", &devices_summary, false);
            }

            let diag_notice = self.diag_result.clone();
            motion::animated_reveal(
                ui,
                ui.id().with("diag_result_notice"),
                diag_notice.is_some(),
                reduced_motion,
                |ui| {
                    if let Some(result) = &diag_notice {
                        ui.add_space(10.0);
                        notice(ui, result, PURPLE);
                    }
                },
            );
        });

        ui.add_space(12.0);

        // 2. 关于 Fesilent Mouse 卡片
        card(ui, "", "", |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 32.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    brand(ui, true);
                    tag_pill(
                        ui,
                        &format!("v{}", env!("CARGO_PKG_VERSION")),
                        PURPLE,
                        purple_wash(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let update_status = self.updater.status();
                        let checking = matches!(
                            update_status,
                            crate::updater::UpdateStatus::Checking
                                | crate::updater::UpdateStatus::Downloading { .. }
                        );
                        if compact_button(
                            ui,
                            if checking {
                                "检查中…"
                            } else {
                                "检查更新"
                            },
                        )
                        .clicked()
                            && !checking
                        {
                            if self.ui_preview {
                                self.diag_result = Some("预览模式：未联网检查更新。".into());
                            } else {
                                let proxy = self.proxy.clone();
                                self.updater.check(
                                    env!("CARGO_PKG_VERSION").to_string(),
                                    move || {
                                        let _ = proxy.send_event(UserEvent::PanelRepaint);
                                    },
                                );
                            }
                        }
                        tag_pill(ui, "Rust · egui 原生界面", muted(), track());
                    });
                },
            );
            let update_status = self.updater.status();
            match update_status {
                crate::updater::UpdateStatus::Idle | crate::updater::UpdateStatus::Checking => {}
                crate::updater::UpdateStatus::UpToDate { latest } => {
                    ui.add_space(8.0);
                    notice(
                        ui,
                        &format!("当前已是最新版本（远端最新：{latest}）。"),
                        GREEN,
                    );
                }
                crate::updater::UpdateStatus::Available(info) => {
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.label(
                            RichText::new(format!("发现新版本 {}（{}）", info.tag, info.name))
                                .size(12.5)
                                .color(PURPLE),
                        );
                        if primary_button(ui, "校验并安装更新").clicked() {
                            let proxy_repaint = self.proxy.clone();
                            let proxy_quit = self.proxy.clone();
                            self.updater.download_and_install(
                                info.clone(),
                                move || {
                                    let _ = proxy_quit.send_event(UserEvent::Menu("quit".into()));
                                },
                                move || {
                                    let _ = proxy_repaint.send_event(UserEvent::PanelRepaint);
                                },
                            );
                        }
                        link_pill(ui, "查看发布页", &info.html_url);
                    });
                }
                crate::updater::UpdateStatus::Downloading { tag } => {
                    ui.add_space(8.0);
                    notice(ui, &format!("正在下载 {tag} 并校验 SHA-256…"), PURPLE);
                }
                crate::updater::UpdateStatus::ReadyToRestart { tag, detail } => {
                    ui.add_space(8.0);
                    notice(ui, &format!("{tag}：{detail}"), GREEN);
                }
                crate::updater::UpdateStatus::Error(err) => {
                    ui.add_space(8.0);
                    notice(
                        ui,
                        &format!("更新检查失败：{err}"),
                        Color32::from_rgb(217, 119, 6),
                    );
                }
            }
            ui.add_space(10.0);
            surface_well(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    ui.label(
                        RichText::new("Bundle ID: com.fesilent.mouse")
                            .monospace()
                            .size(12.0)
                            .color(muted()),
                    );
                    ui.label(
                        RichText::new(format!("通信协议: QUIC / TLS · UDP {port}"))
                            .monospace()
                            .size(12.0)
                            .color(muted()),
                    );
                });
                ui.add_space(6.0);
                ui.label(
                    RichText::new("基于 Yujay-Z / MouseShare 的 Fork，保留原作者署名与项目来源。")
                        .size(13.0)
                        .color(ink()),
                );
                ui.add_space(2.0);
                ui.label(
                    RichText::new("上游尚未附加开源许可证，来源与权利边界详见仓库 NOTICE.md。")
                        .size(12.0)
                        .color(muted()),
                );
            });
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                link_pill(ui, "Fesilent 官网", "https://fesilent.com");
                link_pill(
                    ui,
                    "GitHub 源码",
                    "https://github.com/id399-dzx/fesilent-mouse",
                );
                link_pill(ui, "原作者与上游", "https://github.com/Yujay-Z/MouseShare");
            });
        });
    }

    pub(super) fn draw_pairing_dialog(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        let pending = self.handle.status.pending_pairing();
        let cache_id = egui::Id::new("pairing_modal_cache");
        if let Some(request) = &pending {
            ctx.data_mut(|data| {
                data.insert_temp(cache_id, (request.address.clone(), request.sas.clone()))
            });
        }
        let open = pending.is_some();
        let screen = ctx.screen_rect();
        let frame = self
            .motion
            .pairing_modal
            .update(open, screen.center(), now, reduced_motion);
        if !frame.visible {
            ctx.data_mut(|data| data.remove::<(String, String)>(cache_id));
            return;
        }
        let Some((address, sas)) = ctx.data(|data| data.get_temp::<(String, String)>(cache_id))
        else {
            return;
        };

        egui::Area::new(egui::Id::new("confirm_peer_pairing_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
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
            });

        egui::Area::new(egui::Id::new("confirm_peer_pairing"))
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
                            ui.set_width(350.0);
                            eyebrow(ui, "PAIR YOUR DEVICES");
                            ui.label(RichText::new("确认新设备").size(19.0).strong());
                            ui.add_space(4.0);
                            ui.label("请核对两台电脑上的配对码是否一致。");
                            ui.label(RichText::new(&address).small().monospace().color(muted()));
                            ui.add_space(12.0);
                            ui.label(RichText::new(&sas).monospace().size(34.0).color(purple()));
                            ui.add_space(12.0);
                            ui.add_enabled_ui(open, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    if secondary_button(ui, "拒绝").clicked() {
                                        self.handle.status.decide_pairing(false);
                                    }
                                    if primary_button(ui, "一致，确认配对").clicked() {
                                        self.handle.status.decide_pairing(true);
                                    }
                                });
                            });
                        });
                });
                let panel_rect = resp.response.rect;
                if panel_rect.is_finite()
                    && let Ok(engine) = self.motion.glass.lock()
                {
                    let pad = Vec2::new(22.0, 26.0);
                    let canvas_rect =
                        egui::Rect::from_min_max(panel_rect.min - pad, panel_rect.max + pad);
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
                    ui.painter()
                        .set(glass_idx, engine.make_lens_shape(canvas_rect, params));
                }
                if (frame.scale - 1.0).abs() > 1e-3 && panel_rect.is_finite() {
                    let center = panel_rect.center().to_vec2();
                    let transform =
                        egui::emath::TSTransform::from_translation(center * (1.0 - frame.scale))
                            * egui::emath::TSTransform::from_scaling(frame.scale);
                    ctx.transform_layer_shapes(ui.layer_id(), transform);
                }
            });

        if frame.animating {
            ctx.request_repaint();
        }
    }

    pub(super) fn draw_forget_confirmation(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|input| input.time);
        let reduced_motion = self.motion.prefers_reduced_motion(now);
        if self.confirm_forget_devices
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.confirm_forget_devices = false;
        }
        let open = self.confirm_forget_devices;
        let screen = ctx.screen_rect();
        let frame = self
            .motion
            .forget_modal
            .update(open, screen.center(), now, reduced_motion);
        if !frame.visible {
            return;
        }

        egui::Area::new(egui::Id::new("forget_paired_devices_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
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
                if open && resp.clicked() {
                    self.confirm_forget_devices = false;
                }
            });

        egui::Area::new(egui::Id::new("forget_paired_devices"))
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
                            ui.set_width(350.0);
                            ui.label(RichText::new("忘记已配对设备？").size(18.0).strong());
                            ui.add_space(6.0);
                            ui.label(
                                "当前连接会停止。请在两台电脑上都先忘记已配对设备，再重新连接并核对配对码。",
                            );
                            ui.label(
                                RichText::new("本机身份与其他设置会保留。")
                                    .small()
                                    .color(muted()),
                            );
                            ui.add_space(12.0);
                            ui.add_enabled_ui(open, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    if secondary_button(ui, "取消").clicked() {
                                        self.confirm_forget_devices = false;
                                    }
                                    if primary_button(ui, "忘记并断开").clicked() {
                                        self.confirm_forget_devices = false;
                                        if self.ui_preview {
                                            self.connection_notice =
                                                Some("预览模式：未修改已配对设备。".into());
                                        } else {
                                            self.pending_forget_device = None;
                                            self.forget_all_pending = true;
                                            self.handle.forget_devices();
                                            self.connection_notice = Some(
                                                "正在清除本机配对记录；请在另一台电脑上也先忘记设备，再重新连接。"
                                                    .into(),
                                            );
                                        }
                                    }
                                });
                            });
                        });
                });
                let panel_rect = resp.response.rect;
                if panel_rect.is_finite()
                    && let Ok(engine) = self.motion.glass.lock()
                {
                    let pad = Vec2::new(22.0, 26.0);
                    let canvas_rect =
                        egui::Rect::from_min_max(panel_rect.min - pad, panel_rect.max + pad);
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
                    ui.painter()
                        .set(glass_idx, engine.make_lens_shape(canvas_rect, params));
                }
                if (frame.scale - 1.0).abs() > 1e-3 && panel_rect.is_finite() {
                    let center = panel_rect.center().to_vec2();
                    let transform = egui::emath::TSTransform::from_translation(
                        center * (1.0 - frame.scale),
                    ) * egui::emath::TSTransform::from_scaling(frame.scale);
                    ctx.transform_layer_shapes(ui.layer_id(), transform);
                }
            });

        if frame.animating {
            ctx.request_repaint();
        }
    }
}
