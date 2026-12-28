//! 发文件的速度。

use std::time::Duration;

use tokio::sync::Mutex;
use tokio::time::{Instant, sleep};

/// 等着的时候隔多久看一次速度上限变了没有。
const POLL: Duration = Duration::from_millis(10);
/// 醒晚了最多补这么久，不然每段都慢一点，总速度够不着上限。
const CATCH_UP: Duration = Duration::from_millis(50);

/// 一次会话里所有文件合用一个，合起来不超过上限。
pub struct Pace {
    limit: fn() -> Option<u64>,
    /// 上一段什么时候发的、有多少字节。
    last: Mutex<(Instant, u64)>,
}

impl Pace {
    pub fn new(limit: fn() -> Option<u64>) -> Self {
        let last = Mutex::new((Instant::now(), 0));
        Self { limit, last }
    }

    /// 下一段读多少字节；限速时小一些才匀得开。
    pub fn chunk(&self) -> usize {
        let limited = (self.limit)().is_some();
        if limited { 64 * 1024 } else { 1024 * 1024 }
    }

    /// 等到可以发这 `bytes` 字节。
    pub async fn wait(&self, bytes: u64) {
        // 等的时候一直锁着，别的文件就排在后面。
        let mut last = self.last.lock().await;
        while let Some(rate) = (self.limit)() {
            // 每次都按此刻的上限重新算，上限一变马上生效。
            let ready = last.0 + Duration::from_micros(last.1 * 1_000_000 / rate.max(1));
            let now = Instant::now();
            if now >= ready {
                let earliest = now.checked_sub(CATCH_UP).unwrap_or(now);
                *last = (ready.max(earliest), bytes);
                return;
            }
            sleep(POLL.min(ready - now)).await;
        }
        // 不限速时发的不算在以后的账上。
        *last = (Instant::now(), 0);
    }
}
