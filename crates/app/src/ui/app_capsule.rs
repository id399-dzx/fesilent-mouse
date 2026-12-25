//! 胶囊与亮度 / 电量服务的接线：快照、动作处理、待发文件发送（从 ui.rs 拆出，F-1072）。

use super::*;

impl App {
    /// 懒启动后台显示器亮度/DDC 与外设电量服务（供胶囊、主窗口与托盘面板共用）。
    pub(super) fn ensure_brightness_service(&mut self) {
        if self.display_service.is_none() {
            let proxy = std::sync::Mutex::new(self.proxy.clone());
            let preview = self.ui_preview;
            let service = crate::display_settings::DisplayService::spawn(
                move || {
                    if preview {
                        Some(crate::display_settings::preview_backend())
                    } else {
                        platform_display_modes()
                    }
                },
                move || {
                    if let Ok(proxy) = proxy.lock() {
                        let _ = proxy.send_event(UserEvent::PanelRepaint);
                    }
                },
            );
            service.refresh();
            self.display_service = Some(service);
        }
        if self.brightness.is_some() {
            return;
        }
        let proxy = std::sync::Mutex::new(self.proxy.clone());
        let preview = self.ui_preview;
        let service = crate::brightness::BrightnessService::spawn(
            move || {
                if preview {
                    Some(crate::brightness::preview_backend())
                } else {
                    platform_brightness()
                }
            },
            move || {
                if preview {
                    Some(crate::brightness::preview_batteries())
                } else {
                    platform_batteries()
                }
            },
            move || {
                if let Ok(proxy) = proxy.lock() {
                    let _ = proxy.send_event(UserEvent::PanelRepaint);
                }
            },
        );
        service.refresh();
        self.brightness = Some(service);
    }

    /// 预先创建顶部液态玻璃状态胶囊窗口，并按用户设置同步常驻或隐藏形态。
    pub(super) fn ensure_status_capsule(&mut self, event_loop: &ActiveEventLoop) {
        self.ensure_brightness_service();
        if self.status_capsule.is_none() && !self.status_capsule_failed {
            // SAFETY: 在事件循环回调（主线程、循环活跃）中创建胶囊 GL 上下文。
            match unsafe { status_capsule::StatusCapsule::new(event_loop) } {
                Ok(mut capsule) => {
                    let (mode, edge, anchor_x, monitor, keep_awake) = self
                        .config
                        .lock()
                        .map(|c| {
                            (
                                c.capsule_mode,
                                c.capsule_edge,
                                c.capsule_anchor_x,
                                c.capsule_monitor.clone(),
                                c.keep_awake,
                            )
                        })
                        .unwrap_or((
                            config::CapsuleMode::AlwaysVisible,
                            config::CapsuleEdge::Top,
                            0.5,
                            None,
                            false,
                        ));
                    if keep_awake && !self.ui_preview {
                        let _ = crate::brightness::set_keep_awake(true);
                    }
                    capsule.sync_anchor(edge, anchor_x, monitor.as_deref());
                    capsule.sync_mode(mode);
                    if self.ui_preview
                        && let Ok(val) = std::env::var("FESILENT_UI_PREVIEW_CAPSULE")
                    {
                        capsule.apply_preview_override(val.trim());
                    }
                    self.status_capsule = Some(capsule);
                    self.current_overlay = Some(OverlayKind::Capsule);
                }
                Err(error) => {
                    tracing::warn!(target: "mouseshare::ui", %error, "顶部状态胶囊不可用，本次运行不再尝试");
                    self.status_capsule_failed = true;
                    self.current_overlay = Some(OverlayKind::Capsule);
                }
            }
        }
    }

    /// 合并本机与对端的外设，Windows 保留不同来源的同名设备。
    pub(super) fn merged_peripherals(
        &self,
        active_id: Option<&str>,
    ) -> Vec<status_capsule::CapsulePeripheral> {
        let local = self
            .brightness
            .as_ref()
            .map(|service| service.snapshot().peripherals)
            .unwrap_or_default();
        self.combine_peripherals(active_id, local)
    }

