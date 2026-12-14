//! 前台交还的判定（纯逻辑，可在任何平台单测；F-1063）。
//!
//! 实测：本程序自己的窗口在前台时开始转发键鼠，低级键盘钩子收不到按键（两端日志 +
//! 用户复现「点过本软件窗口再移到 Mac 键盘就失效，点别的窗口回来就好」）。开始转发时若
//! 前台是本程序窗口，就把前台交给 Z 序里下一个「用户能看见的他人窗口」，找不到交给桌面。

/// 一个顶层窗口在挑选交还目标时需要的属性。
#[derive(Debug, Clone, Copy, Default)]
pub struct WindowTraits {
    pub visible: bool,
    pub minimized: bool,
    /// 属于本程序进程。
    pub own_process: bool,
    /// 工具窗口（浮层、提示条等，不出现在任务栏）。
    pub tool_window: bool,
    /// 被 DWM 隐藏（后台 UWP 窗口等，看不见但仍在 Z 序里）。
    pub cloaked: bool,
    /// 有标题文字（无标题的多为辅助窗口）。
    pub has_title: bool,
}

/// 是否适合接手前台：用户看得见、可交互、不是本程序的普通窗口。
pub fn is_handoff_candidate(window: WindowTraits) -> bool {
    window.visible
        && !window.minimized
        && !window.own_process
        && !window.tool_window
        && !window.cloaked
        && window.has_title
}

#[cfg(test)]
mod tests {
    use super::*;

    fn normal() -> WindowTraits {
        WindowTraits {
            visible: true,
            has_title: true,
            ..WindowTraits::default()
        }
    }

    #[test]
    fn 他人可见的普通窗口可以接手() {
        assert!(is_handoff_candidate(normal()));
    }

    #[test]
    fn 本程序窗口_隐藏_最小化_工具窗_被隐藏_无标题都不接手() {
        for window in [
            WindowTraits {
                own_process: true,
                ..normal()
            },
            WindowTraits {
                visible: false,
                ..normal()
            },
            WindowTraits {
                minimized: true,
                ..normal()
            },
            WindowTraits {
                tool_window: true,
                ..normal()
            },
            WindowTraits {
                cloaked: true,
                ..normal()
            },
            WindowTraits {
                has_title: false,
                ..normal()
            },
        ] {
            assert!(!is_handoff_candidate(window), "{window:?}");
        }
    }
}
