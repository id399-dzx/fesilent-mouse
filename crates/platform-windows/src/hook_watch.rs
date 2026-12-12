//! 键盘钩子看门狗的判定（纯逻辑，可在任何平台单测）。
//!
//! 漏按键有两种来源，处理不同（F-1063）：
//! - 钩子被系统摘除（回调超时，TECH-REVIEW A-3）：重装一次即恢复。
//! - 钩子还在，但按键根本不送进来（实测：重装后仍然一个都收不到）：常见于前台窗口属于
//!   管理员权限程序（UIPI 隔离）。反复重装无用，只记录一次前台窗口信息供定位。

/// 钩子连续漏掉这么多个物理按下即判定异常。
pub const KBD_MISS_LIMIT: u64 = 2;

/// Raw Input 对账：钩子落后达到上限即异常。
pub fn hook_lost(raw_downs: u64, hook_downs: u64) -> bool {
    raw_downs.saturating_sub(hook_downs) >= KBD_MISS_LIMIT
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissAction {
    /// 首次发现：按「被摘除」处理，重装钩子。
    Reinstall,
    /// 重装后仍收不到：不是被摘除，记录一次前台窗口信息。
    ReportStuck,
    /// 本轮已经报告过，不再刷日志。
    Nothing,
}

/// 一轮异常从首次漏键开始，到钩子重新收到物理按键为止。
#[derive(Debug, Default)]
pub struct HookWatch {
    reinstalled: bool,
    reported: bool,
}

impl HookWatch {
    /// 钩子收到一个物理按下：本轮异常结束。
    pub fn on_hook_key(&mut self) {
        self.reinstalled = false;
        self.reported = false;
    }

    /// Raw Input 对账发现钩子漏键。
    pub fn on_lost(&mut self) -> MissAction {
        if !self.reinstalled {
            self.reinstalled = true;
            MissAction::Reinstall
        } else if !self.reported {
            self.reported = true;
            MissAction::ReportStuck
        } else {
            MissAction::Nothing
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 漏两个才判异常() {
        assert!(!hook_lost(1, 0));
        assert!(hook_lost(2, 0));
        assert!(!hook_lost(5, 5));
        assert!(!hook_lost(3, 5));
    }

    #[test]
    fn 重装无效时只报告一次不再反复重装() {
        let mut w = HookWatch::default();
        assert_eq!(w.on_lost(), MissAction::Reinstall);
        assert_eq!(w.on_lost(), MissAction::ReportStuck);
        for _ in 0..20 {
            assert_eq!(w.on_lost(), MissAction::Nothing);
        }
    }

    #[test]
    fn 钩子恢复后下一轮重新从重装开始() {
        let mut w = HookWatch::default();
        assert_eq!(w.on_lost(), MissAction::Reinstall);
        w.on_hook_key(); // 重装生效（真被摘除的情况）
        assert_eq!(w.on_lost(), MissAction::Reinstall);
        assert_eq!(w.on_lost(), MissAction::ReportStuck);
        w.on_hook_key();
        assert_eq!(w.on_lost(), MissAction::Reinstall);
    }
}