    pub(super) fn combine_peripherals(
        &self,
        active_id: Option<&str>,
        local: Vec<ms_platform::battery::Peripheral>,
    ) -> Vec<status_capsule::CapsulePeripheral> {
        let mut out = Vec::with_capacity(local.len());
        {
            for p in local {
                out.push(status_capsule::CapsulePeripheral {
                    name: p.name,
                    percent: p.percent,
                    estimated: p.estimated,
                    wired: p.wired,
                    stale: p.stale,
                    from_peer: false,
                });
            }
        }
        for p in self.handle.status.peer_peripherals(active_id) {
            {
                out.push(status_capsule::CapsulePeripheral {
                    name: p.name,
                    percent: p.percent,
                    estimated: p.estimated,
                    wired: p.wired,
                    stale: !self.handle.status.connected(),
                    from_peer: true,
                });
            }
        }
        out
    }

    pub(super) fn capsule_snapshot(&self) -> status_capsule::CapsuleSnapshot {
        let cfg = self
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let active_id = cfg.devices.active_target.clone();
        let active_name = active_id
            .as_deref()
            .and_then(|id| cfg.devices.record(id))
            .map(|r| r.name.clone())
            .or_else(|| cfg.connect.clone());
        let peer = self.handle.status.peer_fingerprint();
        let active_id = peer
            .map(|fp| ms_core::topology::DeviceId::from_fingerprint(fp).to_string())
            .or(active_id);
        let active_name = if peer.is_some() {
            active_id
                .as_deref()
                .and_then(|id| cfg.devices.record(id))
                .map(|r| r.name.clone())
                .or_else(|| self.handle.status.peer_address())
        } else {
            active_name
        };
        let devices = cfg
            .devices
            .records
            .iter()
            .map(|r| status_capsule::CapsuleDevice {
                id: r.fingerprint.clone(),
                name: r.name.clone(),
                battery: self.handle.status.battery_for_fingerprint(&r.fingerprint),
                busy: self.handle.status.peer_busy(&r.fingerprint),
            })
            .collect();
        let devices = windows_ui::active_first(devices, active_id.as_deref());
        let active_device_battery = self.handle.status.active_peer_battery().or_else(|| {
            active_id
                .as_deref()
                .and_then(|fp| self.handle.status.battery_for_fingerprint(fp))
        });
        let dark = effective_dark_mode(cfg.theme_mode);
        let shelf_items = crate::shelf::snapshot(self.ui_preview);
        let panel_state = self
            .brightness
            .as_ref()
            .map(|s| s.snapshot())
            .unwrap_or_default();
        // 胶囊收起时也要显示外设电量：面板还没读过时用广播缓存（5 分钟内的读数），
        // 并在后台补读一次（refresh_batteries 自带 60 秒节流）。
        let local = if panel_state.batteries_read {
            panel_state.peripherals
        } else {
            if let Some(service) = &self.brightness {
                service.refresh_batteries(false);
            }
            crate::battery::local_peripherals()
                .into_iter()
                .map(|p| ms_platform::battery::Peripheral {
                    id: p.name.clone(),
                    name: p.name,
                    percent: p.percent,
                    estimated: p.estimated,
                    wired: p.wired,
                    stale: false,
                })
                .collect()
        };
        let peripherals = self.combine_peripherals(active_id.as_deref(), local);
        let display_modes = self
            .display_service
            .as_ref()
            .map(|s| s.snapshot())
            .unwrap_or_default();
        #[cfg(target_os = "macos")]
        let phone = views::page_phone::capsule_line(&self.phone_snapshot());
        #[cfg(not(target_os = "macos"))]
        let phone = None;
        status_capsule::CapsuleSnapshot {
            display_modes,
            phone,
            dark,
            mode: cfg.capsule_mode,
            edge: cfg.capsule_edge,
            anchor_x: cfg.capsule_anchor_x,
            monitor: cfg.capsule_monitor.clone(),
            click_action: cfg.clip_click_action,
            shortcut_label: cfg.capsule_shortcut.label(),
            running: self.handle.is_running(),
            phase: self.handle.status.displayed_phase(),
            control_state: self.handle.status.control_state(),
            locked: self.handle.status.local_locked(),
            auto_lock_reason: self.handle.status.auto_lock_reason(),
            rtt_ms: self.handle.status.rtt_ms(),
            peer,
            active_device_id: active_id,
            active_device_name: active_name,
            active_device_battery,
            devices,
            shelf_items,
            displays: panel_state.displays,
            displays_loading: panel_state.loading,
            peripherals,
            local_read: panel_state.local_read,
            peripherals_loading: panel_state.batteries_loading,
            keep_awake: cfg.keep_awake,
        }
    }

