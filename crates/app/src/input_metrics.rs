//! 本机输入链路耗时统计；固定桶、无锁、记录时不分配，不记录内容或坐标。
//!
//! 调用方各自持有一个实例，按窗口 `take` 后写汇总日志。只比较本机单调时钟，
//! 不把两台设备的时间戳相减。分位数是直方图桶的微秒上界，不是精确延迟。

use std::time::{Duration, Instant};

// 末桶接住超长耗时；快照用本窗口最大值收紧桶上界，避免输出无意义的u64::MAX。
const UPPER_US: [u64; 27] = [
    0,
    1,
    2,
    4,
    8,
    16,
    32,
    64,
    125,
    250,
    500,
    1_000,
    2_000,
    4_000,
    8_000,
    16_000,
    32_000,
    64_000,
    128_000,
    256_000,
    512_000,
    1_000_000,
    2_000_000,
    4_000_000,
    8_000_000,
    16_000_000,
    u64::MAX,
];

#[derive(Debug, Default)]
pub struct LatencyHistogram {
    bins: [u64; UPPER_US.len()],
    count: u64,
    max_us: u64,
}

/// `count=0`表示本窗口没有样本，其余字段此时为0，不能解释为实际零延迟。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct LatencySnapshot {
    pub count: u64,
    pub p50_upper_us: u64,
    pub p95_upper_us: u64,
    pub p99_upper_us: u64,
    pub max_us: u64,
}

impl LatencyHistogram {
    /// 耗时向上取整到微秒，避免把非零亚微秒耗时报告为0。
    pub fn record(&mut self, duration: Duration) {
        // 极端计数饱和后冻结整个窗口，保持sum(bins)==count，避免分位数计数溢出。
        if self.count == u64::MAX {
            return;
        }
        let micros = u64::try_from(duration.as_nanos().div_ceil(1_000)).unwrap_or(u64::MAX);
        let index = UPPER_US.partition_point(|upper| *upper < micros);
        self.bins[index] += 1;
        self.count += 1;
        self.max_us = self.max_us.max(micros);
    }

    /// `started`必须在本进程用Instant记录；不接受对端时钟或系统墙钟。
    pub fn record_since(&mut self, started: Instant) {
        self.record(started.elapsed());
    }

    pub fn snapshot(&self) -> LatencySnapshot {
        LatencySnapshot {
            count: self.count,
            p50_upper_us: self.percentile_upper(50),
            p95_upper_us: self.percentile_upper(95),
            p99_upper_us: self.percentile_upper(99),
            max_us: self.max_us,
        }
    }

    /// 取出当前窗口的快照并清零。没有分配，也不影响另一阶段的独立统计。
    pub fn take(&mut self) -> LatencySnapshot {
        std::mem::take(self).snapshot()
    }

    fn percentile_upper(&self, percentile: u64) -> u64 {
        if self.count == 0 {
            return 0;
        }
        // 最近秩ceil(count*p/100)，拆开相乘避免极端count时溢出。
        let rank = self.count / 100 * percentile + ((self.count % 100) * percentile).div_ceil(100);
        let mut cumulative = 0u64;
        for (index, count) in self.bins.iter().enumerate() {
            cumulative = cumulative.saturating_add(*count);
            if cumulative >= rank {
                return UPPER_US[index].min(self.max_us);
            }
        }
        self.max_us
    }
}

/// 单程延迟中「排队与抖动」部分的估计（v10 带时间戳的移动）。
///
/// 两端时钟不同步：`收到时刻 - 发送时刻` = 单程延迟 + 未知的固定钟差。取一段时间内的
/// 最小值当作「无排队时的单程延迟 + 钟差」，每个样本比最小值多出的部分就是排队与抖动
/// 带来的额外延迟（LEDBAT / 延迟型拥塞控制的同一思路）。绝对单程延迟 ≈ 最小 RTT/2 + 本值。
/// 基准每个统计窗口换成上一窗口的最小值，以跟随两端晶振的缓慢漂移（约 ≤50 ppm）。
#[derive(Debug, Default)]
pub struct OneWayDelay {
    /// 首个样本的原始差值，后续差值都相对它计算，避免 u32 回绕。
    origin: Option<u32>,
    floor: Option<i64>,
    window_min: Option<i64>,
    excess: LatencyHistogram,
}

