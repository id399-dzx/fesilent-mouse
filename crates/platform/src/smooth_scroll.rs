//! 普通滚轮的平滑滚动：把一格（行单位）拆成约 200ms 内指数缓出的多个小数步，
//! 总量与原来一次注入完全相同，只改变到达方式。平台层负责把每一步发成系统事件。
//!
//! 独立线程推进动画；注入侧只做加锁累加与唤醒（O(1)，无分配）。

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// 动画帧间隔（约 120Hz）。
pub const FRAME: Duration = Duration::from_millis(8);
/// 指数缓出时间常数：约 4τ≈180ms 内走完一格。
const TAU_MS: f64 = 45.0;
/// 剩余量低于此值（行）时一次发完，避免长尾。
const SETTLE: f64 = 0.02;
/// 单帧最长计入时长，线程被调度延迟时不一次性跳完。
const MAX_DT_MS: f64 = 40.0;

/// 纯函数：剩余 `remaining`（行）在 `dt_ms` 内应发出的量。
pub fn step(remaining: f64, dt_ms: f64) -> f64 {
    if !remaining.is_finite() {
        return 0.0;
    }
    if remaining.abs() <= SETTLE {
        return remaining;
    }
    let dt = dt_ms.clamp(0.0, MAX_DT_MS);
    remaining * (1.0 - (-dt / TAU_MS).exp())
}

/// 纯函数：新一格加入剩余量。方向反转时丢弃旧方向的剩余，立即跟手。
pub fn add(remaining: f64, delta: f64) -> f64 {
    if !delta.is_finite() || delta == 0.0 {
        return remaining;
    }
    if remaining != 0.0 && remaining.signum() != delta.signum() {
        delta
    } else {
        remaining + delta
    }
}

#[derive(Default)]
struct Pending {
    /// 剩余 (横向, 纵向)，单位为行。
    x: f64,
    y: f64,
    stop: bool,
}

