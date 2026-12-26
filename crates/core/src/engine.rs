//! 编织引擎：把捕获事件、控制权状态机、坐标映射、影子光标、协议消息串成一条
//! 链路（DEVELOPMENT.md §5.1）。引擎本身不碰平台/网络，输入是事件、输出是
//! "要发给对端的消息 + 要执行的平台动作 + 要注入的命令"，便于回环端到端单测。

use ms_platform::{Button, InputEvent, Rect};
use ms_proto::{self as proto, Layout, Msg};

use crate::control::{Action, ControlEvent, ControlMachine, ControlState, Signal};
use crate::input_map::{ModifierMode, Shortcut, ShortcutTracker, map_modifier};
use crate::layout::{
    Point, clamp_to_rect, detect_exit, entry_point_off_corners, inset_from_edge, opposite,
    push_toward,
};
use crate::shadow::{SeqGate, ShadowCursor};

/// 要在本机执行的注入命令（被控端）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Inject {
    MoveTo { x: f64, y: f64 },
    WarpTo { x: f64, y: f64 },
    Key { hid: u16, down: bool },
    Button { btn: u8, down: bool },
    Scroll { dx: f32, dy: f32, precise: bool },
    ReleaseAll,
}

/// 用户朝对端方向推够了距离、却没有穿屏的原因（F-1080）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockedCrossing {
    /// 本机已锁定（手动或自动）。
    Locked,
    /// 本机设为「仅接收」，不能主动控制对端。
    ReceiveOnly,
    /// 刚进入就被另一台退回（F-1086：它已手动锁定，或有人正用它的鼠标）。
    PeerRefused,
}

/// 引擎一次处理的输出。
#[derive(Debug, Default)]
pub struct EngineOut {
    /// 要发送给对端的协议消息。
    pub to_peer: Vec<Msg>,
    /// 要执行的平台动作（grab/光标/warp 等）。
    pub actions: Vec<Action>,
    /// 要注入的命令（被控端）。
    pub inject: Vec<Inject>,
}

/// 交还控制权返回本机时，光标还原到「离开点」后再朝屏幕内侧回缩的距离（像素）。
/// 避免还原到正贴边缘的位置——既贴边手感差，又容易立刻再次触发穿越。
const RETURN_INSET: f64 = 20.0;
/// F-1077：贴边时背离边缘超过这么多像素就清零推挤蓄力（滤掉来回抖动）。
// F-1089：原为 2.0，1 像素来回漂移（光标始终在边缘带内）仍会一直累积蓄力而误穿；
// 任何 ≥1 像素的背离都清零。场景测试 crossing_matrix「边上轻微抖动_不会误穿」。
const AWAY_RESET_PX: f64 = 0.5;
/// F-1077：被控时本机鼠标净位移超过这么多像素即收回控制权。
const CONTROLLED_TAKEBACK_PX: f64 = 120.0;
/// F-1080：关闭推挤阈值时，被拦下的推挤要累计这么多像素才报原因。
const BLOCKED_PUSH_PX: f64 = 40.0;
/// F-1086：进入对端后转发不到这么多次移动就被退回，视为「对端不让进」。
const REFUSED_ENTRY_MOVES: u32 = 30;
/// F-1085：朝非对端方位的边累计推这么多像素，才给出方位建议（刻意推，而不是碰到）。
const SIDE_HINT_PX: f64 = 120.0;

/// 边缘触发参数。
pub struct EdgeConfig {
    pub threshold: f64,
    pub corner_dead: f64,
}

impl Default for EdgeConfig {
    fn default() -> Self {
        Self {
            threshold: 1.0,
            corner_dead: 10.0,
        }
    }
}

pub struct Engine {
    machine: ControlMachine,
    own_rect: Rect,
    peer_rect: Rect,
    layout: Layout,
    cfg: EdgeConfig,
    /// LOCAL 态本机光标估计（累积相对位移，用于边缘判定）。
    local_pos: Point,
    /// F-1097：手机连着，主屏旁边多了一块手机屏。
    phone_here: bool,
    /// 上次穿越离开本机时的光标位置（已朝屏内回缩 [`RETURN_INSET`]）。
    /// 交还控制权（`WarpCursorReturn`）时据此把本机光标还原到离开处，
    /// 而不是停在 grab 期间被拉去的屏幕中心。
    exit_pos: Point,
    /// REMOTE 态影子光标。
    shadow: Option<ShadowCursor>,
    /// CONTROLLED 态序号门。
    gate: SeqGate,
    /// 被控端注入时的修饰键映射模式（FR-302）。
    mod_mode: ModifierMode,
    /// REMOTE 返回检测迟滞标志：进入 REMOTE 时为 false，影子先离开返回带后置 true，
    /// 之后再进入返回带才真正交还控制。避免「入口点贴边 → 瞬间被弹回」（问题 A）。
    remote_armed: bool,
    /// 本端是否允许主动发起控制对端（从属端置 false，只被控不反控；单向主从）。
    can_initiate: bool,
    /// 注入滚轮时反转纵向方向（被控端本地偏好）。
    invert_scroll: bool,
    /// 控制对端时仅缩放纵向滚轮；小数余量跨同方向事件累积。
    scroll_scaler: ScrollScaler,
    /// 控制端位移换算到对端坐标单位的倍率（两端逻辑像素一致，见 [`cross_scale`]）。
    motion_scale: f64,
    /// 移动帧走不可靠数据报（两端均支持时由会话开启）。开启后控制端序号跨多轮
    /// 控制连续递增，被控端不随 EnterScreen 清空序号门，迟到的旧帧不会拉回光标。
    datagram_motion: bool,
    /// 控制端最近发出的移动序号（数据报模式下作为下一轮的起点）。
    motion_seq: u32,
    /// 边缘"刻意触发"推挤阈值（像素，T-511，FR-205/207）：贴住朝对端那条边后，须继续
    /// 朝该边累计推够此距离才穿越，避免一碰边就穿越（够不着菜单栏/任务栏）。
    /// `<= 0` 时退化为「贴边即穿越」（旧行为，库默认）；应用层默认设非零值。
    edge_push_dist: f64,
    /// 当前贴边累计的推挤量（达 `edge_push_dist` 即穿越并清零；离开边缘带也清零）。
    edge_push_accum: f64,
    /// 交还控制权"刻意触发"推挤阈值（像素，T-515）：REMOTE 态影子回到返回边后，须继续
    /// 朝该边累计推够此距离才交还控制权，避免贴对端那条边就瞬间弹回（够不着对端菜单栏）。
    /// `<= 0` 时退化为「贴边即交还」（旧行为，库默认）；仅在控制方（REMOTE 态）生效。
    return_push_dist: f64,
    /// 当前返回边累计的推挤量（达 `return_push_dist` 即交还并清零；离开返回带也清零）。
    return_push_accum: f64,
    /// F-1077：被控时本机物理鼠标的净位移（来回抖动相互抵消），超过阈值即收回控制权。
    controlled_local_net: (f64, f64),
    /// F-1080：穿屏被拦下时的推挤蓄力，与正常蓄力同样规则（背离清零、离开边缘清零）。
    blocked_push_accum: f64,
    /// F-1080：最近一次「推够了却被拦下」的原因，界面取走后清空。
    blocked: Option<BlockedCrossing>,
    /// F-1086：本次贴边已报过「被拦下」，离开边缘前不再重复报。
    blocked_reported: bool,
    /// F-1086：当前锁定来自自动锁定（只拦本机穿出，不拒绝对端进入）。
    auto_lock: bool,
    /// F-1086：刚被对端退回；须先往回移一点才重新蓄力，避免贴边反复进出。
    entry_rearm: bool,
    /// F-1086：本次进入对端后已转发的移动次数。
    remote_moves: u32,
    /// F-1085：首次使用时学习方位——朝非对端方位的边持续推挤，报出那条边作为建议。
    side_learning: bool,
    side_probe: Option<(proto::Edge, f64)>,
    side_hint: Option<proto::Edge>,
    local_locked: bool,
    shortcuts: Option<(Shortcut, Shortcut)>,
    switch_tracker: ShortcutTracker,
    lock_tracker: ShortcutTracker,
    /// 双方同时发起控制时，由证书指纹确定唯一胜方，避免双端同时 grab。
    wins_collision: bool,
    display_offset: f64,
    consumed_shortcut_keys: [bool; 256],
    /// 按物理尺寸穿屏（F-1067）：开关与两端显示器尺寸；对端未收到前为 None。
    physical_align: bool,
    /// 两端沿相邻边的对齐位置（0 顶/左对齐，0.5 居中，1 底/右对齐）。
    physical_align_pos: f64,
    own_physical: Vec<crate::physical::Monitor>,
    peer_physical: Option<Vec<crate::physical::Monitor>>,
}

/// (x, y) 在 `rect` 之外。留 1 像素余量：macOS 上光标贴着右边缘时是 3839.99 这样的小数。
fn beyond(rect: &Rect, x: f64, y: f64) -> bool {
    x < rect.x - 1.0 || y < rect.y - 1.0 || x > rect.x + rect.w + 1.0 || y > rect.y + rect.h + 1.0
}

impl Engine {
    pub fn new(own_rect: Rect, peer_rect: Rect, layout: Layout, cfg: EdgeConfig) -> Self {
        let local_pos = Point {
            x: own_rect.x + own_rect.w / 2.0,
            y: own_rect.y + own_rect.h / 2.0,
        };
        Self {
            machine: ControlMachine::new(),
            own_rect,
            peer_rect,
            layout,
            cfg,
            local_pos,
            phone_here: false,
            exit_pos: local_pos,
            shadow: None,
            gate: SeqGate::new(),
            mod_mode: ModifierMode::Position,
            remote_armed: false,
            can_initiate: true,
            invert_scroll: false,
            scroll_scaler: ScrollScaler::default(),
            motion_scale: 1.0,
            datagram_motion: false,
            motion_seq: 0,
            edge_push_dist: 0.0,
            edge_push_accum: 0.0,
            return_push_dist: 0.0,
            return_push_accum: 0.0,
            controlled_local_net: (0.0, 0.0),
            blocked_push_accum: 0.0,
            blocked: None,
            blocked_reported: false,
            auto_lock: false,
            entry_rearm: false,
            remote_moves: 0,
            side_learning: false,
            side_probe: None,
            side_hint: None,
            local_locked: false,
            shortcuts: None,
            switch_tracker: ShortcutTracker::default(),
            lock_tracker: ShortcutTracker::default(),
            wins_collision: false,
            display_offset: 0.0,
            consumed_shortcut_keys: [false; 256],
            physical_align: true,
            physical_align_pos: 0.5,
            own_physical: Vec::new(),
            peer_physical: None,
        }
    }