impl OneWayDelay {
    /// `sent_us` 为对端会话时钟、`received_us` 为本端会话时钟，均为回绕的微秒数。
    /// 返回本样本的额外延迟（微秒），供调用方按场景（如停手后首帧）另行归类。
    pub fn sample(&mut self, sent_us: u32, received_us: u32) -> u64 {
        let raw = received_us.wrapping_sub(sent_us);
        let origin = *self.origin.get_or_insert(raw);
        // 相对首样本的有符号差值：±35 分钟内不会因回绕误判（漂移远小于此）。
        let relative = i64::from(raw.wrapping_sub(origin) as i32);
        self.window_min = Some(self.window_min.map_or(relative, |m| m.min(relative)));
        let floor = match self.floor {
            Some(floor) if floor <= relative => floor,
            _ => {
                self.floor = Some(relative);
                relative
            }
        };
        let excess = u64::try_from(relative - floor).unwrap_or(0);
        self.excess.record(Duration::from_micros(excess));
        excess
    }

    /// 结束一个窗口：返回额外延迟分布，下一窗口以本窗口最小值为基准。
    pub fn take(&mut self) -> LatencySnapshot {
        if let Some(min) = self.window_min.take() {
            self.floor = Some(min);
        }
        self.excess.take()
    }
}

/// 持续移动中两次到达的间隔不超过它，视为「密集移动」（1000Hz 鼠标约 1ms，60Hz 约 16ms 以内也会出现）。
const DENSE_GAP: Duration = Duration::from_millis(8);
/// 密集移动后突然停顿这么久仍继续，计为一次卡顿（约 60Hz 下两帧）。
const HITCH_GAP: Duration = Duration::from_millis(33);
/// 间隔超过它视为用户停了手，下一次移动算「恢复」，不计卡顿。
const PAUSE_GAP: Duration = Duration::from_millis(200);

/// 被控端移动到达间隔统计（M2 卡顿率）。只在「前一个间隔很密」时才统计下一个间隔，
/// 避免把用户自己慢慢移动时的自然稀疏误判为卡顿；这是近似指标，不区分网络与对端捕获，
/// 用户从快速移动骤然放慢（200ms 内）也会被计入，因此只用于同环境前后对比，不当绝对值。
#[derive(Debug, Default)]
pub struct MotionGaps {
    last: Option<Instant>,
    /// 上一帧的对端发送时刻（会话微秒，u32 回绕）；对端不带时为 None。
    last_sent: Option<u32>,
    previous_gap: Option<Duration>,
    dense_gaps: LatencyHistogram,
    hitches: u64,
    pauses: u64,
    resumes: u64,
}

/// 一个窗口的卡顿统计。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MotionGapSnapshot {
    /// 密集移动之后的下一个到达间隔分布。
    pub gaps: LatencySnapshot,
    /// 其中 ≥33ms 且 <200ms、且对端发送本身不慢的次数（真正的传输或本机卡顿）。
    pub hitches: u64,
    /// 同样的长间隔，但对端发送时就隔了这么久：人手停顿或对端自己的捕获停顿，
    /// 不是传输或本机造成的（F-1072）。要再区分这两者需看对端的 input_perf。
    pub pauses: u64,
    /// 停手 ≥200ms 后重新开始移动的次数。
    pub resumes: u64,
}

impl MotionGaps {
    /// 记一次到达；返回这是否是停手（或会话开始）后的第一帧。不知道对端发送时刻时用。
    #[cfg(test)]
    pub fn note(&mut self, now: Instant) -> bool {
        self.note_sent(now, None)
    }

