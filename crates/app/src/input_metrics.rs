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

#[cfg(test)]
mod tests {
    use super::*;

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
