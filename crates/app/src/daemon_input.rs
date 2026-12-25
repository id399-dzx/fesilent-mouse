//! 守护进程输入发送/合并、链路性能窗口与后台健康检查（从 `daemon.rs` 拆出）。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ms_core::engine::{Engine, EngineOut};
use ms_net::Conn;
use ms_net::quic::MsgSendStream;
use ms_platform::{InputEvent, Platform, Rect};
use ms_proto::Msg;

use crate::input_metrics::{LatencyHistogram, MotionGaps, OneWayDelay};
use crate::screen_settle::{ScreenSettle, Settle};
use crate::session_safety;
use crate::status::ConnStatus;

use super::send_measured;

/// 键盘链路分段计数（T-613 取证）：捕获→转发→接收→注入逐段计数，
/// 用于从两端日志区分「钩子被摘除（cap 不涨）/ 事件未转发（cap 涨 fwd 不涨）/
/// 注入被吃（对端 recv 涨 inj 不涨，或 inj 涨但应用无反应）」三种断链情形。
/// 仅心跳时打日志，计数本身是普通字段自增，不进热路径。
#[derive(Default, Clone, Copy, PartialEq)]
pub(super) struct KeyLinkStats {
    /// 本机捕获通道收到的 Key 事件数（0 ≈ 钩子/tap 已死）。
    pub(super) cap: u64,
    /// 发往对端的 KeyEvent 消息数。
    pub(super) fwd: u64,
    /// 收到对端的 KeyEvent 消息数。
    pub(super) recv: u64,
    /// 实际执行注入的 Key 命令数。
    pub(super) inj: u64,
}

/// 五秒本机窗口。没有对端采集时间，不能据此报告跨机端到端延迟。
#[derive(Default)]
pub(super) struct InputPerformance {
    pub(super) capture_queue: LatencyHistogram,
    pub(super) platform_apply: LatencyHistogram,
    pub(super) send_wait: LatencyHistogram,
    pub(super) received_moves: u64,
    pub(super) merged: u64,
    /// 发送端被更新影子坐标取代、未上线路的移动帧数。
    pub(super) send_coalesced: u64,
    /// 每秒采样一次的 QUIC 平滑往返时间（P0，docs/PERF-10X-PLAN.md）。
    pub(super) rtt: LatencyHistogram,
    /// 被控端：交给引擎的移动比最小单程多出的延迟（v10 对端才有样本）。
    pub(super) one_way: OneWayDelay,
    /// 被控端：密集移动中的到达间隔与卡顿次数。
    pub(super) gaps: MotionGaps,
    /// 上一窗口末的路径累计（发出包数、丢失包数）。
    pub(super) path_last: Option<(u64, u64)>,
    /// 本端会话时钟起点，用于把收到时刻换成微秒数与对端时间戳比较。
    pub(super) clock: Option<std::time::Instant>,
    /// 上一帧统计过的移动序号：对端经可靠流补发的兜底帧与数据报同序号，不重复计入。
    pub(super) last_motion_seq: Option<u32>,
    /// 停手 ≥200ms 后第一帧的单程额外延迟（M4，判断 P2 预唤醒是否值得做）。
    pub(super) resume_first: LatencyHistogram,
    /// 同一次恢复后第 5 帧的单程额外延迟：与首帧同一基准，两者之差即「唤醒代价」，
    /// 不受长时间停顿中两端时钟漂移影响。
    pub(super) resume_settled: LatencyHistogram,
    /// 距最近一次恢复已到达的帧数（含首帧）；None 表示本次恢复的统计已完成或尚未恢复。
    pub(super) since_resume: Option<u8>,
    /// 平静窗口的定时心跳日志。
    pub(super) heartbeat: LogHeartbeat,
}

/// 一个 5 秒窗口里决定是否值得记日志的链路指标（F-1072：平静窗口不写，避免每天上万行）。
#[derive(Clone, Copy)]
pub(super) struct LinkWindow {
    pub(super) rtt: crate::input_metrics::LatencySnapshot,
    pub(super) one_way_excess: crate::input_metrics::LatencySnapshot,
    pub(super) resume_first: crate::input_metrics::LatencySnapshot,
    pub(super) hitches: u64,
    pub(super) packets_lost: u64,
}

impl LinkWindow {
    /// 往返超过 50 ms、单程排队超过 30 ms、停手后首帧超过 50 ms、有卡顿或丢包：值得记录。
    pub(super) fn noteworthy(&self) -> bool {
        self.hitches > 0
            || self.packets_lost > 0
            || self.rtt.max_us > 50_000
            || self.one_way_excess.p95_upper_us > 30_000
            || self.resume_first.max_us > 50_000
    }
}

