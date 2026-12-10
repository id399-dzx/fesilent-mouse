//! macOS 跨屏拖放「接收窗口」（T-508）：拖着文件离开本机时，把一个几乎透明的小窗口
//! 移到光标下并注入拖动+抬起，让 Finder 把这次拖放当作「被接收」正常结束——不播放
//! 弹回原处的动画，也不移动原文件（winit 窗口只读取路径、不做文件操作）。
//! 没接住（超时）就退回 Esc 取消并抬起左键。

#![cfg(target_os = "macos")]

use std::time::{Duration, Instant};

use winit::event_loop::ActiveEventLoop;
use winit::raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
use winit::window::{Window, WindowId, WindowLevel};

/// 接收窗口边长（逻辑点）。
const SIZE: f64 = 56.0;
/// 置顶后等窗口服务器排好层级再注入抬起。
const ORDER_DELAY: Duration = Duration::from_millis(40);
/// 注入抬起后等待 Finder 交付拖放的上限。
const TIMEOUT: Duration = Duration::from_millis(700);
/// 接住后稍留片刻再收起（让拖放会话完全结束）。
const LINGER: Duration = Duration::from_millis(80);

#[derive(Debug, Clone, Copy)]
enum Phase {
    Idle,
    Placed { at: (f64, f64), since: Instant },
    Posted { since: Instant },
    Caught { since: Instant },
}

pub(super) struct DropCatcher {
    window: Window,
    phase: Phase,
}

fn ns_view(window: &Window) -> Option<*mut std::ffi::c_void> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::AppKit(appkit) => Some(appkit.ns_view.as_ptr()),
        _ => None,
    }
}

impl DropCatcher {
    pub(super) fn new(event_loop: &ActiveEventLoop) -> Result<Self, String> {
        let attrs = Window::default_attributes()
            .with_title("Fesilent Mouse 拖放接收")
            .with_decorations(false)
            .with_resizable(false)
            .with_transparent(true)
            .with_visible(false)
            .with_active(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_inner_size(winit::dpi::LogicalSize::new(SIZE, SIZE));
        let window = event_loop
            .create_window(attrs)
            .map_err(|e| format!("创建拖放接收窗口失败：{e}"))?;
        let configured =
            ns_view(&window).is_some_and(ms_platform_macos::window::configure_drop_catcher);
        if !configured {
            return Err("配置拖放接收窗口失败".into());
        }
        Ok(Self {
            window,
            phase: Phase::Idle,
        })
    }

    pub(super) fn id(&self) -> WindowId {
        self.window.id()
    }

    /// 把接收窗口移到光标下并置顶（不抢焦点），稍后注入抬起。
    pub(super) fn catch(&mut self) {
        let Some((x, y)) = ms_platform_macos::window::cursor_position() else {
            ms_platform_macos::drag::abort_held_drag();
            return;
        };
        self.window
            .set_outer_position(winit::dpi::LogicalPosition::new(
                x - SIZE / 2.0,
                y - SIZE / 2.0,
            ));
        if let Some(view) = ns_view(&self.window) {
            ms_platform_macos::window::order_front_without_focus(view);
        }
        self.phase = Phase::Placed {
            at: (x, y),
            since: Instant::now(),
        };
    }

    /// 收到 winit 的 DroppedFile：已接住。
    pub(super) fn on_dropped(&mut self) {
        if matches!(self.phase, Phase::Placed { .. } | Phase::Posted { .. }) {
            tracing::info!(target: "mouseshare::clip", "拖放已由接收窗口接住（源端不弹回）");
            self.phase = Phase::Caught {
                since: Instant::now(),
            };
        }
    }

    fn hide(&mut self) {
        if let Some(view) = ns_view(&self.window) {
            ms_platform_macos::window::order_out(view);
        }
        self.phase = Phase::Idle;
    }

    pub(super) fn tick(&mut self, now: Instant) {
        match self.phase {
            Phase::Idle => {}
            Phase::Placed { at, since } if now.duration_since(since) >= ORDER_DELAY => {
                ms_platform_macos::drag::post_drop_at(at.0, at.1);
                self.phase = Phase::Posted { since: now };
            }
            Phase::Posted { since } if now.duration_since(since) >= TIMEOUT => {
                tracing::warn!(target: "mouseshare::clip", "接收窗口未接住拖放，改为取消");
                ms_platform_macos::drag::abort_held_drag();
                self.hide();
            }
            Phase::Caught { since } if now.duration_since(since) >= LINGER => self.hide(),
            _ => {}
        }
    }

    pub(super) fn next_wake(&self) -> Option<Instant> {
        match self.phase {
            Phase::Idle => None,
            Phase::Placed { since, .. } => Some(since + ORDER_DELAY),
            Phase::Posted { since } => Some(since + TIMEOUT),
            Phase::Caught { since } => Some(since + LINGER),
        }
    }
}