    /// 执行用户在胶囊或主工作台触发的剪贴板直贴/复制动作。
    pub(super) fn trigger_clip_action(
        &mut self,
        id: u64,
        paste: bool,
        plain_text: bool,
        from_capsule: bool,
    ) {
        let Some(entry) = cliphist::snapshot().into_iter().find(|e| e.id == id) else {
            return;
        };
        let Some(content) = entry.refill else {
            self.clip_result = Some("该条目超过大小上限，仅保留预览。".into());
            return;
        };
        let (mode, toasts_on) = self
            .config
            .lock()
            .map(|c| (c.capsule_mode, c.capsule_toasts))
            .unwrap_or((config::CapsuleMode::AlwaysVisible, true));
        if from_capsule
            && paste
            && let Some(capsule) = self.status_capsule.as_mut()
        {
            capsule.collapse_for_paste(mode);
        }
        if self.ui_preview {
            let msg = if paste {
                "预览模式：已模拟一键直贴。".to_owned()
            } else {
                "预览模式：未写入系统剪贴板。".to_owned()
            };
            self.clip_result = Some(msg.clone());
            if toasts_on && let Some(capsule) = self.status_capsule.as_mut() {
                capsule.show_toast(
                    status_capsule::CapsuleToast::info(
                        "预览",
                        "剪贴板操作",
                        msg,
                        egui::Color32::from_rgb(79, 70, 229),
                    ),
                    mode,
                );
            }
            return;
        }
        let outcome: Result<String, String> = if paste {
            match daemon::paste_clipboard(&content, plain_text) {
                Ok(true) => Ok(if plain_text {
                    "已以纯文本直贴到原窗口。".into()
                } else {
                    "已一键直贴到原窗口。".into()
                }),
                Ok(false) => Ok("已复制到剪贴板（授予辅助功能权限后可自动粘贴）。".into()),
                Err(error) => Err(format!("粘贴失败：{error}")),
            }
        } else {
            let payload = if plain_text {
                match &content {
                    ms_platform::ClipboardContent::Html(h) => {
                        ms_platform::ClipboardContent::Text(ms_platform::html_to_text(h))
                    }
                    other => other.clone(),
                }
            } else {
                content
            };
            daemon::write_clipboard(&payload)
                .map(|()| "已复制到本机剪贴板，可以粘贴。".into())
                .map_err(|error| format!("复制失败：{error}"))
        };
        match outcome {
            Ok(msg) => {
                self.clip_result = Some(msg.clone());
                if !from_capsule
                    && toasts_on
                    && let Some(capsule) = self.status_capsule.as_mut()
                {
                    capsule.show_toast(
                        status_capsule::CapsuleToast::info(
                            "剪贴板",
                            "操作完成",
                            msg,
                            egui::Color32::from_rgb(22, 163, 74),
                        ),
                        mode,
                    );
                }
            }
            Err(err) => {
                self.clip_result = Some(err.clone());
                if toasts_on && let Some(capsule) = self.status_capsule.as_mut() {
                    capsule.show_toast(
                        status_capsule::CapsuleToast::info(
                            "失败",
                            "剪贴板失败",
                            err,
                            egui::Color32::from_rgb(220, 38, 38),
                        ),
                        mode,
                    );
                }
            }
        }
    }