    pub fn state(&self) -> ControlState {
        self.machine.state()
    }

    /// 接收端连续移动合并的序号基准；不向网络公开、不改变序号门。
    pub fn peer_motion_sequence(&self) -> Option<u32> {
        self.gate.last()
    }

    /// 设置被控端修饰键映射模式（FR-302）。
    pub fn set_modifier_mode(&mut self, mode: ModifierMode) {
        self.mod_mode = mode;
    }

    /// 设为从属端（false）：本端不主动发起控制对端，只接受被控（单向主从）。
    pub fn set_can_initiate(&mut self, yes: bool) {
        self.can_initiate = yes;
    }

    /// 反转注入滚轮的纵向方向。
    pub fn set_invert_scroll(&mut self, yes: bool) {
        self.invert_scroll = yes;
    }

    /// 设置控制 Mac 时的纵向滚轮倍率。倍率变化会清除旧倍率余量。
    pub fn set_scroll_speed(&mut self, factor: f64) {
        self.scroll_scaler.set_factor(factor);
    }

    /// 设置控制对端时的位移倍率（通常为 [`cross_scale`] 的结果）。
    pub fn set_motion_scale(&mut self, factor: f64) {
        self.motion_scale = if factor.is_finite() && factor > 0.0 {
            factor.clamp(MIN_MOTION_SCALE, MAX_MOTION_SCALE)
        } else {
            1.0
        };
    }

    pub fn motion_scale(&self) -> f64 {
        self.motion_scale
    }

    /// 两端协商支持移动数据报时开启（每个会话一次，在首次切屏前设置）。
    pub fn set_datagram_motion(&mut self, enabled: bool) {
        self.datagram_motion = enabled;
    }

    /// 实时更新屏幕布局（对端方位），用于设置改动即时生效（不必重启互控）。
    pub fn set_layout(&mut self, layout: Layout) {
        self.layout = layout;
        self.edge_push_accum = 0.0;
        self.return_push_accum = 0.0;
    }

    pub fn set_shortcuts(&mut self, bindings: Option<(Shortcut, Shortcut)>) {
        if self.shortcuts != bindings {
            self.shortcuts = bindings;
            self.switch_tracker.reset();
            self.lock_tracker.reset();
        }
    }

    pub fn set_collision_priority(&mut self, wins: bool) {
        self.wins_collision = wins;
    }

    pub fn set_display_offset(&mut self, offset: f64) {
        self.display_offset = if offset.is_finite() { offset } else { 0.0 };
    }

    /// 本端各显示器的像素矩形与毫米尺寸（不可信尺寸视为未知，F-1067）。
    pub fn set_own_physical(&mut self, monitors: Vec<crate::physical::Monitor>) {
        self.own_physical = crate::physical::sanitized(monitors);
    }

    /// 对端报来的显示器尺寸（ALPN v11 DisplayPhysical，F-1067）。
    pub fn set_peer_physical(&mut self, monitors: Vec<crate::physical::Monitor>) {
        self.peer_physical = Some(crate::physical::sanitized(monitors));
    }

    /// 是否按物理尺寸换算本端发起的穿屏（设置开关，默认开）。
    pub fn set_physical_align(&mut self, on: bool) {
        self.physical_align = on;
    }

    /// 两端沿相邻边的对齐位置（设置滑块；越界或非数值按居中）。
    pub fn set_physical_align_pos(&mut self, align: f64) {
        self.physical_align_pos = crate::physical::normalize_align(align);
    }

    /// 两端几何快照（对端尺寸收到前为 None），供空间排列按比例画与算参考线。
    pub fn layout_snapshot(&self) -> Option<crate::physical::LayoutSnapshot> {
        Some(crate::physical::LayoutSnapshot {
            own: self.own_physical.clone(),
            peer: self.peer_physical.clone()?,
            own_rect: self.own_rect,
            peer_rect: self.peer_rect,
            side: self.layout.peer_position,
        })
    }

    /// 当前穿屏换算方式与原因。
    pub fn crossing_mode(&self) -> crate::physical::CrossingMode {
        use crate::physical::{CrossingMode, edge_inches};
        if !self.physical_align {
            return CrossingMode::Ratio {
                reason: "已在设置中关闭",
            };
        }
        let side = self.layout.peer_position;
        let Some(own_inches) = edge_inches(&self.own_physical, &self.own_rect, side) else {
            return CrossingMode::Ratio {
                reason: "本机尺寸未知",
            };
        };
        let peer_inches = self
            .peer_physical
            .as_deref()
            .and_then(|peer| edge_inches(peer, &self.peer_rect, crate::layout::opposite(side)));
        match peer_inches {
            Some(peer_inches) => CrossingMode::Physical {
                own_inches,
                peer_inches,
            },
            None => CrossingMode::Ratio {
                reason: "对端尺寸未知",
            },
        }
    }

    pub fn local_locked(&self) -> bool {
        self.local_locked
    }

    /// 边缘推挤蓄力进度（Phase 3）：本机贴边继续朝对端方向推挤时返回
    /// `Some((对端方位, 光标绝对坐标, 0.0..=1.0 蓄力比))`，未蓄力返回 `None`。
    pub fn edge_tension(&self) -> Option<(proto::Edge, Point, f32)> {
        if self.state() != ControlState::Local
            || !self.can_initiate
            || self.local_locked
            || self.edge_push_dist <= 0.0
            || self.edge_push_accum <= 2.0
        {
            return None;
        }
        let ratio = (self.edge_push_accum / self.edge_push_dist).clamp(0.0, 1.0) as f32;
        Some((self.layout.peer_position, self.local_pos, ratio))
    }

    /// 临时锁定立即退出控制关系，同时通知对端释放。解锁后需重新推挤。
    pub fn set_local_lock(&mut self, locked: bool) -> EngineOut {
        self.local_locked = locked;
        self.auto_lock = false;
        self.edge_push_accum = 0.0;
        self.return_push_accum = 0.0;
        if locked {
            self.return_local()
        } else {
            EngineOut::default()
        }
    }

    /// F-1086：自动锁定（前台全屏 / 指定应用）。只拦本机主动穿出，不改变当前控制关系，
    /// 也不拒绝另一台推进来——那边的人推过来就是想用这台。手动锁定仍走 `set_local_lock`。
    pub fn set_auto_lock(&mut self, locked: bool) -> EngineOut {
        if locked {
            if !self.local_locked {
                self.local_locked = true;
                self.auto_lock = true;
                self.edge_push_accum = 0.0;
            }
        } else if self.auto_lock {
            self.local_locked = false;
            self.auto_lock = false;
        }
        EngineOut::default()
    }

    /// 锁着，而且是自动锁上的：原因消失就会解开。
    pub fn auto_locked(&self) -> bool {
        self.auto_lock
    }

    /// F-1097：手机此刻连没连着这台，也就是主屏旁边多没多出一块手机屏。
    pub fn set_phone_here(&mut self, here: bool) {
        self.phone_here = here;
    }

    /// F-1097：手机连进来时锁在本机。正在控制对端就先收回来，否则手机上的操作会发到对端；之后同
    /// 自动锁定：只拦本机穿出，对端照样能进来，正被对端控制时也不打断。解除用
    /// `set_auto_lock(false)`；用户自己锁上的不受影响。
    pub fn lock_for_phone(&mut self) -> EngineOut {
        let out = if self.state() == ControlState::Remote {
            self.return_local()
        } else {
            EngineOut::default()
        };
        self.set_auto_lock(true);
        out
    }

    fn return_local(&mut self) -> EngineOut {
        let mut out = EngineOut::default();
        let acts = match self.state() {
            ControlState::Remote => self.machine.on_event(ControlEvent::ExitRemote),
            ControlState::Controlled => {
                let acts = self.machine.on_event(ControlEvent::PeerLeave);
                out.to_peer.push(signal_to_msg(Signal::ReleaseAll));
                out.to_peer.push(signal_to_msg(Signal::LeaveScreen));
                acts
            }
            ControlState::Local => Vec::new(),
        };
        self.apply_actions(acts, &mut out, None);
        self.shadow = None;
        out
    }

    /// 快捷键与边缘使用同一控制权事务。
    pub fn toggle_control(&mut self) -> EngineOut {
        if self.state() != ControlState::Local {
            return self.return_local();
        }
        let mut out = EngineOut::default();
        if self.local_locked || !self.can_initiate {
            return out;
        }
        self.exit_pos = clamp_to_rect(&self.own_rect, self.local_pos);
        let acts = self.machine.on_event(ControlEvent::EnterRemote {
            edge: opposite(self.layout.peer_position),
            ratio: 0.5,
        });
        self.apply_actions(acts, &mut out, None);
        // 本机已按下快捷键前缀；远端开始新一轮输入前先清理，防止残留修饰键。
        out.inject.push(Inject::ReleaseAll);
        out
    }

    /// 设置边缘"刻意触发"推挤阈值（像素，T-511）。`<= 0` 表示贴边即穿越（关闭推挤）。
    /// 改阈值时清零当前蓄力，避免旧累计跨阈值瞬间穿越。
    pub fn set_edge_push(&mut self, px: f64) {
        self.edge_push_dist = px.max(0.0);
        self.edge_push_accum = 0.0;
    }

    /// 设置交还控制权"刻意触发"推挤阈值（像素，T-515）。`<= 0` 表示贴边即交还（关闭）。
    /// 仅在本端作为控制方（REMOTE 态）时生效：影子回到返回边后须推够此距离才交还。
    pub fn set_return_push(&mut self, px: f64) {
        self.return_push_dist = px.max(0.0);
        self.return_push_accum = 0.0;
    }

    /// 把控制机产出的 Action 翻译成 EngineOut（处理影子初始化与信号→消息）。
    fn apply_actions(&mut self, acts: Vec<Action>, out: &mut EngineOut, entry: Option<Point>) {
        for a in acts {
            match a {
                Action::InitShadow { edge, ratio } => {
                    self.scroll_scaler.reset();
                    let e = entry.unwrap_or_else(|| {
                        entry_point_off_corners(&self.peer_rect, edge, ratio, self.cfg.corner_dead)
                    });
                    self.shadow = Some(if self.datagram_motion {
                        ShadowCursor::reset_continuing(e, self.peer_rect, self.motion_seq)
                    } else {
                        ShadowCursor::reset(e, self.peer_rect)
                    });
                    // 新一次 REMOTE：返回检测复位，须等影子离开返回带后才激活（问题 A 迟滞）
                    self.remote_armed = false;
                }
                Action::Send(sig) => out.to_peer.push(signal_to_msg(sig)),
                Action::LocalReleaseAll => out.inject.push(Inject::ReleaseAll),
                Action::ShowCursorAtEntry { edge, ratio } => {
                    let p =
                        entry_point_off_corners(&self.own_rect, edge, ratio, self.cfg.corner_dead);
                    out.actions.push(a);
                    out.inject.push(Inject::WarpTo { x: p.x, y: p.y });
                }
                Action::WarpCursorReturn => {
                    self.scroll_scaler.reset();
                    // 交还控制权回本机：把光标还原到离开处（grab 已先解除，不会再被拉回中心）。
                    out.actions.push(a);
                    out.inject.push(Inject::WarpTo {
                        x: self.exit_pos.x,
                        y: self.exit_pos.y,
                    });
                }
                other => out.actions.push(other),
            }
        }
    }

