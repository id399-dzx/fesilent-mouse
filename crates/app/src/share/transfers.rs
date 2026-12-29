//! 传输列表：每个文件一条，界面照着它画。

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::{Instant, timeout};

use super::failure::{Failure, Result};

/// 已经结束的最多留几条。
const KEEP_ENDED: usize = 10;
/// 两次取样至少隔这么久，太密了速度会乱跳。
const SAMPLE_GAP: Duration = Duration::from_millis(200);
/// 大文件最多等用户多久。
const CONFIRM_WAIT: Duration = Duration::from_secs(120);

/// 是发出去还是收进来。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Outgoing,
    Incoming,
}

/// 一条传输进行到哪一步。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// 大文件等用户确认。
    Asking,
    Running,
    Done,
    Cancelled,
    Failed,
}

/// 一条传输，界面照着它画。
#[derive(Debug, Clone)]
pub struct Transfer {
    /// 从 1 开始递增。
    pub id: u64,
    pub name: String,
    pub dir: Dir,
    pub phase: Phase,
    pub total: u64,
    pub transferred: u64,
    /// 只在 `Running` 时有值，其余为 0。
    pub rate_bps: f64,
    /// 只在 `Running` 且知道速度时有值。
    pub eta_secs: Option<u64>,
    /// 开始到现在或到结束用了几秒，不算等确认的时间。
    pub secs: u64,
    /// 失败原因，给用户看的。
    pub error: Option<&'static str>,
}

/// 全部传输。主程序里是一个 `static`。
pub struct Transfers(Mutex<Lists>);

struct Lists {
    last_id: u64,
    /// 刚有大文件要确认，窗口还没弹出来。
    show_request: bool,
    running: Vec<Running>,
    /// 按结束的先后。结束就从 `running` 搬过来，之后没有谁还能改它。
    ended: Vec<Transfer>,
}

struct Running {
    transfer: Transfer,
    started: Instant,
    /// 上次取样的时间和那时的字节数。
    sampled: Option<(Instant, u64)>,
    /// 用户同意时发一次；结束时随这一条一起丢掉，等着的一方由此得知。
    approval: watch::Sender<()>,
}

// 只当 `static` 用，用不到 `Default`。
#[allow(clippy::new_without_default)]
impl Transfers {
    pub const fn new() -> Self {
        Self(Mutex::new(Lists {
            last_id: 0,
            show_request: false,
            running: Vec::new(),
            ended: Vec::new(),
        }))
    }

    /// 按开始的先后。
    pub fn list(&self) -> Vec<Transfer> {
        let lists = self.lock();
        let running = lists.running.iter().map(Running::snapshot);
        let mut all: Vec<_> = running.chain(lists.ended.iter().cloned()).collect();
        all.sort_by_key(|transfer| transfer.id);
        all
    }

    /// 只有已经结束的，最后结束的在最前。
    pub fn recent(&self) -> Vec<Transfer> {
        self.lock().ended.iter().rev().cloned().collect()
    }

    /// 用户点了取消；等确认的也能取消。
    pub fn cancel(&self, id: u64) {
        self.lock().end(id, Some(&Failure::Cancelled));
    }

    /// 用户对大文件的决定。
    pub fn decide(&self, id: u64, approve: bool) {
        let mut lists = self.lock();
        let running = lists.find(id);
        let Some(running) = running.filter(|r| r.transfer.phase == Phase::Asking) else {
            return;
        };
        if !approve {
            return lists.end(id, Some(&Failure::Cancelled));
        }
        running.transfer.phase = Phase::Running;
        running.started = Instant::now();
        running.approval.send_replace(());
    }

    /// 有没有还没结束的。
    pub fn has_active(&self) -> bool {
        !self.lock().running.is_empty()
    }

    /// 这几条里还有没传完的，而且没有一条失败或取消。
    pub fn on_their_way(&self, ids: &[u64]) -> bool {
        let lists = self.lock();
        let ours = |transfer: &Transfer| ids.contains(&transfer.id);
        let mut ended = lists.ended.iter().filter(|transfer| ours(transfer));
        lists.running.iter().any(|running| ours(&running.transfer))
            && ended.all(|transfer| transfer.phase == Phase::Done)
    }

    /// 所有正在收的合起来收了几成；没有在收的为 `None`。
    pub fn receive_progress(&self) -> Option<f32> {
        let lists = self.lock();
        let receiving = lists.running.iter().map(|running| &running.transfer);
        let (done, total) = receiving
            .filter(|transfer| transfer.dir == Dir::Incoming)
            .map(|transfer| (transfer.transferred, transfer.total.max(1)))
            .reduce(|a, b| (a.0.saturating_add(b.0), a.1.saturating_add(b.1)))?;
        // 借 `Duration` 相除，不用有损的 `as` 转换。
        Some(Duration::from_secs(done).div_duration_f32(Duration::from_secs(total)))
    }

    /// 刚有大文件要确认，请把窗口弹出来；读一次就清掉。
    pub fn take_show_request(&self) -> bool {
        std::mem::take(&mut self.lock().show_request)
    }

