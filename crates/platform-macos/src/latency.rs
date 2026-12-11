//! 延迟敏感声明（P4，docs/PERF-10X-PLAN.md）。
//!
//! 本软件大部分时间窗口隐藏、只在菜单栏，macOS 会把这类进程当作可节流的后台应用
//! （App Nap：定时器合并、线程降级）。键鼠转发期间这会直接变成光标卡顿，因此：
//! - 会话期间持有 `NSActivityUserInitiatedAllowingIdleSystemSleep | NSActivityLatencyCritical`
//!   活动：不被 App Nap 节流，但**仍允许系统空闲睡眠**，未连接时不持有，不影响待机省电；
//! - 事件监听线程设为 `USER_INTERACTIVE`、网络运行时线程设为 `USER_INITIATED`。
//!
//! 只改变调度优先级，不增加任何工作量。设置环境变量 `FESILENT_LATENCY_HINT=0` 可整体关闭，
//! 用于前后对比验证。

use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};

/// `qos_class_t`（<sys/qos.h>）。
const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;
const QOS_CLASS_USER_INITIATED: u32 = 0x19;

unsafe extern "C" {
    fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: i32) -> i32;
}

/// 延迟敏感声明是否启用（默认启用；`FESILENT_LATENCY_HINT=0` 关闭）。
pub fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED
        .get_or_init(|| std::env::var("FESILENT_LATENCY_HINT").map_or(true, |v| v.trim() != "0"))
}

fn set_current_thread_qos(qos_class: u32) -> bool {
    if !enabled() {
        return false;
    }
    // SAFETY: 只修改调用线程自身的 QoS；参数为 <sys/qos.h> 定义的合法常量，相对优先级 0。
    let result = unsafe { pthread_set_qos_class_self_np(qos_class, 0) };
    if result != 0 {
        tracing::warn!(target: "mouseshare::mac", result, qos_class, "设置线程调度级别失败，保持默认");
    }
    result == 0
}

/// 事件监听线程：用户交互级（与系统处理鼠标的线程同级）。
pub fn mark_current_thread_interactive() -> bool {
    set_current_thread_qos(QOS_CLASS_USER_INTERACTIVE)
}

/// 网络与会话运行时线程：用户发起级（不被节流，但让位于交互级）。
pub fn mark_current_thread_user_initiated() -> bool {
    set_current_thread_qos(QOS_CLASS_USER_INITIATED)
}

/// 会话期间持有的系统活动声明；Drop 时结束。
pub struct LatencyActivity {
    token: Retained<ProtocolObject<dyn NSObjectProtocol>>,
}

// SAFETY: NSProcessInfo 的 begin/endActivity 是线程安全的 API，活动令牌只作为不透明
// 句柄在结束时交还，不在其他线程上调用它的任何方法。
unsafe impl Send for LatencyActivity {}

impl LatencyActivity {
    /// 开始声明；未启用时返回 None。
    pub fn begin(reason: &str) -> Option<Self> {
        if !enabled() {
            return None;
        }
        let options = NSActivityOptions(
            NSActivityOptions::UserInitiatedAllowingIdleSystemSleep.0
                | NSActivityOptions::LatencyCritical.0,
        );
        let reason = NSString::from_str(reason);
        let token = NSProcessInfo::processInfo().beginActivityWithOptions_reason(options, &reason);
        Some(Self { token })
    }
}

impl Drop for LatencyActivity {
    fn drop(&mut self) {
        // SAFETY: token 由同一 NSProcessInfo 的 beginActivity 返回，且只结束这一次。
        unsafe { NSProcessInfo::processInfo().endActivity(&self.token) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 活动声明可开始和结束且允许空闲睡眠() {
        let options = NSActivityOptions::UserInitiatedAllowingIdleSystemSleep.0
            | NSActivityOptions::LatencyCritical.0;
        assert_eq!(
            options & NSActivityOptions::IdleSystemSleepDisabled.0,
            0,
            "不得阻止系统空闲睡眠"
        );
        assert_eq!(
            options & NSActivityOptions::IdleDisplaySleepDisabled.0,
            0,
            "不得阻止显示器睡眠"
        );
        if enabled() {
            let activity = LatencyActivity::begin("测试");
            assert!(activity.is_some(), "启用时应返回声明");
            drop(activity);
            assert!(mark_current_thread_user_initiated());
        }
    }
}