    /// 处理本机捕获的输入事件。
    ///
    /// 注：曾有「连按 3 次裸 Esc 强制夺回控制」的逃生热键（开发期安全网），因严重
    /// 干扰正常 Esc 使用已按用户要求移除（T-614）。失控兜底仍有：断连安全回退
    /// （FR-605）与托盘「暂停互控」。
    pub fn feed_local(&mut self, ev: InputEvent) -> EngineOut {
        if let (InputEvent::Key { key, down }, Some((switch, lock))) = (ev, self.shortcuts) {
            let switching = self.switch_tracker.update(key.0, down, switch);
            let locking = self.lock_tracker.update(key.0, down, lock);
            if switching || locking {
                if let Some(consumed) = self.consumed_shortcut_keys.get_mut(key.0 as usize) {
                    *consumed = true;
                }
                let was_local = self.state() == ControlState::Local;
                let mut out = if locking {
                    self.set_local_lock(!self.local_locked)
                } else {
                    self.toggle_control()
                };
                if was_local && self.state() == ControlState::Remote {
                    // 快捷键前缀已被本机OS收到，进入grab后其物理up会被拦截；显式释放
                    // 实际按下的左右修饰键及末键，不能仅依赖“曾注入”按键tracker。
                    out.inject.extend(
                        self.switch_tracker
                            .pressed_modifiers()
                            .map(|hid| Inject::Key { hid, down: false }),
                    );
                    out.inject.push(Inject::Key {
                        hid: key.0,
                        down: false,
                    });
                }
                return out;
            }
            if let Some(consumed) = self.consumed_shortcut_keys.get_mut(key.0 as usize)
                && *consumed
            {
                if !down {
                    *consumed = false;
                }
                return EngineOut::default();
            }
        }
        let mut out = EngineOut::default();
        match self.machine.state() {
            ControlState::Local => self.local_input(ev, &mut out),
            ControlState::Remote => self.remote_input(ev, &mut out),
            // 被控时本机物理输入不转发；但用户持续移动本机鼠标说明人就在这台电脑前，
            // 收回控制权并通知对端退出（F-1077：对端误穿过来后，本机鼠标不会一直失灵）。
            ControlState::Controlled => {
                if let InputEvent::MouseMove { dx, dy, .. } = ev {
                    let net = &mut self.controlled_local_net;
                    net.0 += dx;
                    net.1 += dy;
                    let dist = net.0.hypot(net.1);
                    if dist >= CONTROLLED_TAKEBACK_PX {
                        tracing::info!(
                            target: "mouseshare::engine",
                            net_px = dist,
                            "被控时本机鼠标持续移动 → 收回控制权并通知对端退出"
                        );
                        return self.return_local();
                    }
                }
            }
        }
        out
    }

    fn local_input(&mut self, ev: InputEvent, out: &mut EngineOut) {
        if let InputEvent::MouseMove { dx, dy, ax, ay } = ev {
            // LOCAL 用绝对光标位置判边缘（比累积位移可靠）
            self.local_pos = clamp_to_rect(&self.own_rect, Point { x: ax, y: ay });
            self.remote_moves = 0;
            // 从属端：不主动发起控制对端（单向主从）；锁定时同样不穿屏。
            // F-1080：此时用户仍朝边缘推够距离，记下原因，让界面说明为什么穿不过去。
            let blocked = if self.local_locked {
                Some(BlockedCrossing::Locked)
            } else if !self.can_initiate {
                Some(BlockedCrossing::ReceiveOnly)
            } else {
                None
            };
            if let Some(reason) = blocked {
                // F-1097：光标在手机屏上时，`local_pos` 被收到主屏边上，看着就像顶着边往外推。
                // 在那块屏里移动不算，否则手机上每滑几下就提示一次「穿不过去」。
                if !(self.phone_here && beyond(&self.own_rect, ax, ay)) {
                    self.track_blocked_push(reason, dx, dy);
                }
                return;
            }
            // F-1086：刚被对端退回，往回移一点之前不重新蓄力。
            if self.entry_rearm {
                if push_toward(self.layout.peer_position, -dx, -dy) > AWAY_RESET_PX {
                    self.entry_rearm = false;
                } else {
                    self.edge_push_accum = 0.0;
                    return;
                }
            }
            let Some(mut info) = detect_exit(
                &self.own_rect,
                self.local_pos,
                self.layout,
                self.cfg.threshold,
                self.cfg.corner_dead,
            ) else {
                // 离开边缘带：清零蓄力，下次须重新推挤（T-511）
                self.edge_push_accum = 0.0;
                self.track_side_probe(dx, dy);
                return;
            };
            // F-1077：贴边时背离边缘的移动（抖动、漂移）清零蓄力，只有连续朝边推才算刻意穿越。
            if push_toward(self.layout.peer_position, -dx, -dy) > AWAY_RESET_PX {
                self.edge_push_accum = 0.0;
            }
            // F-1067：两端尺寸都已知且开关开着时按毫米换算；否则保持原比例 / 像素偏移逻辑。
            let physical = if self.physical_align {
                self.peer_physical.as_deref().and_then(|peer| {
                    crate::physical::physical_entry_ratio(
                        &self.own_physical,
                        peer,
                        &self.own_rect,
                        &self.peer_rect,
                        self.local_pos,
                        self.layout.peer_position,
                        self.display_offset,
                        self.physical_align_pos,
                    )
                })
            } else {
                None
            };
            if let Some(ratio) = physical {
                info.ratio = ratio;
            } else if self.display_offset != 0.0 {
                let Some(ratio) = crate::layout::offset_entry_ratio(
                    &self.own_rect,
                    &self.peer_rect,
                    self.local_pos,
                    self.layout.peer_position,
                    self.display_offset,
                ) else {
                    self.edge_push_accum = 0.0;
                    return;
                };
                info.ratio = ratio;
            }
            // 边缘"刻意触发"（T-511，FR-205/207）：贴边后须继续朝该边累计推够
            // `edge_push_dist` 像素才穿越，避免一碰边就穿越（够不着菜单栏/任务栏）。
            // 阈值 <= 0 时退化为「贴边即穿越」（旧行为）。
            if self.edge_push_dist > 0.0 {
                self.edge_push_accum += push_toward(self.layout.peer_position, dx, dy);
                if self.edge_push_accum < self.edge_push_dist {
                    return; // 蓄力未满，光标停在边缘（可正常点菜单栏/任务栏）
                }
                self.edge_push_accum = 0.0; // 穿越，清零蓄力
            }
            let entry = entry_point_off_corners(
                &self.peer_rect,
                info.entry_edge,
                info.ratio,
                self.cfg.corner_dead,
            );
            // 记下离开点供交还时还原（朝屏内回缩，避免贴边/立即再次穿越）。
            self.exit_pos = inset_from_edge(
                &self.own_rect,
                self.local_pos,
                self.layout.peer_position,
                RETURN_INSET,
            );
            tracing::info!(
                target: "mouseshare::engine",
                edge = ?info.entry_edge,
                ratio = info.ratio,
                pos_x = self.local_pos.x,
                pos_y = self.local_pos.y,
                push = self.edge_push_dist,
                "本机光标命中边缘并完成推挤 → 进入 REMOTE 控制对端"
            );
            let acts = self.machine.on_event(ControlEvent::EnterRemote {
                edge: info.entry_edge,
                ratio: info.ratio,
            });
            self.apply_actions(acts, out, Some(entry));
        }
        // LOCAL 态键盘/按键由本机 OS 处理，不转发
    }

    fn remote_input(&mut self, ev: InputEvent, out: &mut EngineOut) {
        let Some(shadow) = self.shadow.as_mut() else {
            return;
        };
        match ev {
            InputEvent::MouseMove { dx, dy, .. } => {
                self.remote_moves = self.remote_moves.saturating_add(1);
                // 按两端逻辑像素换算，跨屏后光标速度与本机一致；交还推挤仍按本机单位累计。
                let f = shadow.apply_delta(dx * self.motion_scale, dy * self.motion_scale);
                self.motion_seq = f.seq;
                let sp = shadow.pos();
                out.to_peer.push(Msg::from(proto::MouseMove {
                    seq: f.seq,
                    x: f.x,
                    y: f.y,
                }));
                // 影子是否回到「朝向本机的返回边」触发带（peer_rect 上反向布局判定）
                let reversed = Layout {
                    peer_position: opposite(self.layout.peer_position),
                };
                let returning =
                    detect_exit(&self.peer_rect, sp, reversed, self.cfg.threshold, 0.0).is_some();
                // 迟滞（问题 A）：入口点贴在返回边（离边 1px），若进入即检测会被瞬间
                // 弹回。故先要求影子离开返回带（armed=true），之后再进返回带才交还。
                if !self.remote_armed {
                    if !returning {
                        self.remote_armed = true;
                    }
                } else if returning {
                    // 交还"刻意触发"（T-515，与 T-511 镜像）：贴住返回边后，须继续朝该边累计
                    // 推够 `return_push_dist` 才交还，免得贴对端那条边就瞬间弹回（够不着对端
                    // 菜单栏/任务栏）。阈值 <= 0 时退化为「贴边即交还」（旧行为）。
                    if self.return_push_dist > 0.0 {
                        let return_edge = opposite(self.layout.peer_position);
                        self.return_push_accum += push_toward(return_edge, dx, dy);
                        if self.return_push_accum < self.return_push_dist {
                            return; // 蓄力未满，仍留在 REMOTE（光标停在对端返回边）
                        }
                        self.return_push_accum = 0.0; // 交还，清零蓄力
                    }
                    tracing::info!(
                        target: "mouseshare::engine",
                        shadow_x = sp.x,
                        shadow_y = sp.y,
                        push = self.return_push_dist,
                        "影子返回自身屏幕边缘并完成推挤 → 退出 REMOTE 交还控制权"
                    );
                    let acts = self.machine.on_event(ControlEvent::ExitRemote);
                    self.apply_actions(acts, out, None);
                    self.shadow = None;
                } else {
                    // 离开返回带：清零交还蓄力，下次须重新推挤（T-515）
                    self.return_push_accum = 0.0;
                }
            }
            InputEvent::Key { key, down } => {
                let s = shadow.pos();
                out.to_peer.push(Msg::from(proto::KeyEvent {
                    hid: key.0,
                    down,
                    shadow: (s.x as f32, s.y as f32),
                }));
            }
            InputEvent::Button { btn, down } => {
                let s = shadow.pos();
                out.to_peer.push(Msg::from(proto::MouseButton {
                    btn: button_code(btn),
                    down,
                    shadow: (s.x as f32, s.y as f32),
                }));
            }
            InputEvent::Scroll { dx, dy, precise } => {
                // 倍率只决定纵向滚动量，反转只决定最终符号；横向始终原样发送。
                let scaled_dy = self.scroll_scaler.scale_vertical(dy, precise);
                let dy = if self.invert_scroll {
                    -scaled_dy
                } else {
                    scaled_dy
                };
                if dx == 0.0 && dy == 0.0 {
                    return;
                }
                out.to_peer.push(Msg::from(proto::Scroll {
                    dx: dx as f32,
                    dy: dy as f32,
                    precise,
                }));
            }
        }
    }

