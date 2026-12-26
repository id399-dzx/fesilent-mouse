//! 屏幕接连变化时，等它稳定了再重连（F-1097）。
//!
//! 手机连入和断开时，主屏分辨率会在十几秒里变好几次。每变一次就重连一次的话，
//! 键鼠和剪贴板也跟着断好几次。

use std::time::{Duration, Instant};

use ms_platform::Rect;

/// 平常改一次分辨率：稳住这么久就重连。
const SETTLE: Duration = Duration::from_secs(2);
/// 刚变过又变，多半还没完：多等一会儿。
const SETTLE_BUSY: Duration = Duration::from_secs(5);
/// 离上次变化多久以内算「刚变过」。
const BUSY_WINDOW: Duration = Duration::from_secs(30);

/// 看了一眼屏幕之后的判断。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Settle {
    /// 和会话用的一样。
    Same,
    /// 刚变成另一个样子。
    Moved,
    /// 还没稳够。
    Waiting,
    /// 又变回会话用的样子，不用重连。
    Reverted,
    /// 稳住了，和会话用的不一样，该重连。
    Changed { waited: Duration },
}

/// `own` 是会话建立时的屏幕。
#[derive(Debug)]
pub struct ScreenSettle {
    own: Rect,
    /// 上次变化的时刻，连上一轮会话里的也算。
    last_change: Option<Instant>,
    /// 正在等它稳定的新样子。
    pending: Option<Pending>,
}

#[derive(Debug)]
struct Pending {
    screen: Rect,
    since: Instant,
    need: Duration,
}

impl ScreenSettle {
    pub fn new(own: Rect, last_change: Option<Instant>) -> Self {
        Self {
            own,
            last_change,
            pending: None,
        }
    }

    pub fn last_change(&self) -> Option<Instant> {
        self.last_change
    }

