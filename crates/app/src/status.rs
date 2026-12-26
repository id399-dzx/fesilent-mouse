//! 连接质量共享状态（T-604，FR-606）。
//!
//! daemon 后台线程在心跳里写入（已连/RTT/累计断连次数），托盘事件循环每秒读出并
//! 刷新状态。频繁更新的数值使用原子量，低频错误文案使用 Mutex。

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use ms_core::control::ControlState;

use crate::auto_lock::{AutoLock, Cause};

/// RTT 未知哨兵（如尚未连上或刚断开）。
const RTT_UNKNOWN: u32 = u32::MAX;

/// 真实连接阶段；监听等待、首次核对与重连不能都显示成「正在连接」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ConnectionPhase {
    Idle,
    Discovering,
    Listening,
    Connecting,
    Pairing,
    Connected,
    Reconnecting,
    PermissionRequired,
    Failed,
}

/// 只有实际 TLS 连接产生的配对请求才会显示；不推测对端系统或授权状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingRequest {
    pub sas: String,
    pub address: String,
}

struct PendingPairing {
    request: PairingRequest,
    decision: Option<bool>,
}

/// 对端经连接报来的电量（ALPN v13 PeripheralBattery）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PeerBatteryReport {
    pub fingerprint_hex: String,
    pub own: Option<(u8, bool)>,
    pub items: Vec<ms_net::PeerPeripheral>,
}

pub struct ConnStatus {
    connected: AtomicBool,
    /// 平滑 RTT（毫秒）；[`RTT_UNKNOWN`] 表示未知。
    rtt_ms: AtomicU32,
    /// 本次进程生命周期内累计断连次数。
    disconnects: AtomicU32,
    last_error: Mutex<Option<String>>,
    phase: AtomicU8,
    /// F-1085：从「已连接」掉进「重连中」的时刻；短暂掉线（< 3 秒）界面仍显示已连接。
    reconnecting_since: Mutex<Option<std::time::Instant>>,
    control_state: AtomicU8,
    peer_address: Mutex<Option<String>>,
    interactive_pairing: AtomicBool,
    headless_first_pair: AtomicBool,
    pairing: Mutex<Option<PendingPairing>>,
    peer_fingerprint: Mutex<Option<[u8; 32]>>,
    retry_at: Mutex<Option<Instant>>,
    locked: AtomicBool,
    lock_request: AtomicU8,
    add_device: AtomicBool,
    /// 最近一次会话两端的屏幕尺寸（逻辑像素 宽, 高），供界面按真实比例画屏幕。
    screens: Mutex<Option<ScreenPair>>,
    /// 对端（证书指纹）通过 DeviceInfo 报告的机型；旧版本对端不发送。
    peer_model: Mutex<Option<([u8; 32], crate::device_model::DeviceModel)>>,
    /// 局域网内正在广播的其他设备（按发现 ID）。
    nearby: Mutex<std::collections::BTreeMap<String, ms_net::PeerInfo>>,
    /// 用户在「附近的设备」里点了配对的目标；添加模式下只连它。
    pair_target: Mutex<Option<String>>,
    /// 光标穿过屏幕边界（入屏/交还）时的回调，界面据此播放穿越提示。
    crossing_listener: Mutex<Option<CrossingListener>>,
    drag_badge_listener: Mutex<Option<DragBadgeListener>>,
    /// 快捷键呼出/收起顶部状态胶囊的回调。
    capsule_listener: Mutex<Option<CapsuleListener>>,
    /// 边缘推挤蓄力回调（Phase 3：本机贴边推挤时实时汇报落点与 0..1 蓄力比）。
    tension_listener: Mutex<Option<TensionListener>>,
    /// 本机屏幕上次变化的时刻，重连后接着用（F-1097）。
    screen_changed_at: Mutex<Option<Instant>>,
    /// 手机正在远程这台 Mac（手机屏组件报来的，F-1097）。
    phone_remote: AtomicBool,
    /// 自动锁定此刻的原因和用户作罢了哪些；放在这里，重连后接着用。
    auto_lock: Mutex<AutoLock>,
    /// 给界面看的：为什么自动锁着。没锁、或是用户自己锁的都是 None。
    auto_lock_cause: Mutex<Option<Cause>>,
    /// F-1080：最近一次「推够了却被拦下」的原因与时刻，界面取走后清空。
    blocked_crossing: Mutex<Option<ms_core::engine::BlockedCrossing>>,
    /// F-1085：引擎给出的方位建议（用户朝哪条边持续推了），界面取走后清空。
    side_hint: Mutex<Option<ms_proto::Edge>>,
    /// 文件中转架直传队列：界面 → 守护进程（经既有 QUIC 文件流发送）。
    shelf_send_outbox: Mutex<Vec<std::path::PathBuf>>,
    /// 当前会话对端的操作系统（ms_proto::OS_*；未知/旧版对端为 None）。
    peer_os: Mutex<Option<u8>>,
    /// 当前会话的穿屏换算方式（F-1067；未连接为 None）。
    crossing_mode: Mutex<Option<ms_core::physical::CrossingMode>>,
    /// 两端几何快照与对端是否支持参考线（F-1067 二期；对端尺寸未到时为 None）。
    physical_layout: Mutex<Option<(ms_core::physical::LayoutSnapshot, bool)>>,
    /// 界面 → 守护：待发给对端的参考线（只留最新一条）。
    align_guide_outbox: Mutex<Option<ms_proto::AlignGuide>>,
    /// 守护 → 界面：对端发来的参考线。
    align_guide_listener: Mutex<Option<AlignGuideListener>>,
    /// 对端经连接报来的电量（ALPN v13）：(对端指纹十六进制, 本机电池, 外设)。
    peer_battery_report: Mutex<Option<PeerBatteryReport>>,
    /// 名称同步：界面 → 守护（待发给对端）。
    name_outbox: Mutex<Vec<ms_proto::DeviceName>>,
    /// 名称同步：守护 → 界面（对端报来的自己的名字）。
    peer_reported_name: Mutex<Option<([u8; 32], String)>>,
    /// 名称同步：守护 → 界面（对端给本机起的新名字）。
    local_rename_request: Mutex<Option<String>>,
}

