//! macOS 跨屏拖放「接收窗口」（T-508）：拖着文件离开本机时，把一个几乎透明的小窗口
//! 移到光标下，在窗口里注入几次轻微的拖动，让拖放会话认出这个窗口是落点（winit 回报
//! HoveredFile），再在原处注入抬起——Finder 把这次拖放当作「被接收」正常结束：不播放
//! 弹回原处的动画，也不移动原文件（winit 窗口只读取路径、不做文件操作）。
//!
//! 安全：只有确认拖放已进入接收窗口才抬起左键；否则先 Esc 取消再抬起，绝不让文件
//! 落到接收窗口下面的其它窗口或桌面上。

#![cfg(target_os = "macos")]

use std::time::{Duration, Instant};

use winit::event_loop::ActiveEventLoop;
use winit::raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
use winit::window::{Window, WindowId, WindowLevel};

/// 接收窗口边长（逻辑点）。
const SIZE: f64 = 96.0;
/// 置顶后等窗口服务器排好层级再注入拖动。
const ORDER_DELAY: Duration = Duration::from_millis(50);
/// 在窗口内轻微移动的轨迹（相对光标的偏移，逻辑点），最后回到原处。
const WIGGLE: [(f64, f64); 4] = [(8.0, 0.0), (8.0, 6.0), (3.0, 3.0), (0.0, 0.0)];
/// 两次拖动之间的间隔。
const WIGGLE_STEP: Duration = Duration::from_millis(16);
/// 拖动完仍未收到 HoveredFile 的等待上限；超时即取消（不抬起到别处）。
const HOVER_TIMEOUT: Duration = Duration::from_millis(400);
/// 抬起后等待 DroppedFile 的上限。
const DROP_TIMEOUT: Duration = Duration::from_millis(600);
/// 接住后稍留片刻再收起（让拖放会话完全结束）。
const LINGER: Duration = Duration::from_millis(80);

#[derive(Debug, Clone, Copy)]
enum Phase {
    Idle,
    Placed {
        at: (f64, f64),
        since: Instant,
    },
    Wiggling {
        at: (f64, f64),
        step: usize,
        since: Instant,
    },
    /// 拖动已注入，等拖放会话认出接收窗口（HoveredFile）。
    AwaitHover {
        at: (f64, f64),
        since: Instant,
    },
    /// 已在接收窗口内抬起，等 DroppedFile。
    Released {
        since: Instant,
    },
    Caught {
        since: Instant,
    },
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

    /// 把接收窗口移到光标下并置顶（不抢焦点），稍后注入拖动。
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

    /// winit HoveredFile：拖放会话已认出接收窗口，在原处抬起。
    pub(super) fn on_hovered(&mut self) {
        if let Phase::Wiggling { at, .. } | Phase::AwaitHover { at, .. } = self.phase {
            ms_platform_macos::drag::post_left_up(at.0, at.1);
            self.phase = Phase::Released {
                since: Instant::now(),
            };
        }
    }

    /// winit DroppedFile：已接住。
    pub(super) fn on_dropped(&mut self) {
        if !matches!(self.phase, Phase::Idle | Phase::Caught { .. }) {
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

    fn give_up(&mut self, why: &str) {
        tracing::warn!(target: "mouseshare::clip", why, "接收窗口未接住拖放，改为取消");
        ms_platform_macos::drag::abort_held_drag();
        self.hide();
    }

    pub(super) fn tick(&mut self, now: Instant) {
        match self.phase {
            Phase::Idle => {}
            Phase::Placed { at, since } if now.duration_since(since) >= ORDER_DELAY => {
                self.phase = Phase::Wiggling {
                    at,
                    step: 0,
                    since: now - WIGGLE_STEP,
                };
                self.tick(now);
            }
            Phase::Wiggling { at, step, since } if now.duration_since(since) >= WIGGLE_STEP => {
                let (dx, dy) = WIGGLE[step];
                ms_platform_macos::drag::post_drag_to(at.0 + dx, at.1 + dy);
                self.phase = if step + 1 < WIGGLE.len() {
                    Phase::Wiggling {
                        at,
                        step: step + 1,
                        since: now,
                    }
                } else {
                    Phase::AwaitHover { at, since: now }
                };
            }
            Phase::AwaitHover { since, .. } if now.duration_since(since) >= HOVER_TIMEOUT => {
                self.give_up("拖放未进入接收窗口");
            }
            Phase::Released { since } if now.duration_since(since) >= DROP_TIMEOUT => {
                self.give_up("已抬起但未收到落下");
            }
            Phase::Caught { since } if now.duration_since(since) >= LINGER => self.hide(),
            _ => {}
        }
    }

    pub(super) fn next_wake(&self) -> Option<Instant> {
        match self.phase {
            Phase::Idle => None,
            Phase::Placed { since, .. } => Some(since + ORDER_DELAY),
            Phase::Wiggling { since, .. } => Some(since + WIGGLE_STEP),
            Phase::AwaitHover { since, .. } => Some(since + HOVER_TIMEOUT),
            Phase::Released { since } => Some(since + DROP_TIMEOUT),
            Phase::Caught { since } => Some(since + LINGER),
        }
    }
}