struct Shared {
    pending: Mutex<Pending>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// 平滑滚动器。`post(dx, dy)` 在动画线程调用，参数为本帧的 (横向, 纵向) 行数。
pub struct SmoothScroller {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl SmoothScroller {
    /// `make_poster` 在动画线程内构造发送函数（平台事件源可留在该线程）。
    /// 构造失败返回 `None` 时线程直接结束，调用方应回退为一次性注入。
    pub fn spawn<F, P>(make_poster: F) -> std::io::Result<Self>
    where
        F: FnOnce() -> Option<P> + Send + 'static,
        P: FnMut(f64, f64),
    {
        let shared = Arc::new(Shared {
            pending: Mutex::new(Pending::default()),
            wake: Condvar::new(),
        });
        let worker = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("smooth-scroll".into())
            .spawn(move || {
                let Some(mut post) = make_poster() else {
                    return;
                };
                let mut last = Instant::now();
                loop {
                    {
                        let mut pending = worker.lock();
                        let mut idle = false;
                        while pending.x == 0.0 && pending.y == 0.0 && !pending.stop {
                            idle = true;
                            pending = worker
                                .wake
                                .wait(pending)
                                .unwrap_or_else(PoisonError::into_inner);
                        }
                        if pending.stop {
                            return;
                        }
                        if idle {
                            // 刚被新一格唤醒：首帧按一个标准帧计时，而不是空闲时长。
                            last = Instant::now() - FRAME;
                        }
                    }
                    let now = Instant::now();
                    let dt = now.duration_since(last).as_secs_f64() * 1000.0;
                    last = now;
                    let (ex, ey) = {
                        let mut pending = worker.lock();
                        let ex = step(pending.x, dt);
                        let ey = step(pending.y, dt);
                        pending.x -= ex;
                        pending.y -= ey;
                        if pending.x.abs() < 1e-9 {
                            pending.x = 0.0;
                        }
                        if pending.y.abs() < 1e-9 {
                            pending.y = 0.0;
                        }
                        (ex, ey)
                    };
                    if ex != 0.0 || ey != 0.0 {
                        post(ex, ey);
                    }
                    std::thread::sleep(FRAME);
                }
            })?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    /// 加入一格（或多格）普通滚动，单位为行。
    pub fn push(&self, dx: f64, dy: f64) {
        let mut pending = self.shared.lock();
        pending.x = add(pending.x, dx);
        pending.y = add(pending.y, dy);
        drop(pending);
        self.shared.wake.notify_one();
    }

    /// 丢弃尚未发出的滚动（释放全部输入/切换会话时调用）。
    pub fn reset(&self) {
        let mut pending = self.shared.lock();
        pending.x = 0.0;
        pending.y = 0.0;
    }

    /// 动画线程是否仍在运行（发送函数构造失败时为 false）。
    pub fn is_running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }
}

impl Drop for SmoothScroller {
    fn drop(&mut self) {
        self.shared.lock().stop = true;
        self.shared.wake.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// 把小数行累加为系统 API 需要的整数字段：返回本次应写入的整数，余量留在 `residual`。
pub fn take_whole(residual: &mut f64, delta: f64) -> i64 {
    *residual += delta;
    let whole = residual.trunc();
    *residual -= whole;
    whole as i64
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn 一格按缓出拆分且总量不变() {
        let mut remaining = 1.0;
        let mut sent = 0.0;
        let mut frames = 0;
        let mut previous = f64::INFINITY;
        while remaining != 0.0 {
            let part = step(remaining, 8.0);
            // 末帧把不足 SETTLE 的余量一次发完（≤0.2 点），其余帧须逐帧变小（缓出）。
            let last = remaining.abs() <= SETTLE;
            assert!(
                last || part <= previous + 1e-12,
                "每帧不应比上一帧更大（缓出）"
            );
            previous = part;
            sent += part;
            remaining -= part;
            frames += 1;
            assert!(frames < 100);
        }
        assert!((sent - 1.0).abs() < 1e-9, "总量必须与一次注入相同");
        assert!(
            (15..=40).contains(&frames),
            "约 120–320ms 走完: {frames} 帧"
        );
        assert_eq!(step(f64::NAN, 8.0), 0.0);
        assert_eq!(step(-0.01, 8.0), -0.01);
    }

    #[test]
    fn 同向累加_反向立即换向() {
        assert_eq!(add(0.5, 1.0), 1.5);
        assert_eq!(add(0.5, -1.0), -1.0);
        assert_eq!(add(0.0, -2.0), -2.0);
        assert_eq!(add(0.7, f64::NAN), 0.7);
    }

    #[test]
    fn 整数字段按余量累计() {
        let mut residual = 0.0;
        let total: i64 = [0.4, 0.4, 0.4, -0.2]
            .iter()
            .map(|d| take_whole(&mut residual, *d))
            .sum();
        assert_eq!(total, 1);
        assert!((residual - 0.0).abs() < 1e-9);
    }

    #[test]
    fn 线程发出全部滚动_重置停止剩余() {
        let (tx, rx) = mpsc::channel();
        let scroller = SmoothScroller::spawn(move || {
            Some(move |dx: f64, dy: f64| {
                let _ = tx.send((dx, dy));
            })
        })
        .unwrap();
        scroller.push(0.0, 2.0);
        let mut total = 0.0;
        while let Ok((_, dy)) = rx.recv_timeout(Duration::from_millis(500)) {
            total += dy;
            if (total - 2.0).abs() < 1e-9 {
                break;
            }
        }
        assert!((total - 2.0).abs() < 1e-9, "实际 {total}");

        scroller.push(0.0, 5.0);
        let first = rx.recv_timeout(Duration::from_millis(500)).unwrap().1;
        scroller.reset();
        std::thread::sleep(Duration::from_millis(50));
        let rest: f64 = rx.try_iter().map(|(_, dy)| dy).sum();
        assert!(first + rest < 5.0, "重置后不应继续发完剩余");
        drop(scroller);
    }

    #[test]
    fn 构造发送函数失败时线程结束() {
        let scroller = SmoothScroller::spawn(|| None::<fn(f64, f64)>).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        assert!(!scroller.is_running());
    }
}