/// 穿越回调：参数为本机落点（平台全局坐标：macOS 点、Windows 物理像素）。
pub type CrossingListener = Box<dyn Fn(f64, f64) + Send + Sync>;
/// 跨屏拖放图标状态（T-508）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragBadgeState {
    /// 收起（拖回源端、放弃）。
    Hidden,
    /// 带着这么多文件，图标跟随光标。
    Carry(u32),
    /// 已在本机松手：图标停在落点，传输中显示进度，完成后收缩消失。
    Landing,
}

/// 跨屏拖放图标回调（守护线程 → UI 事件循环）。
pub type DragBadgeListener = Box<dyn Fn(DragBadgeState) + Send + Sync>;
pub type AlignGuideListener = Box<dyn Fn(ms_proto::AlignGuide) + Send + Sync>;

/// 参考线保留时长：松手后本机线保留、接收端无更新自动收起都用它（F-1067 二期）。
pub const GUIDE_HOLD: std::time::Duration = std::time::Duration::from_secs(3);

/// 快捷胶囊切换回调（守护线程 → UI 事件循环）。
pub type CapsuleListener = Box<dyn Fn() + Send + Sync>;

/// 边缘推挤蓄力回调（守护线程 → UI 事件循环）：`(x, y, tension)`，`tension == 0.0` 表示松手收起。
pub type TensionListener = Box<dyn Fn(f64, f64, f32) + Send + Sync>;

/// 本机与对端屏幕尺寸。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenPair {
    pub local: (f32, f32),
    pub peer: (f32, f32),
}

impl ConnStatus {
    pub fn new() -> Self {
        Self {
            connected: AtomicBool::new(false),
            rtt_ms: AtomicU32::new(RTT_UNKNOWN),
            disconnects: AtomicU32::new(0),
            last_error: Mutex::new(None),
            phase: AtomicU8::new(ConnectionPhase::Idle as u8),
            reconnecting_since: Mutex::new(None),
            control_state: AtomicU8::new(0),
            peer_address: Mutex::new(None),
            interactive_pairing: AtomicBool::new(false),
            headless_first_pair: AtomicBool::new(false),
            pairing: Mutex::new(None),
            peer_fingerprint: Mutex::new(None),
            retry_at: Mutex::new(None),
            locked: AtomicBool::new(false),
            lock_request: AtomicU8::new(0),
            add_device: AtomicBool::new(false),
            screens: Mutex::new(None),
            peer_model: Mutex::new(None),
            nearby: Mutex::new(std::collections::BTreeMap::new()),
            pair_target: Mutex::new(None),
            crossing_listener: Mutex::new(None),
            drag_badge_listener: Mutex::new(None),
            capsule_listener: Mutex::new(None),
            tension_listener: Mutex::new(None),
            screen_changed_at: Mutex::new(None),
            phone_remote: AtomicBool::new(false),
            auto_lock: Mutex::new(AutoLock::default()),
            auto_lock_cause: Mutex::new(None),
            blocked_crossing: Mutex::new(None),
            side_hint: Mutex::new(None),
            shelf_send_outbox: Mutex::new(Vec::new()),
            peer_os: Mutex::new(None),
            crossing_mode: Mutex::new(None),
            physical_layout: Mutex::new(None),
            align_guide_outbox: Mutex::new(None),
            align_guide_listener: Mutex::new(None),
            peer_battery_report: Mutex::new(None),
            name_outbox: Mutex::new(Vec::new()),
            peer_reported_name: Mutex::new(None),
            local_rename_request: Mutex::new(None),
        }
    }

