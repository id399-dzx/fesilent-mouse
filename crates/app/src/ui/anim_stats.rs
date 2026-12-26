//! 一段动画在真实窗口里画了几帧、多久一帧。离屏存图量不出卡不卡，要看真窗口的（CLAUDE.md §6 R10）。

use std::time::{Duration, Instant};

/// 平均多久一帧还算顺（毫秒）。
const SMOOTH: f64 = 20.0;

#[derive(Debug, Default)]
pub(super) struct AnimStats {
    run: Option<Run>,
}

/// 正在放的这一段。
#[derive(Debug)]
struct Run {
    first: Instant,
    last: Instant,
    frames: u32,
    longest_gap: Duration,
    draw: Duration,
    longest_draw: Duration,
}

/// 一段动画的统计，时间都是毫秒。
#[derive(Debug, PartialEq)]
pub(super) struct Report {
    pub frames: u32,
    pub average_gap: f64,
    pub longest_gap: f64,
    pub average_draw: f64,
    pub longest_draw: f64,
}

impl AnimStats {
    /// 每画一帧来说一声：几时开始画的、画了多久、动画还在不在走。走完的那一帧返回整段的统计。
    pub(super) fn frame(&mut self, at: Instant, drew: Duration, moving: bool) -> Option<Report> {
        if self.run.is_none() && !moving {
            return None;
        }
        let run = self.run.get_or_insert(Run {
            first: at,
            last: at,
            frames: 0,
            longest_gap: Duration::ZERO,
            draw: Duration::ZERO,
            longest_draw: Duration::ZERO,
        });
        run.longest_gap = run.longest_gap.max(at.saturating_duration_since(run.last));
        run.last = at;
        run.frames += 1;
        run.draw += drew;
        run.longest_draw = run.longest_draw.max(drew);
        if moving {
            return None;
        }
        let run = self.run.take()?;
        let ms = |time: Duration| time.as_secs_f64() * 1000.0;
        let gaps = f64::from(run.frames.max(2) - 1);
        Some(Report {
            frames: run.frames,
            average_gap: ms(run.last - run.first) / gaps,
            longest_gap: ms(run.longest_gap),
            average_draw: ms(run.draw) / f64::from(run.frames),
            longest_draw: ms(run.longest_draw),
        })
    }

    /// 窗口收起来了，没放完的这一段不算。
    pub(super) fn drop_run(&mut self) {
        self.run = None;
    }
}

impl Report {
    /// 卡了才留在平时的日志里：胶囊一天要弹很多次，顺的时候不必每次都写。
    pub(super) fn log(&self, what: &str) {
        let text = format!(
            "{what}动画帧统计：{} 帧，间隔平均 {:.1} ms、最长 {:.1} ms，绘制平均 {:.2} ms、最长 {:.2} ms",
            self.frames, self.average_gap, self.longest_gap, self.average_draw, self.longest_draw,
        );
        if self.average_gap > SMOOTH {
            tracing::info!(target: "mouseshare::ui", "{text}（偏卡）");
        } else {
            tracing::debug!(target: "mouseshare::ui", "{text}");
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    /// 从同一个起点数毫秒。
    fn clock() -> impl Fn(u64) -> Instant {
        let start = Instant::now();
        move |ms| start + Duration::from_millis(ms)
    }

    #[test]
    fn 走完的那一帧报整段的统计() {
        let (at, took) = (clock(), Duration::from_millis);
        let mut stats = AnimStats::default();
        assert_eq!(stats.frame(at(0), took(1), false), None, "没有动画就不算");
        assert_eq!(stats.frame(at(900), took(1), true), None);
        assert_eq!(stats.frame(at(916), took(5), true), None);
        let report = stats.frame(at(940), took(3), false).unwrap();
        let expected = Report {
            frames: 3,
            average_gap: 20.0,
            longest_gap: 24.0,
            average_draw: 3.0,
            longest_draw: 5.0,
        };
        assert_eq!(report, expected);
        assert_eq!(stats.frame(at(957), took(1), false), None, "报过就清掉");
    }

    #[test]
    fn 窗口收起时没放完的不算() {
        let (at, took) = (clock(), Duration::from_millis);
        let mut stats = AnimStats::default();
        stats.frame(at(0), took(1), true);
        stats.drop_run();
        stats.frame(at(60_000), took(1), true);
        let report = stats.frame(at(60_010), took(1), false).unwrap();
        assert_eq!((report.frames, report.longest_gap), (2, 10.0));
    }
}