    pub(super) fn handle_capsule_action(
        &mut self,
        action: status_capsule::CapsuleAction,
        _snapshot: &status_capsule::CapsuleSnapshot,
    ) {
        use status_capsule::CapsuleAction;
        match action {
            CapsuleAction::None => {}
            CapsuleAction::ToggleLock => {
                let next = !self.handle.status.local_locked();
                self.handle.status.request_local_lock(next);
            }
            CapsuleAction::ToggleRunning => {
                self.on_menu("toggle");
            }
            CapsuleAction::SelectDevice(id) => {
                let mut cfg = self
                    .config
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                let mut dirty = false;
                self.connect_saved_device(&mut cfg, &mut dirty, &id);
                if self.form_error.is_some() {
                    self.section = views::Section::Connection;
                    self.activate_window();
                    self.redraw();
                }
            }
            CapsuleAction::OpenWorkspace => {
                {
                    self.section = views::Section::Connection;
                }
                self.activate_window();
                self.redraw();
            }
            CapsuleAction::PasteClip { id, plain_text } => {
                self.trigger_clip_action(id, true, plain_text, true);
            }
            CapsuleAction::CopyClip { id, plain_text } => {
                self.trigger_clip_action(id, false, plain_text, true);
            }
            CapsuleAction::DecideTransfer(id, approve) => {
                transfers::center().decide(id, approve);
            }
            CapsuleAction::CancelTransfer(id) => {
                transfers::center().cancel(id);
            }
            CapsuleAction::SendShelfFile(id) => {
                let paths = crate::shelf::path_by_id(id).into_iter().collect();
                self.send_shelf_to(_snapshot.peer, paths);
            }
            CapsuleAction::SendBatch(paths) => self.send_shelf_to(_snapshot.peer, paths),
            CapsuleAction::MoveAnchor {
                edge,
                anchor_x,
                monitor,
            } => {
                let mut cfg = self
                    .config
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                cfg.capsule_edge = edge;
                cfg.capsule_anchor_x = anchor_x.clamp(0.05, 0.95);
                cfg.capsule_monitor = monitor;
                self.store_config(&cfg);
            }
            CapsuleAction::SetMode(mode) => {
                let mut cfg = self
                    .config
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                cfg.capsule_mode = mode;
                self.store_config(&cfg);
                if let Some(capsule) = self.status_capsule.as_mut() {
                    capsule.sync_mode(mode);
                }
            }
            CapsuleAction::RefreshBatteries => {
                self.ensure_brightness_service();
                if let Some(service) = &self.brightness {
                    service.refresh_batteries(true);
                }
            }
            CapsuleAction::RefreshDisplays => {
                self.ensure_brightness_service();
                if let Some(service) = &self.brightness {
                    service.refresh();
                }
                if let Some(service) = &self.display_service {
                    service.refresh();
                }
            }
            CapsuleAction::DisplayChange { id, change } => {
                if let Some(service) = &self.display_service {
                    service.apply(&id, change);
                }
            }
            CapsuleAction::DisplayKeep => {
                if let Some(service) = &self.display_service {
                    service.keep();
                }
            }
            CapsuleAction::DisplayRevert => {
                if let Some(service) = &self.display_service {
                    service.revert();
                }
            }
            CapsuleAction::OpenSystemDisplays => {
                #[cfg(target_os = "macos")]
                if let Err(error) = std::process::Command::new("open")
                    .arg("x-apple.systempreferences:com.apple.Displays-Settings.extension")
                    .spawn()
                {
                    tracing::warn!(target: "mouseshare::ui", %error, "打开系统显示设置失败");
                }
            }
            CapsuleAction::DisplayBrightnessDrag { id, percent } => {
                self.ensure_brightness_service();
                if let Some(service) = &self.brightness {
                    service.drag(&id, percent);
                }
            }
            CapsuleAction::DisplayBrightnessRelease { id, percent } => {
                self.ensure_brightness_service();
                if let Some(service) = &self.brightness {
                    service.release(&id, percent);
                }
            }
            CapsuleAction::AllDisplaysBrightness { percent, release } => {
                self.ensure_brightness_service();
                if let Some(service) = &self.brightness {
                    let ids: Vec<String> = service
                        .snapshot()
                        .displays
                        .into_iter()
                        .filter(|d| d.unsupported.is_none())
                        .map(|d| d.id)
                        .collect();
                    for id in ids {
                        if release {
                            service.release(&id, percent);
                        } else {
                            service.drag(&id, percent);
                        }
                    }
                }
            }
            CapsuleAction::DisplayContrastDrag { id, percent } => {
                self.ensure_brightness_service();
                if let Some(service) = &self.brightness {
                    service.drag_contrast(&id, percent);
                }
            }
            CapsuleAction::DisplayContrast { id, percent } => {
                self.ensure_brightness_service();
                if let Some(service) = &self.brightness {
                    service.set_contrast(&id, percent);
                }
            }
            CapsuleAction::DisplayVolumeDrag { id, percent } => {
                self.ensure_brightness_service();
                if let Some(service) = &self.brightness {
                    service.drag_volume(&id, percent);
                }
            }
            CapsuleAction::DisplayVolume { id, percent } => {
                self.ensure_brightness_service();
                if let Some(service) = &self.brightness {
                    service.set_volume(&id, percent);
                }
            }
            CapsuleAction::DisplayInputSource { id, code } => {
                self.ensure_brightness_service();
                if let Some(service) = &self.brightness {
                    service.set_input_source(&id, code);
                }
            }
            CapsuleAction::ToggleKeepAwake => {
                let mut cfg = self
                    .config
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                cfg.keep_awake = !cfg.keep_awake;
                if !self.ui_preview {
                    let _ = crate::brightness::set_keep_awake(cfg.keep_awake);
                }
                self.store_config(&cfg);
            }
            CapsuleAction::SleepDisplay => {
                if !self.ui_preview {
                    crate::brightness::sleep_display();
                }
            }
        }
    }