/// 平静时也每 10 分钟（120 个 5 秒窗口）写一条，保证日志里能看出链路一直在、基线是多少。
#[derive(Default)]
pub(super) struct LogHeartbeat {
    windows: u32,
}

impl LogHeartbeat {
    pub(super) fn tick(&mut self) -> bool {
        self.windows += 1;
        if self.windows >= 120 {
            self.windows = 0;
            true
        } else {
            false
        }
    }
}

/// 恢复后第几帧视为无线已唤醒的稳定态。
const RESUME_SETTLED_FRAME: u8 = 5;

/// 会话时钟的微秒数，按 u32 回绕（约 71 分钟一圈，单程延迟比较只看差值）。
pub(super) fn session_us(base: std::time::Instant) -> u32 {
    session_us_at(base, std::time::Instant::now())
}

pub(super) fn session_us_at(base: std::time::Instant, now: std::time::Instant) -> u32 {
    u32::try_from(now.saturating_duration_since(base).as_micros() & u128::from(u32::MAX))
        .unwrap_or(0)
}

impl InputPerformance {
    /// 被控端收到一帧（合并后）要注入的对端移动。
    pub(super) fn note_peer_motion(&mut self, seq: u32, sent_us: Option<u32>) {
        self.note_peer_motion_at(seq, sent_us, std::time::Instant::now());
    }

    pub(super) fn note_peer_motion_at(
        &mut self,
        seq: u32,
        sent_us: Option<u32>,
        now: std::time::Instant,
    ) {
        if self.last_motion_seq.replace(seq) == Some(seq) {
            return;
        }
        if self.gaps.note_sent(now, sent_us) {
            self.since_resume = Some(0);
        }
        let frame = self.since_resume.map(|n| n.saturating_add(1));
        self.since_resume = frame.filter(|n| *n < RESUME_SETTLED_FRAME);
        if let Some(sent_us) = sent_us {
            let base = *self.clock.get_or_insert(now);
            let excess = std::time::Duration::from_micros(
                self.one_way.sample(sent_us, session_us_at(base, now)),
            );
            match frame {
                Some(1) => self.resume_first.record(excess),
                Some(RESUME_SETTLED_FRAME) => self.resume_settled.record(excess),
                _ => {}
            }
        }
    }

    pub(super) fn report(&mut self, conn: &Conn) {
        let capture = self.capture_queue.take();
        let platform = self.platform_apply.take();
        let send = self.send_wait.take();
        let received_moves = std::mem::take(&mut self.received_moves);
        let merged = std::mem::take(&mut self.merged);
        let send_coalesced = std::mem::take(&mut self.send_coalesced);
        let rtt = self.rtt.take();
        let one_way_excess = self.one_way.take();
        let resume_first = self.resume_first.take();
        let resume_settled = self.resume_settled.take();
        let motion = self.gaps.take();
        let (sent_total, lost_total) = conn.path_counters();
        let (sent_before, lost_before) = self
            .path_last
            .replace((sent_total, lost_total))
            .unwrap_or((sent_total, lost_total));
        let packets_sent = sent_total.saturating_sub(sent_before);
        let packets_lost = lost_total.saturating_sub(lost_before);
        if capture.count == 0 && platform.count == 0 && send.count == 0 && received_moves == 0 {
            return;
        }
        let window = LinkWindow {
            rtt,
            one_way_excess,
            resume_first,
            hitches: motion.hitches,
            packets_lost,
        };
        // 平静窗口不写日志（原先每 5 秒两行、每天约 2 万行）；有异常或到了 10 分钟心跳才写。
        if !window.noteworthy() && !self.heartbeat.tick() {
            return;
        }
        tracing::info!(target: "mouseshare::input_perf",
            ?capture, ?platform, ?send, received_moves, merged, send_coalesced,
            "本机输入耗时窗口（微秒，分位数为桶上界；不能当作跨机端到端延迟）");
        tracing::info!(target: "mouseshare::link_perf",
            ?rtt, ?one_way_excess, ?resume_first, ?resume_settled,
            motion_gaps = ?motion.gaps, hitches = motion.hitches, sender_gaps = motion.pauses,
            resumes = motion.resumes, packets_sent, packets_lost,
            "跨机链路窗口（微秒，分位数为桶上界）");
    }
}

/// 键鼠消息流的发送优先级：高于文件/剪贴板流的默认 0（quinn 数值越大越先发）。
pub(super) const INPUT_STREAM_PRIORITY: i32 = 1_000;

/// 一次最多从本机捕获队列顺带取出的积压事件数；保证持续移动时仍定期回到
/// select 循环处理心跳、停止与权限检查。
pub(super) const MAX_SEND_COALESCE: usize = 64;