    /// 记一次到达，附带对端发送时刻（v10 起每帧都带）。有发送时刻时，长间隔若在对端
    /// 发送时就已存在，计为人手停顿而不是卡顿。
    pub fn note_sent(&mut self, now: Instant, sent_us: Option<u32>) -> bool {
        let sender_gap = match (self.last_sent, sent_us) {
            (Some(prev), Some(sent)) => {
                Some(Duration::from_micros(u64::from(sent.wrapping_sub(prev))))
            }
            _ => None,
        };
        self.last_sent = sent_us;
        let resumed = self
            .last
            .is_none_or(|last| now.saturating_duration_since(last) >= PAUSE_GAP);
        if let Some(last) = self.last {
            let gap = now.saturating_duration_since(last);
            if gap >= PAUSE_GAP {
                self.resumes += 1;
                self.previous_gap = None;
            } else {
                if self
                    .previous_gap
                    .is_some_and(|previous| previous < DENSE_GAP)
                {
                    self.dense_gaps.record(gap);
                    if gap >= HITCH_GAP {
                        if sender_gap.is_some_and(|sent| sent >= HITCH_GAP) {
                            self.pauses += 1;
                        } else {
                            self.hitches += 1;
                        }
                    }
                }
                self.previous_gap = Some(gap);
            }
        }
        self.last = Some(now);
        resumed
    }

    pub fn take(&mut self) -> MotionGapSnapshot {
        MotionGapSnapshot {
            gaps: self.dense_gaps.take(),
            hitches: std::mem::take(&mut self.hitches),
            pauses: std::mem::take(&mut self.pauses),
            resumes: std::mem::take(&mut self.resumes),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 单程额外延迟以最小值为基准且不受钟差与回绕影响() {
        let mut delay = OneWayDelay::default();
        // 对端时钟比本端快很多且接近回绕：原始差值巨大，但额外延迟只看相对最小值。
        let offset = 4_000_000_000u32;
        for (sent, one_way) in [
            (0u32, 3_000u32),
            (10_000, 3_000),
            (20_000, 13_000),
            (30_000, 4_000),
        ] {
            delay.sample(sent.wrapping_add(offset), sent.wrapping_add(one_way));
        }
        let snapshot = delay.take();
        assert_eq!(snapshot.count, 4);
        assert_eq!(snapshot.max_us, 10_000, "比最小单程多 10ms 的那一包");
        assert_eq!(snapshot.p50_upper_us, 0);
    }

    #[test]
    fn 后到的更小样本会下调基准_新窗口沿用上窗最小值() {
        let mut delay = OneWayDelay::default();
        delay.sample(0, 5_000);
        delay.sample(1_000, 3_000); // 单程 2ms，低于首样本 → 成为新基准，本样本额外为 0
        delay.sample(2_000, 6_000); // 单程 4ms → 额外 2ms
        assert_eq!(delay.take().max_us, 2_000);
        delay.sample(10_000, 12_500); // 新窗口：基准为上窗最小（2ms），本样本额外 0.5ms
        assert_eq!(delay.take().max_us, 500);
        assert_eq!(delay.take(), LatencySnapshot::default(), "空窗口无样本");
    }

    #[test]
    fn 密集移动中的长停顿计为卡顿_停手和慢移不计() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut gaps = MotionGaps::default();
        // 密集移动（每 1ms）后停顿 40ms 再继续：一次卡顿。
        for ms in [0, 1, 2, 3, 43, 44] {
            gaps.note(at(ms));
        }
        // 停手 ≥200ms 后慢慢移动（每 50ms，前一个间隔都不密）：计一次恢复，不计卡顿。
        for ms in [300, 350, 400, 450] {
            gaps.note(at(ms));
        }
        assert!(gaps.note(at(1_000)), "停手 ≥200ms 后的第一帧是恢复");
        assert!(!gaps.note(at(1_001)));
        let snapshot = gaps.take();
        assert_eq!(snapshot.resumes, 2);
        assert_eq!(snapshot.hitches, 1);
        assert_eq!(snapshot.gaps.max_us, 40_000, "只统计密集移动之后的间隔");
        assert_eq!(gaps.take(), MotionGapSnapshot::default());
    }

    #[test]
    fn 发送端本来就停了的间隔算停顿_发得密到得慢才算卡顿() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let us = |ms: u32| ms * 1_000;
        let mut gaps = MotionGaps::default();
        // 密集移动后，对端自己隔了 60ms 才发下一帧（人手停顿）：不算卡顿，记一次停顿。
        for (arrive, sent) in [(0, 0), (1, 1), (2, 2), (62, 62), (63, 63)] {
            gaps.note_sent(at(arrive), Some(us(sent)));
        }
        // 对端每 1ms 发一帧，但第 5 帧晚到 45ms（网络或本机）：算一次卡顿。
        for (arrive, sent) in [(500, 400), (501, 401), (502, 402), (547, 403), (548, 404)] {
            gaps.note_sent(at(arrive), Some(us(sent)));
        }
        let snapshot = gaps.take();
        assert_eq!(snapshot.hitches, 1, "只有发得密、到得慢的那次");
        assert_eq!(snapshot.pauses, 1, "人手停顿单独计");
        // 旧版对端不带发送时刻：沿用只看到达间隔的近似。
        for ms in [1_000, 1_001, 1_002, 1_042] {
            gaps.note_sent(at(ms), None);
        }
        assert_eq!(gaps.take().hitches, 1);
    }