    /// F-1085：打开 / 关闭方位学习（只在首次使用、用户还没点过「知道了」时打开）。
    pub fn set_side_learning(&mut self, on: bool) {
        self.side_learning = on;
        self.side_probe = None;
    }

    /// F-1085：取走方位建议（用户朝哪条非对端方位的边持续推了）。
    pub fn take_side_hint(&mut self) -> Option<proto::Edge> {
        self.side_hint.take()
    }

    fn track_side_probe(&mut self, dx: f64, dy: f64) {
        if !self.side_learning {
            return;
        }
        let at = [
            proto::Edge::Left,
            proto::Edge::Right,
            proto::Edge::Top,
            proto::Edge::Bottom,
        ]
        .into_iter()
        .filter(|&e| e != self.layout.peer_position)
        .find(|&e| {
            detect_exit(
                &self.own_rect,
                self.local_pos,
                Layout { peer_position: e },
                self.cfg.threshold,
                self.cfg.corner_dead,
            )
            .is_some()
        });
        let Some(edge) = at else {
            self.side_probe = None;
            return;
        };
        let mut accum = match self.side_probe {
            Some((e, a)) if e == edge => a,
            _ => 0.0,
        };
        if push_toward(edge, -dx, -dy) > AWAY_RESET_PX {
            accum = 0.0;
        }
        accum += push_toward(edge, dx, dy);
        if accum >= SIDE_HINT_PX {
            self.side_hint = Some(edge);
            self.side_probe = None;
        } else {
            self.side_probe = Some((edge, accum));
        }
    }

    /// F-1080：取走最近一次「推够了却被拦下」的原因（每次推够只报一次）。
    pub fn take_blocked_crossing(&mut self) -> Option<BlockedCrossing> {
        self.blocked.take()
    }

    fn track_blocked_push(&mut self, reason: BlockedCrossing, dx: f64, dy: f64) {
        if detect_exit(
            &self.own_rect,
            self.local_pos,
            self.layout,
            self.cfg.threshold,
            self.cfg.corner_dead,
        )
        .is_none()
            || push_toward(self.layout.peer_position, -dx, -dy) > AWAY_RESET_PX
        {
            self.blocked_push_accum = 0.0;
            self.blocked_reported = false;
            return;
        }
        if self.blocked_reported {
            return;
        }
        self.blocked_push_accum += push_toward(self.layout.peer_position, dx, dy);
        let need = if self.edge_push_dist > 0.0 {
            self.edge_push_dist
        } else {
            BLOCKED_PUSH_PX
        };
        if self.blocked_push_accum >= need {
            self.blocked_push_accum = 0.0;
            self.blocked_reported = true;
            self.blocked = Some(reason);
        }
    }

    fn reset_push_state(&mut self) {
        self.edge_push_accum = 0.0;
        self.return_push_accum = 0.0;
        self.controlled_local_net = (0.0, 0.0);
    }

    /// 处理收到的对端消息。
    pub fn feed_peer(&mut self, msg: Msg) -> EngineOut {
        let mut out = EngineOut::default();
        match msg {
            Msg::EnterScreen(e) => {
                if self.local_locked && !self.auto_lock {
                    out.to_peer.push(signal_to_msg(Signal::ReleaseAll));
                    out.to_peer.push(signal_to_msg(Signal::LeaveScreen));
                    return out;
                }
                if self.state() == ControlState::Remote {
                    if self.wins_collision {
                        return out;
                    }
                    let acts = self.machine.on_event(ControlEvent::Disconnect);
                    self.apply_actions(acts, &mut out, None);
                    self.shadow = None;
                }
                tracing::info!(
                    target: "mouseshare::engine",
                    edge = ?e.entry_edge,
                    ratio = e.ratio,
                    "收到对端 EnterScreen → 进入 CONTROLLED 被对端控制"
                );
                self.reset_push_state();
                let acts = self.machine.on_event(ControlEvent::PeerEnter {
                    edge: e.entry_edge,
                    ratio: e.ratio,
                });
                if !self.datagram_motion {
                    self.gate = SeqGate::new();
                }
                self.apply_actions(acts, &mut out, None);
            }
            Msg::LeaveScreen(_) => {
                tracing::info!(
                    target: "mouseshare::engine",
                    state = ?self.machine.state(),
                    "收到对端 LeaveScreen → 退出当前控制关系"
                );
                // F-1086：本机正控制对端却被退回。刚进去就被退回说明对端不让进（已锁定，
                // 或有人正用它的鼠标）：报原因；无论哪种都要先往回移再推，避免贴边反复进出。
                if self.machine.state() == ControlState::Remote {
                    self.entry_rearm = true;
                    if self.remote_moves < REFUSED_ENTRY_MOVES {
                        tracing::info!(
                            target: "mouseshare::engine",
                            moves = self.remote_moves,
                            "刚进入就被另一台退回：它可能已锁定，或有人正用它的鼠标"
                        );
                        self.blocked = Some(BlockedCrossing::PeerRefused);
                    }
                    self.remote_moves = 0;
                }
                // F-1077：交还后光标正停在边缘，残留蓄力不能带过来。
                self.reset_push_state();
                let acts = self.machine.on_event(ControlEvent::PeerLeave);
                self.apply_actions(acts, &mut out, None);
            }
            Msg::MouseMove(m) => {
                if self.machine.state() == ControlState::Controlled && self.gate.accept(m.seq) {
                    out.inject.push(Inject::MoveTo {
                        x: m.x as f64,
                        y: m.y as f64,
                    });
                }
            }
            Msg::KeyEvent(k) => {
                if self.machine.state() == ControlState::Controlled {
                    // 键盘注入不再强制移动光标：每键 MoveTo 会放大坐标误差、打断输入
                    // （组合键），且键盘输入与光标位置无关。修饰键 flags 由注入端维护。
                    out.inject.push(Inject::Key {
                        hid: map_modifier(self.mod_mode, k.hid),
                        down: k.down,
                    });
                }
            }
            Msg::MouseButton(b) => {
                if self.machine.state() == ControlState::Controlled {
                    out.inject.push(Inject::MoveTo {
                        x: b.shadow.0 as f64,
                        y: b.shadow.1 as f64,
                    });
                    out.inject.push(Inject::Button {
                        btn: b.btn,
                        down: b.down,
                    });
                }
            }
            Msg::Scroll(s) => {
                if self.machine.state() == ControlState::Controlled {
                    // 反转已在控制端发送时处理，被控端原样注入
                    out.inject.push(Inject::Scroll {
                        dx: s.dx,
                        dy: s.dy,
                        precise: s.precise,
                    });
                }
            }
            Msg::ReleaseAll(_) => out.inject.push(Inject::ReleaseAll),
            _ => {}
        }
        out
    }

    /// 断连：强制安全回退（FR-605）。
    pub fn on_disconnect(&mut self) -> EngineOut {
        let mut out = EngineOut::default();
        let acts = self.machine.on_event(ControlEvent::Disconnect);
        self.apply_actions(acts, &mut out, None);
        self.shadow = None;
        self.scroll_scaler.reset();
        self.switch_tracker.reset();
        self.lock_tracker.reset();
        self.edge_push_accum = 0.0;
        self.return_push_accum = 0.0;
        self.consumed_shortcut_keys.fill(false);
        out
    }
}

#[derive(Debug)]
struct ScrollScaler {
    factor: f64,
    residual: f64,
    last_direction: i8,
}

impl Default for ScrollScaler {
    fn default() -> Self {
        Self {
            factor: 1.0,
            residual: 0.0,
            last_direction: 0,
        }
    }
}

impl ScrollScaler {
    const EPSILON: f64 = 1e-9;

    fn normalize_factor(value: f64) -> f64 {
        if !value.is_finite() {
            return 1.0;
        }
        ((value * 10.0).round() / 10.0).clamp(1.0, 3.0)
    }

    fn set_factor(&mut self, value: f64) {
        let factor = Self::normalize_factor(value);
        if (factor - self.factor).abs() > Self::EPSILON {
            self.factor = factor;
            self.reset();
        }
    }

    fn reset(&mut self) {
        self.residual = 0.0;
        self.last_direction = 0;
    }

    fn scale_vertical(&mut self, dy: f64, precise: bool) -> f64 {
        // 精密滚动的每帧小数就是有效位移，不能在网络发送前量化为整格。
        // 两种输入设备切换时不继承普通滚轮的倍率余量；最终整数换算由平台端累积。
        if precise {
            self.reset();
            let scaled = dy * self.factor;
            return if scaled.is_finite() { scaled } else { 0.0 };
        }
        if dy == 0.0 {
            return 0.0;
        }
        if !dy.is_finite() {
            self.reset();
            return dy;
        }
        let direction = if dy > 0.0 { 1 } else { -1 };
        if (self.factor - 1.0).abs() <= Self::EPSILON {
            self.residual = 0.0;
            self.last_direction = direction;
            return dy;
        }
        if self.last_direction != 0 && self.last_direction != direction {
            self.residual = 0.0;
        }
        let total = dy * self.factor + self.residual;
        if !total.is_finite() {
            self.reset();
            return dy;
        }
        let whole = if total > 0.0 {
            (total + Self::EPSILON).floor()
        } else {
            (total - Self::EPSILON).ceil()
        };
        self.residual = total - whole;
        if self.residual.abs() <= Self::EPSILON {
            self.residual = 0.0;
        }
        if !self.residual.is_finite() || self.residual.abs() >= 1.0 {
            self.reset();
            return dy;
        }
        self.last_direction = direction;
        whole
    }
}