    pub fn observe(&mut self, now: Instant, screen: Rect) -> Settle {
        if screen == self.own {
            if self.pending.take().is_none() {
                return Settle::Same;
            }
            self.last_change = Some(now);
            return Settle::Reverted;
        }
        if let Some(pending) = &self.pending
            && pending.screen == screen
        {
            let waited = now.saturating_duration_since(pending.since);
            return if waited >= pending.need {
                Settle::Changed { waited }
            } else {
                Settle::Waiting
            };
        }
        let busy = self
            .last_change
            .is_some_and(|at| now.saturating_duration_since(at) < BUSY_WINDOW);
        self.last_change = Some(now);
        self.pending = Some(Pending {
            screen,
            since: now,
            need: if busy { SETTLE_BUSY } else { SETTLE },
        });
        Settle::Moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(w: f64, h: f64) -> Rect {
        Rect {
            x: 0.0,
            y: 0.0,
            w,
            h,
        }
    }

    fn secs(seconds: f64) -> Duration {
        Duration::from_secs_f64(seconds)
    }

    /// 按检查线程的节奏（每秒看一次，从 `phase` 秒开始）回放一段屏幕变化，
    /// 返回在第几秒重连。重连要半秒，新会话用那一刻的屏幕。
    fn replay(changes: &[(f64, f64, f64)], phase: f64) -> Vec<f64> {
        let start = Instant::now();
        let screen_at = |second: f64| {
            changes
                .iter()
                .rev()
                .find(|(at, ..)| *at <= second)
                .map_or(rect(0.0, 0.0), |&(_, w, h)| rect(w, h))
        };
        let mut settle = ScreenSettle::new(screen_at(0.0), None);
        let mut reconnects = Vec::new();
        let mut second = phase;
        while second < 60.0 {
            let seen = settle.observe(start + secs(second), screen_at(second));
            if matches!(seen, Settle::Changed { .. }) {
                reconnects.push(second);
                second += 0.5;
                settle = ScreenSettle::new(screen_at(second), settle.last_change());
            }
            second += 1.0;
        }
        reconnects
    }

    #[test]
    fn 现场连入断开的变化各最多重连两次() {
        // 2026-12-24 的 Mac 日志：手机 14:02 连入、14:17 断开，原来各重连 4 次。
        // 第一下变成什么样没记下来，只知道半秒后就变回去了。
        let connect = [
            (0.0, 3840.0, 2160.0),
            (6.6, 1920.0, 1080.0),
            (7.1, 3840.0, 2160.0),
            (9.7, 2560.0, 1440.0),
            (11.1, 540.0, 950.0),
            (14.5, 2560.0, 1440.0),
        ];
        let disconnect = [
            (0.0, 2560.0, 1440.0),
            (5.6, 3840.0, 2160.0),
            (26.0, 2560.0, 1440.0),
            (28.2, 1920.0, 1080.0),
            (31.4, 3840.0, 2160.0),
        ];
        for phase in (0..10).map(|tenth| f64::from(tenth) / 10.0) {
            for (name, changes) in [("连入", &connect[..]), ("断开", &disconnect[..])] {
                let reconnects = replay(changes, phase);
                assert!(
                    (1..=2).contains(&reconnects.len()),
                    "{name}，从 {phase} 秒开始看：在 {reconnects:?} 秒重连"
                );
            }
        }
    }

    #[test]
    fn 变回原样就不用重连() {
        let start = Instant::now();
        let own = rect(3840.0, 2160.0);
        let mut settle = ScreenSettle::new(own, None);
        assert_eq!(settle.observe(start, own), Settle::Same);
        let other = rect(1920.0, 1080.0);
        assert_eq!(settle.observe(start + secs(1.0), other), Settle::Moved);
        assert_eq!(settle.observe(start + secs(2.0), other), Settle::Waiting);
        assert_eq!(settle.observe(start + secs(2.5), own), Settle::Reverted);
        assert_eq!(settle.observe(start + secs(9.0), own), Settle::Same);
    }

    #[test]
    fn 只变一次两秒后重连() {
        let start = Instant::now();
        let mut settle = ScreenSettle::new(rect(3840.0, 2160.0), None);
        let other = rect(2560.0, 1440.0);
        assert_eq!(settle.observe(start, other), Settle::Moved);
        assert_eq!(settle.observe(start + secs(1.9), other), Settle::Waiting);
        assert_eq!(
            settle.observe(start + secs(2.0), other),
            Settle::Changed { waited: secs(2.0) }
        );
    }

    #[test]
    fn 接连变化从最后一次算起_等五秒() {
        let start = Instant::now();
        let mut settle = ScreenSettle::new(rect(3840.0, 2160.0), None);
        assert_eq!(settle.observe(start, rect(2560.0, 1440.0)), Settle::Moved);
        let last = rect(540.0, 950.0);
        assert_eq!(settle.observe(start + secs(1.0), last), Settle::Moved);
        assert_eq!(settle.observe(start + secs(5.9), last), Settle::Waiting);
        assert_eq!(
            settle.observe(start + secs(6.0), last),
            Settle::Changed { waited: secs(5.0) }
        );
    }

    #[test]
    fn 重连后仍记得刚变过() {
        let start = Instant::now();
        let other = rect(2560.0, 1440.0);
        for (gap, wait) in [(29.0, 5.0), (31.0, 2.0)] {
            let mut settle = ScreenSettle::new(rect(3840.0, 2160.0), Some(start));
            let moved = start + secs(gap);
            assert_eq!(settle.observe(moved, other), Settle::Moved);
            assert_eq!(settle.last_change(), Some(moved));
            assert_eq!(
                settle.observe(moved + secs(wait - 0.1), other),
                Settle::Waiting,
                "隔 {gap} 秒"
            );
            assert!(matches!(
                settle.observe(moved + secs(wait), other),
                Settle::Changed { .. }
            ));
        }
    }
}