    /// 标记连接状态。断开时 RTT 复位为未知。
    /// 握手交换屏幕尺寸后记录；断开后保留，界面继续按最近一次真实比例显示。
    pub fn set_screens(&self, pair: ScreenPair) {
        *self.screens.lock().unwrap_or_else(|e| e.into_inner()) = Some(pair);
    }

    pub fn set_peer_model(&self, fingerprint: [u8; 32], model: crate::device_model::DeviceModel) {
        *self.peer_model.lock().unwrap_or_else(|e| e.into_inner()) = Some((fingerprint, model));
    }

    /// 指定对端最近一次报告的机型；断开后保留，供界面继续显示。
    pub fn peer_model(&self, fingerprint: [u8; 32]) -> Option<crate::device_model::DeviceModel> {
        self.peer_model
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .filter(|(fp, _)| *fp == fingerprint)
            .map(|(_, model)| model.clone())
    }

    pub fn screens(&self) -> Option<ScreenPair> {
        *self.screens.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_connected(&self, on: bool) {
        if on {
            *self.retry_at.lock().unwrap_or_else(|e| e.into_inner()) = None;
            self.clear_error();
            self.phase
                .store(ConnectionPhase::Connected as u8, Ordering::Relaxed);
        }
        self.connected.store(on, Ordering::Relaxed);
        if !on {
            // A queued Windows shelf send belongs to the current session only.
            self.take_shelf_send();
            *self
                .peer_fingerprint
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = None;
            self.set_lock(false, None);
            self.rtt_ms.store(RTT_UNKNOWN, Ordering::Relaxed);
            self.control_state.store(0, Ordering::Relaxed);
            *self.peer_address.lock().unwrap_or_else(|e| e.into_inner()) = None;
            self.clear_pairing();
            // 收尾不能把 Failed/PermissionRequired 擦成 Idle，界面还需展示恢复入口。
            if !matches!(
                self.phase(),
                ConnectionPhase::Failed | ConnectionPhase::PermissionRequired
            ) {
                self.set_phase(ConnectionPhase::Idle);
            }
        }
    }

    pub fn phase(&self) -> ConnectionPhase {
        match self.phase.load(Ordering::Relaxed) {
            1 => ConnectionPhase::Discovering,
            2 => ConnectionPhase::Listening,
            3 => ConnectionPhase::Connecting,
            4 => ConnectionPhase::Pairing,
            5 => ConnectionPhase::Connected,
            6 => ConnectionPhase::Reconnecting,
            7 => ConnectionPhase::PermissionRequired,
            8 => ConnectionPhase::Failed,
            _ => ConnectionPhase::Idle,
        }
    }

    pub(crate) fn set_phase(&self, phase: ConnectionPhase) {
        let previous = self.phase();
        {
            let mut since = self
                .reconnecting_since
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if phase != ConnectionPhase::Reconnecting {
                *since = None;
            } else if previous == ConnectionPhase::Connected || since.is_none() {
                *since = Some(std::time::Instant::now());
            }
        }
        self.phase.store(phase as u8, Ordering::Relaxed);
    }

    /// F-1085：给界面看的连接阶段——重连在 3 秒内恢复就不打扰用户，仍显示「已连接」。
    pub fn displayed_phase(&self) -> ConnectionPhase {
        self.displayed_phase_at(std::time::Instant::now())
    }

    fn displayed_phase_at(&self, now: std::time::Instant) -> ConnectionPhase {
        let phase = self.phase();
        if phase == ConnectionPhase::Reconnecting
            && let Some(since) = *self
                .reconnecting_since
                .lock()
                .unwrap_or_else(|e| e.into_inner())
            && now.saturating_duration_since(since) < RECONNECT_QUIET
        {
            return ConnectionPhase::Connected;
        }
        phase
    }

    /// 当前控制权直接来自引擎，不通过按键活动或窗口焦点猜测。
    pub fn control_state(&self) -> ControlState {
        match self.control_state.load(Ordering::Relaxed) {
            1 => ControlState::Remote,
            2 => ControlState::Controlled,
            _ => ControlState::Local,
        }
    }

    pub(crate) fn set_control_state(&self, state: ControlState) {
        let value = match state {
            ControlState::Local => 0,
            ControlState::Remote => 1,
            ControlState::Controlled => 2,
        };
        self.control_state.store(value, Ordering::Relaxed);
    }

    pub fn peer_address(&self) -> Option<String> {
        self.peer_address
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub(crate) fn set_peer_address(&self, address: String) {
        *self.peer_address.lock().unwrap_or_else(|e| e.into_inner()) = Some(address);
    }

    pub fn peer_fingerprint(&self) -> Option<[u8; 32]> {
        *self
            .peer_fingerprint
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }
    pub(crate) fn set_peer_fingerprint(&self, fp: [u8; 32]) {
        *self
            .peer_fingerprint
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(fp);
    }
    pub(crate) fn retry_after(&self, delay: Duration) {
        *self.retry_at.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now() + delay);
        self.set_phase(ConnectionPhase::Reconnecting);
    }
    pub fn retry_seconds(&self) -> Option<u64> {
        self.retry_at
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .map(|t| t.saturating_duration_since(Instant::now()).as_secs() + 1)
    }
    pub fn local_locked(&self) -> bool {
        self.locked.load(Ordering::Acquire)
    }
    pub fn request_local_lock(&self, locked: bool) {
        self.lock_request
            .store(if locked { 1 } else { 2 }, Ordering::Release);
    }
    pub(crate) fn take_lock_request(&self) -> Option<bool> {
        match self.lock_request.swap(0, Ordering::AcqRel) {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        }
    }
    /// 锁没锁，自动锁上的话是为什么。先写原因：界面看到锁上时，原因已经在了。
    pub(crate) fn set_lock(&self, locked: bool, cause: Option<Cause>) {
        *self
            .auto_lock_cause
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = cause;
        self.locked.store(locked, Ordering::Release);
    }
    pub fn auto_lock_cause(&self) -> Option<Cause> {
        self.auto_lock_cause
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    pub(crate) fn auto_lock(&self) -> MutexGuard<'_, AutoLock> {
        self.auto_lock.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub(crate) fn set_screen_changed_at(&self, at: Option<Instant>) {
        *self
            .screen_changed_at
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = at;
    }
    pub(crate) fn screen_changed_at(&self) -> Option<Instant> {
        *self
            .screen_changed_at
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn set_phone_remote(&self, on: bool) {
        self.phone_remote.store(on, Ordering::Release);
    }
    pub fn phone_remote(&self) -> bool {
        self.phone_remote.load(Ordering::Acquire)
    }
    pub fn allow_add_device(&self, allowed: bool) {
        self.add_device.store(allowed, Ordering::Release);
        if !allowed {
            self.set_pair_target(None);
        }
    }

    pub fn queue_name(&self, message: ms_proto::DeviceName) {
        let mut outbox = self.name_outbox.lock().unwrap_or_else(|e| e.into_inner());
        // 同类消息只留最新一条。
        outbox.retain(|m| m.yours != message.yours);
        outbox.push(message);
    }

    pub fn take_name_outbox(&self) -> Vec<ms_proto::DeviceName> {
        std::mem::take(&mut *self.name_outbox.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub fn report_peer_name(&self, fingerprint: [u8; 32], name: String) {
        *self
            .peer_reported_name
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some((fingerprint, name));
    }

    pub fn take_peer_reported_name(&self) -> Option<([u8; 32], String)> {
        self.peer_reported_name
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    pub fn request_local_rename(&self, name: String) {
        *self
            .local_rename_request
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(name);
    }

    pub fn take_local_rename(&self) -> Option<String> {
        self.local_rename_request
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    pub fn set_crossing_listener(&self, listener: Option<CrossingListener>) {
        *self
            .crossing_listener
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = listener;
    }

    /// 仅在穿越时调用（每次跨屏一次），不在移动热路径上。
    pub fn notify_crossing(&self, x: f64, y: f64) {
        if let Some(listener) = self
            .crossing_listener
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            listener(x, y);
        }
    }

    pub fn set_capsule_listener(&self, listener: Option<CapsuleListener>) {
        *self
            .capsule_listener
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = listener;
    }

    pub fn notify_capsule_toggle(&self) {
        if let Some(listener) = self
            .capsule_listener
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            listener();
        }
    }

    pub fn set_tension_listener(&self, listener: Option<TensionListener>) {
        *self
            .tension_listener
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = listener;
    }

    pub fn notify_edge_tension(&self, x: f64, y: f64, tension: f32) {
        if let Some(listener) = self
            .tension_listener
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            listener(x, y, tension);
        }
    }

    /// F-1080：守护进程报告一次「推够了却被拦下」。
    pub fn set_blocked_crossing(&self, reason: ms_core::engine::BlockedCrossing) {
        *self
            .blocked_crossing
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(reason);
    }

    /// F-1085：守护进程报告一次方位建议。
    pub fn set_side_hint(&self, edge: ms_proto::Edge) {
        *self.side_hint.lock().unwrap_or_else(|e| e.into_inner()) = Some(edge);
    }

    /// F-1085：界面取走方位建议。
    pub fn take_side_hint(&self) -> Option<ms_proto::Edge> {
        self.side_hint
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    /// F-1080：界面取走待显示的「被拦下」原因。
    pub fn take_blocked_crossing(&self) -> Option<ms_core::engine::BlockedCrossing> {
        self.blocked_crossing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    pub fn queue_for_peer(&self, expected: [u8; 32], paths: Vec<std::path::PathBuf>) -> bool {
        let mut outbox = self
            .shelf_send_outbox
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if paths.is_empty() || !self.connected() || self.peer_fingerprint() != Some(expected) {
            return false;
        }
        outbox.extend(paths);
        true
    }

    pub fn shelf_pending(&self) -> bool {
        !self
            .shelf_send_outbox
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
    }
    pub fn take_shelf_send(&self) -> Vec<std::path::PathBuf> {
        std::mem::take(
            &mut *self
                .shelf_send_outbox
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
        )
    }

    pub fn set_peer_os(&self, os: Option<u8>) {
        *self.peer_os.lock().unwrap_or_else(|e| e.into_inner()) = os;
    }

    /// 当前会话对端的操作系统（ms_proto::OS_*）。
    pub fn peer_os(&self) -> Option<u8> {
        *self.peer_os.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_crossing_mode(&self, mode: Option<ms_core::physical::CrossingMode>) {
        *self.crossing_mode.lock().unwrap_or_else(|e| e.into_inner()) = mode;
    }

    /// 当前会话的穿屏换算方式（按物理尺寸或按比例及原因）。
    pub fn crossing_mode(&self) -> Option<ms_core::physical::CrossingMode> {
        *self.crossing_mode.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_physical_layout(&self, layout: Option<(ms_core::physical::LayoutSnapshot, bool)>) {
        *self
            .physical_layout
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = layout;
    }

    /// 两端几何快照与对端是否支持参考线。
    pub fn physical_layout(&self) -> Option<(ms_core::physical::LayoutSnapshot, bool)> {
        self.physical_layout
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// 界面放入一条待发参考线（覆盖未发出的旧的）。
    pub fn push_align_guide(&self, guide: ms_proto::AlignGuide) {
        *self
            .align_guide_outbox
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(guide);
    }

    pub fn take_align_guide(&self) -> Option<ms_proto::AlignGuide> {
        self.align_guide_outbox
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    pub fn set_align_guide_listener(&self, listener: Option<AlignGuideListener>) {
        *self
            .align_guide_listener
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = listener;
    }

    /// 对端发来参考线（或会话结束时收起）。
    pub fn notify_align_guide(&self, guide: ms_proto::AlignGuide) {
        if let Some(listener) = self
            .align_guide_listener
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            listener(guide);
        }
    }

    pub fn set_drag_badge_listener(&self, listener: Option<DragBadgeListener>) {
        *self
            .drag_badge_listener
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = listener;
    }

    /// 跨屏拖放图标状态变化（T-508）。
    pub fn notify_drag_badge(&self, state: DragBadgeState) {
        if let Some(listener) = self
            .drag_badge_listener
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            listener(state);
        }
    }

    pub fn set_pair_target(&self, device_id: Option<String>) {
        *self.pair_target.lock().unwrap_or_else(|e| e.into_inner()) = device_id;
    }

    pub fn pair_target(&self) -> Option<String> {
        self.pair_target
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn upsert_nearby(&self, peer: ms_net::PeerInfo) {
        self.nearby
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(peer.device_id.clone(), peer);
    }

    pub fn remove_nearby(&self, device_id: &str) {
        self.nearby
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(device_id);
    }

    pub fn clear_nearby(&self) {
        self.nearby
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    /// 附近设备快照，按名称排序（同名按 ID），界面与连接循环顺序一致。
    pub fn nearby(&self) -> Vec<ms_net::PeerInfo> {
        let mut list: Vec<_> = self
            .nearby
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        list.sort_by(|a, b| {
            a.name
                .cmp(&b.name)
                .then_with(|| a.device_id.cmp(&b.device_id))
        });
        list
    }

    /// 排除与本机建立会话的对端，只屏蔽正在与其他电脑互控的设备。
    pub fn peer_busy(&self, fingerprint: &str) -> bool {
        if self.connected()
            && self.peer_fingerprint().is_some_and(|fp| {
                ms_core::topology::DeviceId::from_fingerprint(fp).to_string() == fingerprint
            })
        {
            return false;
        }
        self.nearby
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .any(|p| p.busy && !p.device_id.is_empty() && fingerprint.starts_with(&p.device_id))
    }
    /// 根据已保存设备的指纹读取其广播电量。
    pub fn battery_for_fingerprint(&self, fingerprint_hex: &str) -> Option<(u8, bool)> {
        if fingerprint_hex.is_empty() {
            return None;
        }
        let guard = self.nearby.lock().unwrap_or_else(|e| e.into_inner());
        guard.values().find_map(|peer| {
            (!peer.device_id.is_empty() && fingerprint_hex.starts_with(&peer.device_id))
                .then_some(peer.battery)
                .flatten()
        })
    }

    /// 当前已连接对端的实时电量：优先用连接报来的（ALPN v13），否则用局域网 mDNS 广播的。
    pub fn active_peer_battery(&self) -> Option<(u8, bool)> {
        let fp = self.peer_fingerprint()?;
        let hex: String = fp.iter().map(|b| format!("{b:02x}")).collect();
        if let Some(report) = self.battery_report_for(&hex) {
            return report.own;
        }
        self.battery_for_fingerprint(&hex)
    }

    /// 记下对端经连接报来的电量（ALPN v13）。
    pub(crate) fn set_peer_battery_report(&self, report: PeerBatteryReport) {
        *self
            .peer_battery_report
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(report);
    }

    /// 新连接开始时清掉上一次连接报来的电量，免得旧版对端（不发 v13 消息）沿用旧数据。
    pub(crate) fn clear_peer_battery_report(&self) {
        *self
            .peer_battery_report
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
    }

    fn battery_report_for(&self, hex: &str) -> Option<PeerBatteryReport> {
        self.peer_battery_report
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .filter(|r| !hex.is_empty() && r.fingerprint_hex == hex)
            .cloned()
    }

    /// 当前已连接对端（或指定指纹对端）的无线外设电量：优先用连接报来的（ALPN v13），否则用 mDNS 广播的。
    pub fn peer_peripherals(&self, fingerprint_hex: Option<&str>) -> Vec<ms_net::PeerPeripheral> {
        let target_hex = self
            .peer_fingerprint()
            .map(|fp| fp.iter().map(|b| format!("{b:02x}")).collect::<String>())
            .or_else(|| fingerprint_hex.map(str::to_owned));
        let Some(hex) = target_hex else {
            return Vec::new();
        };
        if let Some(report) = self.battery_report_for(&hex) {
            return report.items;
        }
        let guard = self.nearby.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .values()
            .find(|peer| !peer.device_id.is_empty() && hex.starts_with(&peer.device_id))
            .map(|peer| peer.peripherals.clone())
            .unwrap_or_default()
    }
    pub(crate) fn adding_device(&self) -> bool {
        self.add_device.load(Ordering::Acquire)
    }

    /// 设置窗启用人工核对；CLI/headless 默认拒绝首次自动信任（见 `allow_headless_first_pair`）。
    pub fn require_pairing_confirmation(&self, required: bool) {
        self.interactive_pairing.store(required, Ordering::Release);
    }

    pub(crate) fn pairing_confirmation_required(&self) -> bool {
        self.interactive_pairing.load(Ordering::Acquire)
    }

    /// 无头模式显式开启（`--trust-first-peer`）后才允许首次自动信任空信任列表下的首个对端。
    pub fn allow_headless_first_pair(&self, allowed: bool) {
        self.headless_first_pair.store(allowed, Ordering::Release);
    }

    pub(crate) fn headless_first_pair_allowed(&self) -> bool {
        self.headless_first_pair.load(Ordering::Acquire)
    }

    pub fn pending_pairing(&self) -> Option<PairingRequest> {
        self.pairing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|pending| pending.request.clone())
    }

    pub(crate) fn begin_pairing(&self, request: PairingRequest) {
        self.clear_error();
        *self.pairing.lock().unwrap_or_else(|e| e.into_inner()) = Some(PendingPairing {
            request,
            decision: None,
        });
        self.set_phase(ConnectionPhase::Pairing);
    }

    /// 首次选择生效，防止同一帧或重复点击覆盖已作出的决定。
    pub fn decide_pairing(&self, approved: bool) {
        if let Some(pending) = self
            .pairing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
            && pending.decision.is_none()
        {
            pending.decision = Some(approved);
        }
    }

    pub(crate) fn pairing_decision(&self) -> Option<bool> {
        self.pairing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(|pending| pending.decision)
    }

    pub(crate) fn clear_pairing(&self) {
        *self.pairing.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub fn set_rtt_ms(&self, ms: u32) {
        self.rtt_ms.store(ms, Ordering::Relaxed);
    }

    /// 累计一次断连（仅真断连调用，用户主动暂停不计）。
    pub fn inc_disconnect(&self) {
        self.disconnects.fetch_add(1, Ordering::Relaxed);
    }

    pub fn connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }

    pub fn rtt_ms(&self) -> Option<u32> {
        let v = self.rtt_ms.load(Ordering::Relaxed);
        (v != RTT_UNKNOWN).then_some(v)
    }

    pub fn disconnects(&self) -> u32 {
        self.disconnects.load(Ordering::Relaxed)
    }

    /// 可直接显示的错误提示；daemon 只写不含路径、证书或原始输入的帮助文案。
    pub fn last_error(&self) -> Option<String> {
        self.last_error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn clear_error(&self) {
        *self.last_error.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub(crate) fn set_error(&self, message: impl Into<String>) {
        self.set_connected(false);
        self.set_phase(ConnectionPhase::Failed);
        *self.last_error.lock().unwrap_or_else(|e| e.into_inner()) = Some(message.into());
    }

    /// 托盘状态行文字。
    pub fn summary(&self) -> String {
        if self.connected() {
            match self.rtt_ms() {
                Some(ms) => format!("● 已连接 · 延迟 {ms} ms · 断连 {} 次", self.disconnects()),
                None => format!("● 已连接 · 延迟 -- · 断连 {} 次", self.disconnects()),
            }
        } else {
            match self.last_error() {
                Some(error) => format!("○ 连接异常 · {error}"),
                None => format!("○ 未连接 · 断连 {}", self.disconnects()),
            }
        }
    }
}

impl Default for ConnStatus {
    fn default() -> Self {
        Self::new()
    }
}

/// F-1085：重连多久之内界面不提示。
const RECONNECT_QUIET: std::time::Duration = std::time::Duration::from_secs(3);

#[cfg(test)]
mod tests {
    #[test]
    fn 短暂重连不提示_超过三秒才显示重连中() {
        let s = ConnStatus::default();
        s.set_phase(ConnectionPhase::Connected);
        s.set_phase(ConnectionPhase::Reconnecting);
        let now = std::time::Instant::now();
        assert_eq!(s.displayed_phase_at(now), ConnectionPhase::Connected);
        assert_eq!(
            s.displayed_phase_at(now + std::time::Duration::from_secs(4)),
            ConnectionPhase::Reconnecting
        );
        s.set_phase(ConnectionPhase::Connected);
        assert_eq!(s.displayed_phase(), ConnectionPhase::Connected);
    }

    #[test]
    fn 连接报来的电量优先于广播_新连接清空() {
        let status = ConnStatus::new();
        let fp = [0xab_u8; 32];
        let hex: String = fp.iter().map(|b| format!("{b:02x}")).collect();
        let periph = |name: &str, pct| ms_net::PeerPeripheral {
            name: name.into(),
            percent: Some(pct),
            estimated: false,
            wired: false,
        };
        status.upsert_nearby(ms_net::PeerInfo {
            device_id: hex[..16].to_owned(),
            name: "win".into(),
            proto_ver: 1,
            addrs: Vec::new(),
            port: 1,
            model: None,
            form: None,
            os: None,
            busy: false,
            battery: Some((50, false)),
            peripherals: vec![periph("广播鼠标", 30)],
        });
        status.set_peer_fingerprint(fp);
        // 没有连接报告时沿用广播。
        assert_eq!(status.peer_peripherals(None)[0].name, "广播鼠标");
        assert_eq!(status.active_peer_battery(), Some((50, false)));
        status.set_peer_battery_report(PeerBatteryReport {
            fingerprint_hex: hex.clone(),
            own: Some((84, true)),
            items: vec![periph("MX Master 3S", 15)],
        });
        assert_eq!(status.peer_peripherals(None)[0].name, "MX Master 3S");
        assert_eq!(status.active_peer_battery(), Some((84, true)));
        // 别的对端的报告不串用。
        status.set_peer_battery_report(PeerBatteryReport {
            fingerprint_hex: "00".repeat(32),
            own: None,
            items: Vec::new(),
        });
        assert_eq!(status.peer_peripherals(None)[0].name, "广播鼠标");
        status.clear_peer_battery_report();
        assert_eq!(status.active_peer_battery(), Some((50, false)));
    }

    use super::*;

    #[test]
    fn 参考线发件箱只留最新一条() {
        let status = ConnStatus::new();
        assert_eq!(status.take_align_guide(), None);
        let guide = |ratio| ms_proto::AlignGuide {
            edge: ms_proto::Edge::Left,
            ratio,
            on: true,
        };
        status.push_align_guide(guide(0.1));
        status.push_align_guide(guide(0.2));
        assert_eq!(status.take_align_guide(), Some(guide(0.2)));
        assert_eq!(status.take_align_guide(), None);
    }

    #[test]
    fn 未连接时摘要无rtt() {
        let s = ConnStatus::new();
        assert!(!s.connected());
        assert_eq!(s.rtt_ms(), None);
        assert_eq!(s.summary(), "○ 未连接 · 断连 0");
    }

    #[test]
    fn shelf_queue_does_not_cross_sessions() {
        let s = ConnStatus::new();
        s.set_peer_fingerprint([1; 32]);
        s.set_connected(true);
        assert!(!s.queue_for_peer([2; 32], vec!["wrong".into()]));
        assert!(s.queue_for_peer([1; 32], vec!["local".into()]));
        assert!(s.shelf_pending());
        s.set_connected(false);
        assert!(s.take_shelf_send().is_empty());
        assert!(!s.queue_for_peer([1; 32], vec!["late".into()]));
    }

    #[test]
    fn 已连接显示rtt与断连数() {
        let s = ConnStatus::new();
        s.set_connected(true);
        s.set_rtt_ms(12);
        assert_eq!(s.rtt_ms(), Some(12));
        assert_eq!(s.summary(), "● 已连接 · 延迟 12 ms · 断连 0 次");
    }

    #[test]
    fn 断开复位rtt并累计断连() {
        let s = ConnStatus::new();
        s.set_connected(true);
        s.set_rtt_ms(20);
        s.inc_disconnect();
        s.set_connected(false);
        assert_eq!(s.rtt_ms(), None, "断开后 RTT 应未知");
        assert_eq!(s.disconnects(), 1);
        assert_eq!(s.summary(), "○ 未连接 · 断连 1");
    }

    #[test]
    fn 错误跨线程可读且恢复连接后清除() {
        let s = std::sync::Arc::new(ConnStatus::new());
        s.set_connected(true);
        s.set_rtt_ms(12);
        let writer = std::sync::Arc::clone(&s);
        assert!(
            std::thread::spawn(move || writer.set_error("请在 Mac 端启用互控"))
                .join()
                .is_ok()
        );
        assert!(!s.connected());
        assert_eq!(s.rtt_ms(), None);
        assert_eq!(s.last_error().as_deref(), Some("请在 Mac 端启用互控"));
        assert!(s.summary().contains("请在 Mac 端启用互控"));
        s.set_connected(true);
        assert_eq!(s.last_error(), None);
        assert!(!s.summary().contains("连接异常"));
        s.set_error("连接中断");
        s.clear_error();
        assert_eq!(s.last_error(), None);
        assert_eq!(s.summary(), "○ 未连接 · 断连 0");
    }

    #[test]
    fn 断开连接清除控制目标地址与待确认配对() {
        let status = ConnStatus::new();
        status.set_peer_address("192.168.1.20:53728".to_owned());
        status.set_connected(true);
        status.set_control_state(ControlState::Remote);
        status.begin_pairing(PairingRequest {
            sas: "123456".to_owned(),
            address: "192.168.1.20:53728".to_owned(),
        });
        status.set_connected(false);
        assert!(!status.connected());
        assert_eq!(status.control_state(), ControlState::Local);
        assert_eq!(status.peer_address(), None);
        assert_eq!(status.pending_pairing(), None);

        status.set_error("尚未授予辅助功能权限");
        status.set_phase(ConnectionPhase::PermissionRequired);
        status.set_connected(false);
        assert_eq!(status.phase(), ConnectionPhase::PermissionRequired);
        assert!(status.last_error().is_some());
    }

    #[test]
    fn 配对决定不可覆盖且新请求不复用旧决定() {
        let status = ConnStatus::new();
        assert!(!status.pairing_confirmation_required());
        status.require_pairing_confirmation(true);
        assert!(status.pairing_confirmation_required());
        let request = PairingRequest {
            sas: "654321".to_owned(),
            address: "192.168.1.20:53728".to_owned(),
        };
        status.begin_pairing(request.clone());
        assert_eq!(status.phase(), ConnectionPhase::Pairing);
        assert_eq!(status.pending_pairing(), Some(request.clone()));
        assert_eq!(status.pairing_decision(), None);
        status.decide_pairing(false);
        status.decide_pairing(true);
        assert_eq!(status.pairing_decision(), Some(false));

        status.clear_pairing();
        assert_eq!(status.pending_pairing(), None);
        status.begin_pairing(request);
        assert_eq!(status.pairing_decision(), None);
    }
}