    /// 将文件中转架选定文件通过既有 QUIC 后台通道直传对端。
    pub(super) fn send_shelf_to(&mut self, _peer: Option<[u8; 32]>, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let (mode, toasts_on) = self
            .config
            .lock()
            .map(|c| (c.capsule_mode, c.capsule_toasts))
            .unwrap_or((config::CapsuleMode::AlwaysVisible, true));
        if self.ui_preview {
            let msg = format!("预览模式：已模拟发送 {} 个待发文件。", paths.len());
            self.settings_notice = Some((msg.clone(), std::time::Instant::now()));
            if toasts_on && let Some(capsule) = self.status_capsule.as_mut() {
                capsule.show_toast(
                    status_capsule::CapsuleToast::info(
                        "待发文件",
                        "预览发送",
                        msg,
                        egui::Color32::from_rgb(79, 70, 229),
                    ),
                    mode,
                );
            }
            return;
        }
        if !self.handle.status.connected() {
            self.form_error = Some("请先连接另一台电脑，再发送待发文件。".into());
            return;
        }
        let count = paths.len();
        if paths.iter().any(|p| !p.is_file())
            || !_peer.is_some_and(|fp| self.handle.status.queue_for_peer(fp, paths))
        {
            self.form_error = Some("文件或连接目标已变化，请核对待发文件后再发送。".into());
            self.section = views::Section::Sharing;
            self.activate_window();
            self.redraw();
            return;
        }
        if toasts_on && let Some(capsule) = self.status_capsule.as_mut() {
            capsule.show_toast(
                status_capsule::CapsuleToast::info(
                    "发送中",
                    "开始发送待发文件",
                    format!("正在发往另一台（{count} 个文件）"),
                    egui::Color32::from_rgb(79, 70, 229),
                ),
                mode,
            );
        }
    }
}