/// 输出是否只有发往对端的鼠标移动帧（无本机注入/动作/其他消息）。
/// 移动帧携带绝对影子坐标，被同类更新帧取代时不丢失最终位置（TECH-REVIEW A-4）。
pub(super) fn is_pure_motion(out: &EngineOut) -> bool {
    !out.to_peer.is_empty()
        && out.inject.is_empty()
        && out.actions.is_empty()
        && out
            .to_peer
            .iter()
            .all(|msg| matches!(msg, Msg::MouseMove(_)))
}

pub(super) enum Coalesced {
    /// `next` 取代了 `current`；值为被丢弃、不再发送的移动帧数。
    Merged(u64),
    /// `next` 是边界：返回必须先按原顺序执行的旧输出，`current` 换成 `next`。
    Boundary(EngineOut),
}

/// 发送端合并：调用方保证 `current` 为纯移动输出。纯移动的 `next` 直接取代它；
/// 按键、点击、滚轮、切屏等任何其他输出都是边界，保持原有先后顺序。
pub(super) fn coalesce_motion(current: &mut EngineOut, next: EngineOut) -> Coalesced {
    if is_pure_motion(&next) {
        let dropped = current.to_peer.len() as u64;
        *current = next;
        Coalesced::Merged(dropped)
    } else {
        Coalesced::Boundary(std::mem::replace(current, next))
    }
}

pub(super) fn feed_captured(
    engine: &mut Engine,
    captured_at: std::time::Instant,
    ev: InputEvent,
    input_stats: &mut InputPerformance,
    key_stats: &mut KeyLinkStats,
) -> EngineOut {
    input_stats.capture_queue.record_since(captured_at);
    if matches!(ev, InputEvent::Key { .. }) {
        key_stats.cap += 1;
    }
    engine.feed_local(ev)
}

/// 会话例行检查的结果。系统权限/显示器查询偶发十几毫秒的阻塞，放在独立线程，
/// 输入循环只读原子量，避免键鼠转发周期性卡顿。
#[derive(Default)]
pub(super) struct SessionChecks {
    pub(super) permission_revoked: AtomicBool,
    pub(super) screen_changed: AtomicBool,
    pub(super) stop: AtomicBool,
}

/// 例行检查线程的刷新间隔；屏幕排列每两次检查一次，与原先节奏相当。
const SESSION_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_millis(500);

pub(super) struct SessionChecker {
    pub(super) checks: Arc<SessionChecks>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl SessionChecker {
    pub(super) fn spawn<P: Platform + Send + 'static>(
        platform: P,
        own: Rect,
        status: Arc<ConnStatus>,
    ) -> std::io::Result<Self> {
        let checks = Arc::new(SessionChecks::default());
        let shared = Arc::clone(&checks);
        let thread = std::thread::Builder::new()
            .name("session-checks".into())
            .spawn(move || {
                let mut tick = 0u32;
                let mut settle = ScreenSettle::new(own, status.screen_changed_at());
                while !shared.stop.load(Ordering::Acquire) {
                    if !platform.has_input_permission() {
                        shared.permission_revoked.store(true, Ordering::Release);
                    }
                    tick = tick.wrapping_add(1);
                    if tick.is_multiple_of(2)
                        && let Ok(current) =
                            platform.screen_info().and_then(|mut s| s.virtual_screen())
                        && session_safety::valid_screen(current.rect)
                        && screen_settled(&mut settle, current.rect, own)
                    {
                        shared.screen_changed.store(true, Ordering::Release);
                    }
                    status.set_screen_changed_at(settle.last_change());
                    std::thread::park_timeout(SESSION_CHECK_INTERVAL);
                }
            })?;
        Ok(Self {
            checks,
            thread: Some(thread),
        })
    }
}

/// 看一眼屏幕：稳住了、又和会话用的不一样才算变了。
fn screen_settled(settle: &mut ScreenSettle, screen: Rect, own: Rect) -> bool {
    match settle.observe(std::time::Instant::now(), screen) {
        Settle::Same | Settle::Waiting => false,
        Settle::Moved => {
            tracing::info!(
                target: "mouseshare::app",
                from_w = own.w, from_h = own.h, w = screen.w, h = screen.h,
                "屏幕有变化，等它稳定"
            );
            false
        }
        Settle::Reverted => {
            tracing::info!(target: "mouseshare::app", "屏幕变回原样，不用重连");
            false
        }
        Settle::Changed { waited } => {
            tracing::info!(
                target: "mouseshare::app",
                w = screen.w, h = screen.h, waited_ms = waited.as_millis() as u64,
                "屏幕已稳定，按新尺寸重连"
            );
            true
        }
    }
}