    /// 列出一条新的传输。
    pub fn begin(&'static self, name: String, dir: Dir, total: u64) -> Ticket {
        let (approval, approved) = watch::channel(());
        let mut lists = self.lock();
        lists.last_id += 1;
        let id = lists.last_id;
        let transfer = Transfer {
            id,
            name,
            dir,
            phase: Phase::Running,
            total,
            transferred: 0,
            rate_bps: 0.0,
            eta_secs: None,
            secs: 0,
            error: None,
        };
        lists.running.push(Running {
            transfer,
            started: Instant::now(),
            sampled: None,
            approval,
        });
        Ticket {
            transfers: self,
            id,
            approved,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Lists> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Lists {
    /// 还没结束的一条。
    fn find(&mut self, id: u64) -> Option<&mut Running> {
        self.running.iter_mut().find(|r| r.transfer.id == id)
    }

    /// 结束一条，没有失败就是完成；已经结束的不再变。
    fn end(&mut self, id: u64, failure: Option<&Failure>) {
        let Some(at) = self.running.iter().position(|r| r.transfer.id == id) else {
            return;
        };
        let mut transfer = self.running.remove(at).snapshot();
        (transfer.rate_bps, transfer.eta_secs) = (0.0, None);
        transfer.error = failure.and_then(Failure::reason);
        transfer.phase = match failure {
            None => Phase::Done,
            Some(failure) if transfer.error.is_some() => {
                tracing::warn!("传输失败：{}：{failure}", transfer.name);
                Phase::Failed
            }
            Some(_) => {
                tracing::info!("传输已取消：{}", transfer.name);
                Phase::Cancelled
            }
        };
        self.ended.push(transfer);
        if self.ended.len() > KEEP_ENDED {
            self.ended.remove(0);
        }
    }
}

impl Running {
    fn snapshot(&self) -> Transfer {
        let mut transfer = self.transfer.clone();
        if transfer.phase == Phase::Running {
            transfer.secs = self.started.elapsed().as_secs();
        }
        transfer
    }

    /// 又传了这么多；隔得够久就重新估计速度和剩余时间。
    fn advance(&mut self, bytes: u64) {
        let transfer = &mut self.transfer;
        transfer.transferred += bytes;
        let now = Instant::now();
        // 从第一段数据到了开始计时，排队和拨号的时间不能拉低速度。
        let (at, before) = *self.sampled.get_or_insert((now, transfer.transferred));
        if now - at >= SAMPLE_GAP {
            let rate = float(transfer.transferred - before) / (now - at).as_secs_f64();
            let old = Some(transfer.rate_bps).filter(|old| *old > 0.0);
            transfer.rate_bps = old.map_or(rate, |old| 0.3 * rate + 0.7 * old);
            self.sampled = Some((now, transfer.transferred));
        }
        let left = float(transfer.total.saturating_sub(transfer.transferred));
        // 加半秒再舍去小数，就是四舍五入；还不知道速度时除以 0，正好转换失败。
        let eta = Duration::try_from_secs_f64(left / transfer.rate_bps + 0.5);
        transfer.eta_secs = eta.ok().map(|eta| eta.as_secs());
    }
}

/// 借 `Duration` 转成浮点数，不用有损的 `as` 转换。
fn float(n: u64) -> f64 {
    Duration::from_secs(n).as_secs_f64()
}

/// 干活的一方拿着的凭据；没有结束就丢掉，这条传输算取消。
pub struct Ticket {
    transfers: &'static Transfers,
    id: u64,
    approved: watch::Receiver<()>,
}

impl Ticket {
    /// 在传输列表里的编号。
    pub fn id(&self) -> u64 {
        self.id
    }

    /// 干完这条传输的活儿并记下结果；用户取消就立刻丢开它。没有干完返回 `None`。
    pub async fn run<T>(&self, work: impl Future<Output = Result<T>>) -> Option<T> {
        let mut approved = self.approved.clone();
        let ended = async { while approved.changed().await.is_ok() {} };
        let result = tokio::select! {
            biased;
            () = ended => return None,
            result = work => result,
        };
        self.transfers.lock().end(self.id, result.as_ref().err());
        result.ok()
    }

    pub fn set_total(&self, total: u64) {
        self.update(|running| running.transfer.total = total);
    }

    /// 又传了这么多。
    pub fn advance(&self, bytes: u64) {
        self.update(|running| running.advance(bytes));
    }

    /// 等用户同意；不同意、等太久都算取消。
    pub async fn confirm(&self) -> Result<()> {
        self.update(|running| running.transfer.phase = Phase::Asking);
        self.transfers.lock().show_request = true;
        let mut approved = self.approved.clone();
        match timeout(CONFIRM_WAIT, approved.changed()).await {
            Ok(Ok(())) => Ok(()),
            _ => Err(Failure::Cancelled),
        }
    }

    fn update(&self, change: impl FnOnce(&mut Running)) {
        self.transfers.lock().find(self.id).map(change);
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.transfers.cancel(self.id);
    }
}