    #[test]
    fn 空窗口和真实零耗时以样本数区分() {
        let mut histogram = LatencyHistogram::default();
        assert_eq!(histogram.snapshot(), LatencySnapshot::default());
        histogram.record(Duration::ZERO);
        assert_eq!(histogram.snapshot().count, 1);
        assert_eq!(histogram.snapshot().p99_upper_us, 0);
    }

    #[test]
    fn 分位数取最近秩所在桶上界且不伪装精确值() {
        let mut histogram = LatencyHistogram::default();
        for (count, us) in [(50, 100), (45, 900), (4, 9_000), (1, 50_000)] {
            for _ in 0..count {
                histogram.record(Duration::from_micros(us));
            }
        }
        assert_eq!(
            histogram.snapshot(),
            LatencySnapshot {
                count: 100,
                p50_upper_us: 125,
                p95_upper_us: 1_000,
                p99_upper_us: 16_000,
                max_us: 50_000,
            }
        );
    }

    #[test]
    fn 少量样本的高分位数不会因整数除法漏掉尾样本() {
        let mut histogram = LatencyHistogram::default();
        for us in [1, 2, 4] {
            histogram.record(Duration::from_micros(us));
        }
        let snapshot = histogram.snapshot();
        assert_eq!(snapshot.p50_upper_us, 2);
        assert_eq!(snapshot.p95_upper_us, 4);
        assert_eq!(snapshot.p99_upper_us, 4);
    }

    #[test]
    fn 亚微秒向上取整且超长耗时饱和而不溢出() {
        let mut histogram = LatencyHistogram::default();
        histogram.record(Duration::from_nanos(1));
        assert_eq!(histogram.take().max_us, 1);
        histogram.record(Duration::from_nanos(1_001));
        assert_eq!(histogram.take().max_us, 2);
        histogram.record(Duration::MAX);
        let snapshot = histogram.take();
        assert_eq!(snapshot.count, 1);
        assert_eq!(snapshot.p99_upper_us, u64::MAX);
        assert_eq!(snapshot.max_us, u64::MAX);
    }

    #[test]
    fn 取出窗口会完整清零且不同统计互不影响() {
        let mut first = LatencyHistogram::default();
        let mut second = LatencyHistogram::default();
        first.record(Duration::from_millis(4));
        second.record(Duration::from_micros(2));
        assert_eq!(first.take().max_us, 4_000);
        assert_eq!(first.snapshot(), LatencySnapshot::default());
        assert_eq!(second.take().max_us, 2);
        first.record(Duration::from_micros(1));
        assert_eq!(first.take().count, 1);
        assert_eq!(second.snapshot(), LatencySnapshot::default());
    }

    #[test]
    fn 极端样本数时记录和百分位排名不会溢出() {
        let mut histogram = LatencyHistogram {
            count: u64::MAX - 1,
            ..Default::default()
        };
        histogram.bins[0] = u64::MAX - 1;
        histogram.record(Duration::from_micros(1));
        histogram.record(Duration::MAX);
        let snapshot = histogram.snapshot();
        assert_eq!(snapshot.count, u64::MAX);
        assert_eq!(snapshot.max_us, 1);
        assert_eq!(snapshot.p99_upper_us, 0);
        assert_eq!(histogram.bins[0] + histogram.bins[1], u64::MAX);
    }

    #[test]
    fn 本地起点直接记录且未来起点不会变成巨大耗时() {
        let mut histogram = LatencyHistogram::default();
        histogram.record_since(Instant::now() + Duration::from_secs(1));
        assert_eq!(histogram.take().max_us, 0);
        histogram.record_since(Instant::now());
        assert_eq!(histogram.take().count, 1);
    }
}