const MIN_MOTION_SCALE: f64 = 0.25;
const MAX_MOTION_SCALE: f64 = 4.0;

/// 两端坐标比例（`ScreenInfo.scale`：坐标单位/逻辑像素）→ 本机位移换算到对端的倍率。
/// 旧版本恒发 1.0、非法值按 1.0 处理，即保持不换算的旧行为。
pub fn cross_scale(own: f32, peer: f32) -> f64 {
    let sane = |v: f32| {
        if v.is_finite() && (0.5..=8.0).contains(&v) {
            f64::from(v)
        } else {
            1.0
        }
    };
    (sane(peer) / sane(own)).clamp(MIN_MOTION_SCALE, MAX_MOTION_SCALE)
}

fn signal_to_msg(sig: Signal) -> Msg {
    match sig {
        Signal::EnterScreen { edge, ratio } => Msg::from(proto::EnterScreen {
            entry_edge: edge,
            ratio,
        }),
        Signal::LeaveScreen => Msg::from(proto::LeaveScreen {}),
        Signal::ReleaseAll => Msg::from(proto::ReleaseAll {}),
    }
}

fn button_code(btn: Button) -> u8 {
    match btn {
        Button::Left => 0,
        Button::Right => 1,
        Button::Middle => 2,
        Button::X1 => 3,
        Button::X2 => 4,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]
    use super::*;
    use ms_platform::HidKey;
    use ms_proto::Edge;

    fn rect(w: f64, h: f64) -> Rect {
        Rect {
            x: 0.0,
            y: 0.0,
            w,
            h,
        }
    }

    // ── F-1067 按物理尺寸穿屏 ──
    // 本端 13.6″（1470×956 点，303×197mm），对端 27″（2560×1440，597×336mm）在右。

    fn physical_pair() -> Engine {
        let mut engine = Engine::new(
            rect(1470.0, 956.0),
            rect(2560.0, 1440.0),
            Layout {
                peer_position: Edge::Right,
            },
            EdgeConfig {
                threshold: 2.0,
                corner_dead: 10.0,
            },
        );
        engine.set_own_physical(vec![crate::physical::Monitor {
            rect: rect(1470.0, 956.0),
            width_mm: 303.0,
            height_mm: 197.0,
        }]);
        engine
    }

    fn peer_27() -> Vec<crate::physical::Monitor> {
        vec![crate::physical::Monitor {
            rect: rect(2560.0, 1440.0),
            width_mm: 597.0,
            height_mm: 336.0,
        }]
    }

    fn cross_at(engine: &mut Engine, y: f64) -> f32 {
        let out = engine.feed_local(InputEvent::MouseMove {
            dx: 600.0,
            dy: 0.0,
            ax: 1469.0,
            ay: y,
        });
        match out
            .to_peer
            .iter()
            .find(|m| matches!(m, Msg::EnterScreen(_)))
        {
            Some(Msg::EnterScreen(e)) => e.ratio,
            _ => panic!("应发 EnterScreen"),
        }
    }

    #[test]
    fn 物理换算开启时入口比例按毫米() {
        let mut engine = physical_pair();
        engine.set_peer_physical(peer_27());
        let ratio = cross_at(&mut engine, 20.0);
        let expected = (20.0 * 197.0 / 956.0 + 69.5) / 336.0;
        assert!((f64::from(ratio) - expected).abs() < 1e-4, "{ratio}");
        assert!(matches!(
            engine.crossing_mode(),
            crate::physical::CrossingMode::Physical { .. }
        ));
    }

    #[test]
    fn 关闭开关或缺对端信息时按比例() {
        let mut off = physical_pair();
        off.set_peer_physical(peer_27());
        off.set_physical_align(false);
        let ratio = cross_at(&mut off, 20.0);
        assert!((f64::from(ratio) - 20.0 / 956.0).abs() < 1e-4, "{ratio}");
        assert_eq!(
            off.crossing_mode(),
            crate::physical::CrossingMode::Ratio {
                reason: "已在设置中关闭"
            }
        );
        let mut unknown = physical_pair();
        unknown.set_peer_physical(vec![crate::physical::Monitor {
            rect: rect(2560.0, 1440.0),
            width_mm: 597.0,
            height_mm: 597.0, // 与像素宽高比不符 → 视为未知
        }]);
        let ratio = cross_at(&mut unknown, 20.0);
        assert!((f64::from(ratio) - 20.0 / 956.0).abs() < 1e-4, "{ratio}");
    }

    #[test]
    fn 对齐位置滑块生效() {
        let mut engine = physical_pair();
        engine.set_peer_physical(peer_27());
        engine.set_physical_align_pos(1.0); // 底边对齐：本端顶在对端 139mm 处
        let ratio = cross_at(&mut engine, 20.0);
        let expected = (20.0 * 197.0 / 956.0 + 139.0) / 336.0;
        assert!((f64::from(ratio) - expected).abs() < 1e-4, "{ratio}");
    }

    #[test]
    fn 新会话未收到物理信息前按比例() {
        let mut engine = physical_pair();
        assert_eq!(
            engine.crossing_mode(),
            crate::physical::CrossingMode::Ratio {
                reason: "对端尺寸未知"
            }
        );
        let ratio = cross_at(&mut engine, 20.0);
        assert!((f64::from(ratio) - 20.0 / 956.0).abs() < 1e-4, "{ratio}");
    }

    /// A 在右、B 在左：A 把鼠标推到右边缘 → 进入 REMOTE、发 EnterScreen；
    /// B 收到后进入 Controlled；A 继续移动/按键 → B 产出对应注入命令。
    #[test]
    fn 端到端边缘切换与注入() {
        // A 的对端(B)在右；B 的对端(A)在左
        let mut a = Engine::new(
            rect(1000.0, 1000.0),
            rect(1000.0, 1000.0),
            Layout {
                peer_position: Edge::Right,
            },
            EdgeConfig {
                threshold: 2.0,
                corner_dead: 10.0,
            },
        );
        let mut b = Engine::new(
            rect(1000.0, 1000.0),
            rect(1000.0, 1000.0),
            Layout {
                peer_position: Edge::Left,
            },
            EdgeConfig {
                threshold: 2.0,
                corner_dead: 10.0,
            },
        );

        // A 把光标移到右边缘（绝对坐标 999,500）
        let out = a.feed_local(InputEvent::MouseMove {
            dx: 600.0,
            dy: 0.0,
            ax: 999.0,
            ay: 500.0,
        });
        assert_eq!(a.state(), ControlState::Remote, "A 应进入 REMOTE");
        // 应发出 EnterScreen
        let enter = out
            .to_peer
            .iter()
            .find(|m| matches!(m, Msg::EnterScreen(_)))
            .expect("应发 EnterScreen");

        // B 收到 EnterScreen
        let bout = b.feed_peer(enter.clone());
        assert_eq!(b.state(), ControlState::Controlled, "B 应被控");
        assert!(
            bout.inject
                .iter()
                .any(|i| matches!(i, Inject::WarpTo { .. })),
            "B 应把光标移到入口"
        );

        // A 向对端屏幕内侧移动（向右，离开返回边）→ 发 MouseMove → B 注入 MoveTo
        // REMOTE 用 dx/dy 累积影子（ax/ay 被忽略）
        let out = a.feed_local(InputEvent::MouseMove {
            dx: 100.0,
            dy: 50.0,
            ax: 0.0,
            ay: 0.0,
        });
        assert_eq!(a.state(), ControlState::Remote, "向内移动应仍在 REMOTE");
        let mv = out
            .to_peer
            .iter()
            .find(|m| matches!(m, Msg::MouseMove(_)))
            .expect("应发 MouseMove")
            .clone();
        let bout = b.feed_peer(mv);
        assert!(matches!(bout.inject.as_slice(), [Inject::MoveTo { .. }]));

        // A 按下 A 键 → B 仅注入 Key（不再前置 MoveTo：键盘输入与光标位置无关）
        let out = a.feed_local(InputEvent::Key {
            key: HidKey(0x04),
            down: true,
        });
        let key = out
            .to_peer
            .iter()
            .find(|m| matches!(m, Msg::KeyEvent(_)))
            .expect("应发 KeyEvent")
            .clone();
        let bout = b.feed_peer(key);
        assert!(
            matches!(
                bout.inject.as_slice(),
                [Inject::Key {
                    hid: 0x04,
                    down: true
                }]
            ),
            "被控端按键注入不再前置 MoveTo，实得 {:?}",
            bout.inject
        );
    }

    /// 交还控制权回本机时，光标应还原到「离开点」（朝屏内回缩 RETURN_INSET），
    /// 而不是停在 grab 期间被拉去的屏幕中心。复现「穿越后光标回到屏幕中心」缺陷。
    #[test]
    fn 交还时光标还原到离开点而非中心() {
        // 对端在下方（Mac 在 Windows 下面）：本机从底边离开。
        let mut a = Engine::new(
            rect(1000.0, 1000.0),
            rect(1000.0, 1000.0),
            Layout {
                peer_position: Edge::Bottom,
            },
            EdgeConfig {
                threshold: 2.0,
                corner_dead: 10.0,
            },
        );

        // 在底边横向 30% 处（300,999）穿越 → 进入 REMOTE。
        a.feed_local(InputEvent::MouseMove {
            dx: 0.0,
            dy: 600.0,
            ax: 300.0,
            ay: 999.0,
        });
        assert_eq!(a.state(), ControlState::Remote, "应进入 REMOTE");

        // 对端发 LeaveScreen 交还 → 退出 REMOTE，应注入显式还原 WarpTo。
        let out = a.feed_peer(Msg::from(proto::LeaveScreen {}));
        assert_eq!(a.state(), ControlState::Local, "交还后应回 LOCAL");
        let mv = out
            .inject
            .iter()
            .find_map(|i| match i {
                Inject::WarpTo { x, y } => Some((*x, *y)),
                _ => None,
            })
            .expect("交还应注入还原光标的 WarpTo");
        // 离开点 (300,999) 从底边朝屏内回缩 RETURN_INSET(20) → (300, 979)，绝非屏幕中心 (500,500)。
        assert!(
            (mv.0 - 300.0).abs() < f64::EPSILON,
            "X 应保持离开位置，实得 {}",
            mv.0
        );
        assert!(
            (mv.1 - (999.0 - RETURN_INSET)).abs() < f64::EPSILON,
            "Y 应为离开点朝屏内回缩 RETURN_INSET，实得 {}",
            mv.1
        );
    }

    /// 边缘推挤（T-511）：开启 40px 推挤后，贴边但累计推进不够阈值不穿越，推够才穿越。
    #[test]
    fn 边缘推挤_未推够不穿越推够才穿越() {
        let mut a = Engine::new(
            rect(1000.0, 1000.0),
            rect(1000.0, 1000.0),
            Layout {
                peer_position: Edge::Right,
            },
            EdgeConfig {
                threshold: 2.0,
                corner_dead: 10.0,
            },
        );
        a.set_edge_push(40.0);

        // 贴到右边缘，本次朝边推进 10px（累计 10 < 40）→ 不穿越
        let out = a.feed_local(InputEvent::MouseMove {
            dx: 10.0,
            dy: 0.0,
            ax: 999.0,
            ay: 500.0,
        });
        assert_eq!(a.state(), ControlState::Local, "推挤未够应仍在 LOCAL");
        assert!(out.to_peer.is_empty(), "未穿越不应发 EnterScreen");

        // 继续朝右推 20px（累计 30 < 40）→ 仍不穿越
        a.feed_local(InputEvent::MouseMove {
            dx: 20.0,
            dy: 0.0,
            ax: 999.0,
            ay: 500.0,
        });
        assert_eq!(a.state(), ControlState::Local);

        // 再推 15px（累计 45 >= 40）→ 穿越
        let out = a.feed_local(InputEvent::MouseMove {
            dx: 15.0,
            dy: 0.0,
            ax: 999.0,
            ay: 500.0,
        });
        assert_eq!(a.state(), ControlState::Remote, "累计推够阈值应穿越");
        assert!(
            out.to_peer.iter().any(|m| matches!(m, Msg::EnterScreen(_))),
            "穿越应发 EnterScreen"
        );
    }

    /// 边缘推挤（T-511）：贴边推一半后离开边缘带，蓄力应清零，重新贴边须从头推。
    #[test]
    fn 边缘推挤_离开边缘带清零蓄力() {
        let mut a = Engine::new(
            rect(1000.0, 1000.0),
            rect(1000.0, 1000.0),
            Layout {
                peer_position: Edge::Right,
            },
            EdgeConfig {
                threshold: 2.0,
                corner_dead: 10.0,
            },
        );
        a.set_edge_push(40.0);

        // 贴边推 30px（不够）
        a.feed_local(InputEvent::MouseMove {
            dx: 30.0,
            dy: 0.0,
            ax: 999.0,
            ay: 500.0,
        });
        assert_eq!(a.state(), ControlState::Local);
        // 离开边缘带（回屏幕中间）→ 蓄力清零
        a.feed_local(InputEvent::MouseMove {
            dx: -499.0,
            dy: 0.0,
            ax: 500.0,
            ay: 500.0,
        });
        // 再回边缘只推 30px（若没清零 30+30=60 会误穿）→ 应仍不穿越
        a.feed_local(InputEvent::MouseMove {
            dx: 30.0,
            dy: 0.0,
            ax: 999.0,
            ay: 500.0,
        });
        assert_eq!(
            a.state(),
            ControlState::Local,
            "离开边缘带应清零蓄力，须重新推满阈值"
        );
    }

    /// 边缘推挤（T-511）：贴边但鼠标沿/背离边缘移动（朝边分量为 0）不累积，永不误穿。
    #[test]
    fn 边缘推挤_背离方向不蓄力() {
        let mut a = Engine::new(
            rect(1000.0, 1000.0),
            rect(1000.0, 1000.0),
            Layout {
                peer_position: Edge::Right,
            },
            EdgeConfig {
                threshold: 2.0,
                corner_dead: 10.0,
            },
        );
        a.set_edge_push(40.0);
        // 贴右边缘但鼠标朝左/纵向移动（dx<=0）→ push_toward=0，多次也不穿越
        for _ in 0..20 {
            a.feed_local(InputEvent::MouseMove {
                dx: -5.0,
                dy: 3.0,
                ax: 999.0,
                ay: 500.0,
            });
        }
        assert_eq!(
            a.state(),
            ControlState::Local,
            "背离边缘方向不应累积致误穿越"
        );
    }

    fn push_engine() -> Engine {
        let mut a = Engine::new(
            rect(1000.0, 1000.0),
            rect(1000.0, 1000.0),
            Layout {
                peer_position: Edge::Right,
            },
            EdgeConfig {
                threshold: 2.0,
                corner_dead: 10.0,
            },
        );
        a.set_edge_push(40.0);
        a
    }

    fn at_edge(a: &mut Engine, dx: f64) -> EngineOut {
        a.feed_local(InputEvent::MouseMove {
            dx,
            dy: 0.0,
            ax: 999.0,
            ay: 500.0,
        })
    }

    /// F-1077：光标停在边缘时鼠标的细微来回抖动（如桌面震动、触控板/妙控鼠标漂移），
    /// 朝边的分量曾被无限累加，几秒到几十秒后「自己」穿屏。背离边缘的移动应清零蓄力。
    #[test]
    fn 边缘推挤_贴边来回抖动不会累积误穿() {
        let mut a = push_engine();
        for i in 0..40 {
            at_edge(&mut a, 3.0);
            at_edge(&mut a, -3.0);
            assert_eq!(
                a.state(),
                ControlState::Local,
                "第 {i} 次来回抖动后不应穿越"
            );
        }
        // 抖动之后一次刻意推挤仍能穿越
        at_edge(&mut a, 25.0);
        at_edge(&mut a, 25.0);
        assert_eq!(a.state(), ControlState::Remote, "刻意推挤仍应穿越");
    }

    /// F-1077：被对端控制前残留的蓄力不能带到交还之后（交还后光标正停在边缘，
    /// 残留蓄力加一点点移动就会立刻反穿回去）。
    #[test]
    fn 边缘推挤_被控结束后蓄力从零开始() {
        let mut a = push_engine();
        at_edge(&mut a, 30.0);
        assert_eq!(a.state(), ControlState::Local);
        a.feed_peer(Msg::EnterScreen(proto::EnterScreen {
            entry_edge: Edge::Right,
            ratio: 0.5,
        }));
        assert_eq!(a.state(), ControlState::Controlled);
        a.feed_peer(Msg::LeaveScreen(proto::LeaveScreen {}));
        assert_eq!(a.state(), ControlState::Local);
        at_edge(&mut a, 15.0);
        assert_eq!(
            a.state(),
            ControlState::Local,
            "被控前的残留蓄力不应让交还后的小移动直接穿越"
        );
    }

    /// F-1077：被控时用户动了本机的物理鼠标，说明人就在这台电脑前：
    /// 应收回控制权并通知对端退出控制，而不是一直忽略本机鼠标。
    #[test]
    fn 被控时本机鼠标持续移动_收回控制权并通知对端() {
        let mut a = push_engine();
        a.feed_peer(Msg::EnterScreen(proto::EnterScreen {
            entry_edge: Edge::Right,
            ratio: 0.5,
        }));
        // 少量移动（低于阈值）不收回
        let out = a.feed_local(InputEvent::MouseMove {
            dx: 3.0,
            dy: 2.0,
            ax: 500.0,
            ay: 500.0,
        });
        assert_eq!(a.state(), ControlState::Controlled, "细微移动不应收回");
        assert!(out.to_peer.is_empty());
        let mut sent = Vec::new();
        for _ in 0..20 {
            let out = a.feed_local(InputEvent::MouseMove {
                dx: -6.0,
                dy: 4.0,
                ax: 500.0,
                ay: 500.0,
            });
            sent.extend(out.to_peer);
        }
        assert_eq!(
            a.state(),
            ControlState::Local,
            "持续移动本机鼠标应收回控制权"
        );
        assert!(sent.iter().any(|m| matches!(m, Msg::ReleaseAll(_))));
        assert!(sent.iter().any(|m| matches!(m, Msg::LeaveScreen(_))));
    }

    /// F-1080：锁定或「仅接收」时用户仍朝边缘推够距离，引擎要报出「被拦下」及原因，
    /// 界面据此在胶囊上说明为什么穿不过去；没推够、只是贴边或抖动不报。
    #[test]
    fn 穿屏被拦下_推够才报原因且只报一次() {
        let mut a = push_engine();
        a.set_local_lock(true);
        at_edge(&mut a, 20.0);
        assert_eq!(a.take_blocked_crossing(), None, "没推够不报");
        at_edge(&mut a, 25.0);
        assert_eq!(a.state(), ControlState::Local);
        assert_eq!(a.take_blocked_crossing(), Some(BlockedCrossing::Locked));
        assert_eq!(a.take_blocked_crossing(), None, "取走后不重复报");
        at_edge(&mut a, 50.0);
        at_edge(&mut a, 50.0);
        assert_eq!(
            a.take_blocked_crossing(),
            None,
            "同一次贴边继续推不重复报（F-1086：原先每推 40 像素报一次，日志刷屏）"
        );
        for _ in 0..10 {
            at_edge(&mut a, 3.0);
            at_edge(&mut a, -3.0);
        }
        assert_eq!(a.take_blocked_crossing(), None, "抖动不报");

        let mut b = push_engine();
        b.set_can_initiate(false);
        at_edge(&mut b, 50.0);
        assert_eq!(
            b.take_blocked_crossing(),
            Some(BlockedCrossing::ReceiveOnly)
        );
    }

    /// F-1087：落点贴着屏幕的角（物理换算后超出对端高度、比例被夹到 0/1）时，被控端光标
    /// 落进四角死区，从那边推回来不会触发穿越。两端都要把落点移出角落死区（且算法一致，
    /// 发起端的影子与被控端光标位置才对得上）。
    #[test]
    fn 进入落点不落在四角死区() {
        let mut b = push_engine();
        let out = b.feed_peer(Msg::EnterScreen(proto::EnterScreen {
            entry_edge: Edge::Left,
            ratio: 0.999_999,
        }));
        let y = out
            .inject
            .iter()
            .find_map(|i| match i {
                Inject::WarpTo { y, .. } => Some(*y),
                _ => None,
            })
            .unwrap_or(1000.0);
        assert!(y < 1000.0 - 10.0, "被控端落点 y={y} 不应在下角死区内");
        assert!(y > 1000.0 - 20.0, "只挪出死区，不大幅改变落点");
        let r = rect(1000.0, 1000.0);
        let top = crate::layout::entry_point_off_corners(&r, Edge::Left, 0.0, 10.0);
        assert!(top.y > 10.0, "上角同样避开");
        let mid = crate::layout::entry_point_off_corners(&r, Edge::Left, 0.5, 10.0);
        assert_eq!(
            mid,
            crate::layout::entry_point(&r, Edge::Left, 0.5),
            "中间落点不变"
        );
    }

    /// F-1086：自动锁定（前台全屏 / 指定应用）只防本机误穿出去，不拦另一台推进来；
    /// 手动锁定仍拒绝进入。
    #[test]
    fn 自动锁定只拦本机穿出_另一台仍可进入() {
        let enter = || {
            Msg::EnterScreen(proto::EnterScreen {
                entry_edge: Edge::Right,
                ratio: 0.5,
            })
        };
        let mut a = push_engine();
        a.set_auto_lock(true);
        assert!(a.local_locked(), "界面仍显示已锁定");
        at_edge(&mut a, 50.0);
        assert_eq!(a.state(), ControlState::Local, "自动锁定时本机不穿出");
        assert_eq!(a.take_blocked_crossing(), Some(BlockedCrossing::Locked));
        let out = a.feed_peer(enter());
        assert_eq!(a.state(), ControlState::Controlled, "另一台推进来应接受");
        assert!(
            !out.to_peer.iter().any(|m| matches!(m, Msg::LeaveScreen(_))),
            "不应把另一台退回去"
        );
        a.set_auto_lock(false);
        assert!(!a.local_locked());

        let mut b = push_engine();
        b.set_local_lock(true);
        let out = b.feed_peer(enter());
        assert_eq!(b.state(), ControlState::Local, "手动锁定仍拒绝进入");
        assert!(out.to_peer.iter().any(|m| matches!(m, Msg::LeaveScreen(_))));
    }

    /// F-1086：刚穿过去就被另一台退回（它已手动锁定，或有人正用它的鼠标），
    /// 不能贴着边每 10 毫秒进出一次：报出原因，且要先往回移一点再推才会重新进入。
    #[test]
    fn 刚进入就被退回_报原因且需往回移再推() {
        let mut a = push_engine();
        at_edge(&mut a, 50.0);
        assert_eq!(a.state(), ControlState::Remote);
        a.feed_peer(Msg::LeaveScreen(proto::LeaveScreen {}));
        assert_eq!(a.state(), ControlState::Local);
        assert_eq!(
            a.take_blocked_crossing(),
            Some(BlockedCrossing::PeerRefused)
        );
        for _ in 0..5 {
            at_edge(&mut a, 30.0);
        }
        assert_eq!(a.state(), ControlState::Local, "仍贴边推不再反复进出");
        at_edge(&mut a, -10.0);
        at_edge(&mut a, 25.0);
        at_edge(&mut a, 25.0);
        assert_eq!(a.state(), ControlState::Remote, "往回移再推可以进入");

        // 已经控制了一段时间才被收回：不当作「不让进」报原因。
        for _ in 0..80 {
            a.feed_local(InputEvent::MouseMove {
                dx: -1.0,
                dy: 1.0,
                ax: 999.0,
                ay: 500.0,
            });
        }
        a.feed_peer(Msg::LeaveScreen(proto::LeaveScreen {}));
        assert_eq!(a.state(), ControlState::Local);
        assert_eq!(a.take_blocked_crossing(), None);
    }

    /// F-1085：首次使用时用户反复朝另一条边推（方位设错了），引擎报出那条边作为方位建议；
    /// 关闭学习、推得不够或来回抖动都不报。
    #[test]
    fn 方位建议_朝别的边持续推才报() {
        let mut a = push_engine();
        a.set_side_learning(true);
        let left = |a: &mut Engine, dx: f64| {
            a.feed_local(InputEvent::MouseMove {
                dx,
                dy: 0.0,
                ax: 0.0,
                ay: 500.0,
            })
        };
        for _ in 0..5 {
            left(&mut a, -3.0);
            left(&mut a, 3.0);
        }
        assert_eq!(a.take_side_hint(), None, "抖动不报");
        for _ in 0..10 {
            left(&mut a, -15.0);
        }
        assert_eq!(a.take_side_hint(), Some(Edge::Left));
        assert_eq!(a.take_side_hint(), None);
        assert_eq!(a.state(), ControlState::Local, "朝别的边推不会穿屏");

        let mut b = push_engine();
        for _ in 0..20 {
            b.feed_local(InputEvent::MouseMove {
                dx: -15.0,
                dy: 0.0,
                ax: 0.0,
                ay: 500.0,
            });
        }
        assert_eq!(b.take_side_hint(), None, "没开学习不报");
    }

    /// 交还推挤（T-515）：控制端开启 60px 交还推挤后，影子回到返回边但累计推进不够
    /// 不交还，推够才交还（避免贴对端那条边就瞬间弹回，够不着对端菜单栏）。
    #[test]
    fn 交还推挤_未推够不交还推够才交还() {
        let mut a = Engine::new(
            rect(1000.0, 1000.0),
            rect(1000.0, 1000.0),
            Layout {
                peer_position: Edge::Right,
            },
            EdgeConfig {
                threshold: 2.0,
                corner_dead: 10.0,
            },
        );
        a.set_return_push(60.0);
        // 进入 REMOTE（贴右边缘穿越，edge_push 默认 0 即贴边穿越），影子入口在对端左边（返回边）
        a.feed_local(InputEvent::MouseMove {
            dx: 600.0,
            dy: 0.0,
            ax: 999.0,
            ay: 500.0,
        });
        assert_eq!(a.state(), ControlState::Remote, "应进入 REMOTE 控制对端");
        // 向右移开返回带 → arm（迟滞要求先离开返回带）
        a.feed_local(InputEvent::MouseMove {
            dx: 500.0,
            dy: 0.0,
            ax: 0.0,
            ay: 0.0,
        });
        assert_eq!(a.state(), ControlState::Remote);
        // 移到返回边附近但未进返回带（x≈4 > threshold 2）→ 不交还、蓄力清零
        a.feed_local(InputEvent::MouseMove {
            dx: -497.0,
            dy: 0.0,
            ax: 0.0,
            ay: 0.0,
        });
        assert_eq!(a.state(), ControlState::Remote);
        // 进返回带，朝返回边推 2px（累计 2 < 60）→ 不交还
        a.feed_local(InputEvent::MouseMove {
            dx: -2.0,
            dy: 0.0,
            ax: 0.0,
            ay: 0.0,
        });
        assert_eq!(a.state(), ControlState::Remote, "推挤未够应仍在 REMOTE");
        // 继续推 30px（累计 32 < 60）→ 仍不交还
        a.feed_local(InputEvent::MouseMove {
            dx: -30.0,
            dy: 0.0,
            ax: 0.0,
            ay: 0.0,
        });
        assert_eq!(a.state(), ControlState::Remote);
        // 再推 30px（累计 62 >= 60）→ 交还，回 LOCAL
        a.feed_local(InputEvent::MouseMove {
            dx: -30.0,
            dy: 0.0,
            ax: 0.0,
            ay: 0.0,
        });
        assert_eq!(
            a.state(),
            ControlState::Local,
            "累计推够阈值应交还控制权回 LOCAL"
        );
    }

    #[test]
    fn 功能映射模式被控端注入时交换ctrl_gui() {
        let mut b = Engine::new(
            rect(1000.0, 1000.0),
            rect(1000.0, 1000.0),
            Layout {
                peer_position: Edge::Left,
            },
            EdgeConfig::default(),
        );
        b.set_modifier_mode(ModifierMode::SwapCtrlGui);
        b.feed_peer(Msg::from(proto::EnterScreen {
            entry_edge: Edge::Left,
            ratio: 0.5,
        }));
        // 对端发来 LCtrl(0xE0) 按下 → 注入应映射为 LGUI(0xE3)
        let out = b.feed_peer(Msg::from(proto::KeyEvent {
            hid: 0xE0,
            down: true,
            shadow: (10.0, 10.0),
        }));
        assert!(
            out.inject.contains(&Inject::Key {
                hid: 0xE3,
                down: true
            }),
            "SwapCtrlGui 模式应把 Ctrl 注入为 GUI，实得 {:?}",
            out.inject
        );
    }

    #[test]
    fn 断连时被控端释放注入键() {
        let mut b = Engine::new(
            rect(1000.0, 1000.0),
            rect(1000.0, 1000.0),
            Layout {
                peer_position: Edge::Left,
            },
            EdgeConfig::default(),
        );
        b.feed_peer(Msg::from(proto::EnterScreen {
            entry_edge: Edge::Left,
            ratio: 0.5,
        }));
        assert_eq!(b.state(), ControlState::Controlled);
        let out = b.on_disconnect();
        assert_eq!(b.state(), ControlState::Local);
        assert!(out.inject.contains(&Inject::ReleaseAll), "断连必释放注入键");
    }

    #[test]
    fn 迟滞_入口贴边不被瞬间弹回_离带后回边才交还() {
        let mut a = Engine::new(
            rect(1000.0, 1000.0),
            rect(1000.0, 1000.0),
            Layout {
                peer_position: Edge::Right,
            },
            EdgeConfig {
                threshold: 2.0,
                corner_dead: 10.0,
            },
        );
        // 推到右边缘进入 REMOTE：影子从对端左边(x≈1)进入，正贴返回带
        a.feed_local(InputEvent::MouseMove {
            dx: 0.0,
            dy: 0.0,
            ax: 999.0,
            ay: 500.0,
        });
        assert_eq!(a.state(), ControlState::Remote);
        // 进入后微动/不向内移：影子仍贴返回边，但迟滞未 arm，不应被弹回
        a.feed_local(InputEvent::MouseMove {
            dx: 0.0,
            dy: 0.0,
            ax: 0.0,
            ay: 0.0,
        });
        assert_eq!(
            a.state(),
            ControlState::Remote,
            "入口贴返回边，不应瞬间弹回（问题 A）"
        );
        // 向对端内部移动 → 离开返回带，激活 armed
        a.feed_local(InputEvent::MouseMove {
            dx: 500.0,
            dy: 0.0,
            ax: 0.0,
            ay: 0.0,
        });
        assert_eq!(a.state(), ControlState::Remote);
        // 再大幅移回返回边 → 这次才真正交还控制
        a.feed_local(InputEvent::MouseMove {
            dx: -600.0,
            dy: 0.0,
            ax: 0.0,
            ay: 0.0,
        });
        assert_eq!(
            a.state(),
            ControlState::Local,
            "离开返回带后再回到边缘才交还控制"
        );
    }

    #[test]
    fn 从属端光标到边缘不主动发起控制() {
        let mut a = Engine::new(
            rect(1000.0, 1000.0),
            rect(1000.0, 1000.0),
            Layout {
                peer_position: Edge::Right,
            },
            EdgeConfig {
                threshold: 2.0,
                corner_dead: 10.0,
            },
        );
        a.set_can_initiate(false);
        let out = a.feed_local(InputEvent::MouseMove {
            dx: 0.0,
            dy: 0.0,
            ax: 999.0,
            ay: 500.0,
        });
        assert_eq!(
            a.state(),
            ControlState::Local,
            "从属端光标到边缘不应发起控制"
        );
        assert!(out.to_peer.is_empty(), "从属端不应发 EnterScreen");
    }

    fn remote_engine_invert(invert: bool) -> Engine {
        let mut a = Engine::new(
            rect(1000.0, 1000.0),
            rect(1000.0, 1000.0),
            Layout {
                peer_position: Edge::Right,
            },
            EdgeConfig {
                threshold: 2.0,
                corner_dead: 10.0,
            },
        );
        a.set_invert_scroll(invert);
        // 进入 REMOTE（控制端）
        a.feed_local(InputEvent::MouseMove {
            dx: 0.0,
            dy: 0.0,
            ax: 999.0,
            ay: 500.0,
        });
        assert_eq!(a.state(), ControlState::Remote);
        a
    }

    fn sent_move(out: &EngineOut) -> (f32, f32) {
        out.to_peer
            .iter()
            .find_map(|m| match m {
                Msg::MouseMove(mv) => Some((mv.x, mv.y)),
                _ => None,
            })
            .expect("应发送影子移动")
    }

    #[test]
    fn 跨屏位移按两端逻辑像素换算() {
        // Windows 150%（坐标=物理像素）控制 Mac（坐标=逻辑点）：15 物理像素=10 点。
        assert!((cross_scale(1.5, 1.0) - 1.0 / 1.5).abs() < 1e-9);
        // Mac 控制 Windows 200%：10 点=20 物理像素。
        assert!((cross_scale(1.0, 2.0) - 2.0).abs() < 1e-9);
        // 旧版本恒发 1.0 或非法值：保持不换算。
        assert_eq!(cross_scale(1.0, 1.0), 1.0);
        assert_eq!(cross_scale(f32::NAN, 0.0), 1.0);
        assert_eq!(cross_scale(1.0, 100.0), 1.0);

        let mut a = remote_engine_invert(false);
        let start = sent_move(&a.feed_local(InputEvent::MouseMove {
            dx: 300.0,
            dy: 0.0,
            ax: 0.0,
            ay: 0.0,
        }));
        a.set_motion_scale(cross_scale(1.5, 1.0));
        let next = sent_move(&a.feed_local(InputEvent::MouseMove {
            dx: 15.0,
            dy: 30.0,
            ax: 0.0,
            ay: 0.0,
        }));
        assert!((next.0 - (start.0 + 10.0)).abs() < 1e-4);
        assert!((next.1 - (start.1 + 20.0)).abs() < 1e-4);
        a.set_motion_scale(f64::NAN);
        assert_eq!(a.motion_scale(), 1.0);
    }

    fn sent_seq(out: &EngineOut) -> u32 {
        out.to_peer
            .iter()
            .find_map(|m| match m {
                Msg::MouseMove(mv) => Some(mv.seq),
                _ => None,
            })
            .expect("应发送影子移动")
    }

    fn enter(engine: &mut Engine) {
        engine.feed_peer(Msg::EnterScreen(proto::EnterScreen {
            entry_edge: Edge::Left,
            ratio: 0.5,
        }));
        assert_eq!(engine.state(), ControlState::Controlled);
    }

    fn peer_move(engine: &mut Engine, seq: u32) -> bool {
        !engine
            .feed_peer(Msg::MouseMove(proto::MouseMove {
                seq,
                x: seq as f32,
                y: 1.0,
            }))
            .inject
            .is_empty()
    }

    #[test]
    fn 数据报模式_序号跨轮次递增_迟到旧帧被丢弃() {
        // 控制端：两轮控制之间序号继续递增。
        let mut a = remote_engine_invert(false);
        a.set_datagram_motion(true);
        let mv = InputEvent::MouseMove {
            dx: 5.0,
            dy: 0.0,
            ax: 0.0,
            ay: 0.0,
        };
        let _ = a.feed_local(mv);
        let first = sent_seq(&a.feed_local(mv));
        let _ = a.toggle_control();
        assert_eq!(a.state(), ControlState::Local);
        let _ = a.toggle_control();
        assert_eq!(a.state(), ControlState::Remote);
        let next = sent_seq(&a.feed_local(mv));
        assert!(next > first, "新一轮序号须延续上一轮: {first} → {next}");

        // 被控端：数据报模式下新一轮不清空序号门，迟到的上一轮帧被拒。
        let mut b = remote_engine_invert(false);
        let _ = b.toggle_control();
        b.set_datagram_motion(true);
        enter(&mut b);
        assert!(peer_move(&mut b, 10));
        b.feed_peer(Msg::LeaveScreen(proto::LeaveScreen {}));
        enter(&mut b);
        assert!(peer_move(&mut b, 12), "新一轮帧接受");
        assert!(!peer_move(&mut b, 11), "迟到的旧帧必须丢弃");

        // 兼容模式（旧版对端）：保持原行为，每轮序号从头开始且序号门清空。
        let mut c = remote_engine_invert(false);
        let _ = c.toggle_control();
        enter(&mut c);
        assert!(peer_move(&mut c, 10));
        c.feed_peer(Msg::LeaveScreen(proto::LeaveScreen {}));
        enter(&mut c);
        assert!(peer_move(&mut c, 1));
    }

    fn sent_scroll_dy(out: &EngineOut) -> f32 {
        out.to_peer
            .iter()
            .find_map(|m| {
                if let Msg::Scroll(s) = m {
                    Some(s.dy)
                } else {
                    None
                }
            })
            .expect("应发 Scroll")
    }

    #[test]
    fn 滚轮反转在控制端发送时翻转纵向() {
        // 勾选反转：控制端发送的纵向取反、横向不变
        let mut a = remote_engine_invert(true);
        let out = a.feed_local(InputEvent::Scroll {
            dx: 1.0,
            dy: 5.0,
            precise: false,
        });
        assert_eq!(sent_scroll_dy(&out), -5.0, "勾选反转：纵向应取反");

        // 未勾选：原样发送
        let mut b = remote_engine_invert(false);
        let out = b.feed_local(InputEvent::Scroll {
            dx: 1.0,
            dy: 5.0,
            precise: false,
        });
        assert_eq!(sent_scroll_dy(&out), 5.0, "未勾选：不反转");
    }

    #[test]
    fn 滚轮倍率各档位累计有效且横向不变() {
        for step in 10..=30 {
            let factor = f64::from(step) / 10.0;
            let mut a = remote_engine_invert(false);
            a.set_scroll_speed(factor);
            let mut sum = 0.0_f32;
            for _ in 0..10 {
                let out = a.feed_local(InputEvent::Scroll {
                    dx: 0.25,
                    dy: 1.0,
                    precise: false,
                });
                let scroll = out.to_peer.iter().find_map(|m| match m {
                    Msg::Scroll(s) => Some(s),
                    _ => None,
                });
                let scroll = scroll.expect("每次普通滚轮输入都应立即输出");
                assert_eq!(scroll.dx, 0.25, "横向不得应用倍率");
                assert!(!scroll.precise, "普通滚轮标志应保持");
                sum += scroll.dy;
            }
            assert_eq!(sum, step as f32, "{factor:.1}× 累计量错误");
        }
    }

    #[test]
    fn 精密滚动在倍率调整后仍逐帧保留小数位移() {
        let mut a = remote_engine_invert(false);
        a.set_scroll_speed(1.5);
        for _ in 0..8 {
            let out = a.feed_local(InputEvent::Scroll {
                dx: 0.125,
                dy: 0.25,
                precise: true,
            });
            let scroll = out
                .to_peer
                .iter()
                .find_map(|message| match message {
                    Msg::Scroll(scroll) => Some(scroll),
                    _ => None,
                })
                .expect("精密滚动的小数位移不能被整格量化吞掉");
            assert_eq!(scroll.dx, 0.125);
            assert_eq!(scroll.dy, 0.375);
            assert!(scroll.precise);
        }
    }

    #[test]
    fn 普通与精密滚动切换不继承倍率余量() {
        let mut a = remote_engine_invert(false);
        a.set_scroll_speed(1.5);
        for (precise, dy, expected) in [(false, 1.0, 1.0), (true, 0.25, 0.375), (false, 1.0, 1.0)] {
            let out = a.feed_local(InputEvent::Scroll {
                dx: 0.0,
                dy,
                precise,
            });
            assert_eq!(sent_scroll_dy(&out), expected);
        }
    }

    #[test]
    fn 滚轮倍率换向与热切换清除余量且反转独立() {
        let mut a = remote_engine_invert(false);
        a.set_scroll_speed(1.5);
        let first = a.feed_local(InputEvent::Scroll {
            dx: 0.0,
            dy: 1.0,
            precise: false,
        });
        assert_eq!(sent_scroll_dy(&first), 1.0);
        let reversed = a.feed_local(InputEvent::Scroll {
            dx: 0.0,
            dy: -1.0,
            precise: false,
        });
        assert_eq!(sent_scroll_dy(&reversed), -1.0, "换向不应继承正向余量");

        a.set_scroll_speed(1.1);
        let old_factor = a.feed_local(InputEvent::Scroll {
            dx: 0.0,
            dy: 1.0,
            precise: false,
        });
        assert_eq!(sent_scroll_dy(&old_factor), 1.0);
        a.set_scroll_speed(3.0);
        a.set_invert_scroll(true);
        let combined = a.feed_local(InputEvent::Scroll {
            dx: 0.0,
            dy: 1.0,
            precise: false,
        });
        assert_eq!(
            sent_scroll_dy(&combined),
            -3.0,
            "倍率决定量、反转只决定符号"
        );
    }

    #[test]
    fn 边缘推挤蓄力光弧进度随推挤增长并在锁定时清零() {
        let rect = Rect {
            x: 0.0,
            y: 0.0,
            w: 1920.0,
            h: 1080.0,
        };
        let mut a = Engine::new(
            rect,
            rect,
            Layout {
                peer_position: proto::Edge::Right,
            },
            EdgeConfig::default(),
        );
        a.set_edge_push(40.0);
        assert!(a.edge_tension().is_none(), "未贴边时无蓄力");
        // 移至右边缘并继续推挤 20px（50% 蓄力）
        let _ = a.feed_local(InputEvent::MouseMove {
            ax: 1919.0,
            ay: 500.0,
            dx: 10.0,
            dy: 0.0,
        });
        let _ = a.feed_local(InputEvent::MouseMove {
            ax: 1919.0,
            ay: 500.0,
            dx: 20.0,
            dy: 0.0,
        });
        let Some((edge, _pos, ratio)) = a.edge_tension() else {
            panic!("贴边继续推挤应有蓄力");
        };
        assert_eq!(edge, proto::Edge::Right);
        assert!(
            (0.45..=0.80).contains(&ratio),
            "蓄力比应在合理区间，实际 {ratio}"
        );
        // 锁定后蓄力立即清零
        let _ = a.set_local_lock(true);
        assert!(a.edge_tension().is_none(), "锁定后应清除蓄力");
    }
}
