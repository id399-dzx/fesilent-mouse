//! 键鼠活跃度：最近一次经网络收发键鼠输入的时刻（进程级，原子量，热路径无锁）。
//!
//! 文件发送据此判断「用户正在跨屏操作」，在该时间窗内限速并改用小分块，
//! 把网络队列让给键鼠（大文件不拖慢光标）；停手后立即恢复满速。

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// 视为「正在操作」的时间窗。
pub const ACTIVE_WINDOW: Duration = Duration::from_millis(400);
/// 正在操作时文件发送的速率上限（字节/秒，约 67 Mbit/s）：远低于常见 Wi-Fi 实际吞吐，
/// 网络队列能持续排空，键鼠包不必排在文件后面。
pub const ACTIVE_FILE_RATE: u64 = 8 * 1024 * 1024;

fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

/// 0 表示从未有过输入；其余为 epoch 起的毫秒数 + 1。
static LAST_MS: AtomicU64 = AtomicU64::new(0);

/// 记录一次跨机键鼠输入（发送或注入）。
pub fn mark() {
    let ms = epoch().elapsed().as_millis() as u64 + 1;
    LAST_MS.store(ms, Ordering::Relaxed);
}

fn active_at(last_ms: u64, now_ms: u64, window: Duration) -> bool {
    last_ms != 0 && now_ms.saturating_sub(last_ms) < window.as_millis() as u64
}

/// 文件发送当前应遵守的速率上限：正在操作时限速，否则不限。
pub fn file_rate_limit() -> Option<u64> {
    let now = epoch().elapsed().as_millis() as u64 + 1;
    active_at(LAST_MS.load(Ordering::Relaxed), now, ACTIVE_WINDOW).then_some(ACTIVE_FILE_RATE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 时间窗内视为活跃_窗外与从未输入不限速() {
        let w = Duration::from_millis(400);
        assert!(!active_at(0, 10_000, w));
        assert!(active_at(9_700, 10_000, w));
        assert!(!active_at(9_600, 10_000, w));
        assert!(!active_at(1, 10_000, w));
    }
}