impl Drop for SessionChecker {
    fn drop(&mut self) {
        self.checks.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

/// 数据报移动静止多久后经可靠流补发最后位置，保证最终落点不因丢包偏差。
const MOTION_SETTLE: std::time::Duration = std::time::Duration::from_millis(40);

pub(super) async fn sleep_until_opt(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

/// 环形序号比较（与核心序号门一致）：`a` 是否比 `b` 新。
pub(super) fn seq_newer(a: u32, b: u32) -> bool {
    a != b && a.wrapping_sub(b) < 0x8000_0000
}

/// 键鼠发送端：可靠流为主；两端协商后，未按住按键的悬停移动改走数据报。
pub(super) struct InputSender {
    pub(super) stream: MsgSendStream,
    conn: Conn,
    datagrams: bool,
    /// v10 对端：移动带本端会话时钟的发送时刻（起点），旧对端为 None、发普通移动。
    stamp_base: Option<std::time::Instant>,
    /// 本端发出且尚未抬起的鼠标按键位图：拖动期间移动保持可靠有序。
    buttons: u8,
    /// 只经数据报发出、尚未经可靠流兜底的最后一帧移动。
    unsettled: Option<Msg>,
    pub(super) settle_at: Option<tokio::time::Instant>,
}

/// 发送路由：数据报还是可靠流。纯函数便于测试。
pub(super) fn motion_via_datagram(datagrams: bool, buttons: u8, msg: &Msg) -> bool {
    datagrams && buttons == 0 && matches!(msg, Msg::MouseMove(_))
}

pub(super) fn track_buttons(buttons: u8, msg: &Msg) -> u8 {
    match msg {
        Msg::MouseButton(button) => {
            let bit = 1u8 << button.btn.min(7);
            if button.down {
                buttons | bit
            } else {
                buttons & !bit
            }
        }
        Msg::ReleaseAll(_) | Msg::LeaveScreen(_) | Msg::Suspend(_) => 0,
        _ => buttons,
    }
}

impl InputSender {
    pub(super) fn new(stream: MsgSendStream, conn: Conn, datagrams: bool) -> Self {
        let stamp_base = conn.move_stamps().then(std::time::Instant::now);
        Self {
            stream,
            conn,
            datagrams,
            stamp_base,
            buttons: 0,
            unsettled: None,
            settle_at: None,
        }
    }

    /// 线路上实际发出的消息：v10 对端的移动加上发送时刻，其余原样。
    fn on_wire<'a>(&self, msg: &'a Msg) -> std::borrow::Cow<'a, Msg> {
        match (self.stamp_base, msg) {
            (Some(base), Msg::MouseMove(motion)) => {
                std::borrow::Cow::Owned(Msg::from(ms_proto::MouseMoveStamped {
                    seq: motion.seq,
                    x: motion.x,
                    y: motion.y,
                    sent_us: session_us(base),
                }))
            }
            _ => std::borrow::Cow::Borrowed(msg),
        }
    }

    pub(super) async fn send(
        &mut self,
        msg: &Msg,
        stats: &mut InputPerformance,
    ) -> Result<(), String> {
        if motion_via_datagram(self.datagrams, self.buttons, msg) {
            match self.conn.send_datagram(&self.on_wire(msg)) {
                Ok(()) => {
                    self.unsettled = Some(msg.clone());
                    self.settle_at = Some(tokio::time::Instant::now() + MOTION_SETTLE);
                    return Ok(());
                }
                Err(error) => {
                    tracing::debug!(target: "mouseshare::app", %error, "移动数据报发送失败，本帧改走可靠流");
                }
            }
        }
        if matches!(msg, Msg::MouseMove(_)) {
            // 可靠流上的更新移动已覆盖数据报兜底帧。
            self.unsettled = None;
            self.settle_at = None;
        } else {
            // 点击/按键/切屏前先确保对端光标已到最后位置（对端按序号去重）。
            self.settle(stats).await?;
        }
        self.buttons = track_buttons(self.buttons, msg);
        let wire = self.on_wire(msg).into_owned();
        send_measured(&mut self.stream, &wire, stats).await
    }

    /// 经可靠流补发最后一帧数据报移动（若有）。
    pub(super) async fn settle(&mut self, stats: &mut InputPerformance) -> Result<(), String> {
        self.settle_at = None;
        match self.unsettled.take() {
            Some(last) => send_measured(&mut self.stream, &last, stats).await,
            None => Ok(()),
        }
    }
}

/// 捕获队列满时丢弃该事件是否必须重建会话：按键/点击丢失会卡键或卡按钮，
/// 移动与滚轮只损失少量位移。
pub(super) fn drop_breaks_session(ev: &InputEvent) -> bool {
    matches!(ev, InputEvent::Key { .. } | InputEvent::Button { .. })
}
