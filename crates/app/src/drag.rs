//! 跨屏拖放（T-508，FR-501）状态机：识别「拖着文件穿过屏幕边缘」并在另一台松手时
//! 交出这批文件。平台差异全部在 [`DragBridge`] 后面，本模块是纯逻辑、可单测。
//!
//! 物理键鼠可以接在任一台上，所以拖放源可能是控制端，也可能是被控端：
//!
//! **A. 源端是控制端**（物理键鼠在源端）：
//! 1. 本机（LOCAL）按下左键：记下系统拖放板序号。
//! 2. 左键按着、LOCAL→REMOTE：拖放板序号变了且含文件 → 取下文件，取消本机拖放。
//! 3. 在对端松开左键 → [`LocalOutcome::Drop`]：上层发 DragDrop 再发文件，对端落到光标下。
//!
//! **B. 源端是被控端**（物理键鼠在对端，用户在本机被控时拖起文件、拖回对端屏幕）：
//! 1. 对端注入左键按下（CONTROLLED）：记下拖放板序号。
//! 2. 对端收回控制（ReleaseAll / LeaveScreen 先到）时左键仍按着：拖放板序号变了且含文件 →
//!    取消本机拖放（**必须在注入的左键抬起之前**，否则文件会落在本机屏幕边缘），暂存文件，
//!    上层发 DragHold 告知对端文件 id。
//! 3. 对端在它本机松开左键 → 对端求落点、回 DragPull → 本机按 id 发送暂存文件
//!    （对端那一侧即本状态机的 [`LocalOutcome::Pull`]）。
//!
//! 未松手就回到源端：放弃这次拖放（源端拖放已取消，文件留在原处）。

use std::path::PathBuf;
use std::time::{Duration, Instant};

use ms_core::control::ControlState;
use ms_platform::{Button, DragBridge, InputEvent};
use ms_proto::Msg;
use uuid::Uuid;

/// 被控端暂存、等对端松手的最长时间；超时丢弃（文件本就留在原处）。
const HOLD_TTL: Duration = Duration::from_secs(120);

/// 线路上的左键编号（ms-core engine 的 button_code）。
const WIRE_LEFT: u8 = 0;

/// 本机输入事件触发的拖放结果。
#[derive(Debug, PartialEq, Eq)]
pub enum LocalOutcome {
    /// A：在对端松手，把这些文件交给对端落地。
    Drop(Vec<PathBuf>),
    /// B 的控制端一侧：对端暂存的文件在本机松手了，向对端要这些 id 的文件。
    Pull(Vec<Uuid>),
}

pub struct DragTracker {
    bridge: Box<dyn DragBridge>,
    /// 本机物理左键（A）。
    left_down: bool,
    count_at_press: Option<u64>,
    carrying: Option<Vec<PathBuf>>,
    /// 对端注入到本机的左键（B 的源端）。
    injected_left_down: bool,
    count_at_injected_press: Option<u64>,
    /// B 的源端：已告知对端、等对端松手的文件。
    held: Option<(Vec<(PathBuf, Uuid)>, Instant)>,
    /// B 的控制端：对端暂存、等本机松手的文件 id。
    awaiting_release: Option<(Vec<Uuid>, Instant)>,
    /// A：刚开始带着文件进入对端、尚未告知对端（上层取走后发 DragCarry）。
    carry_started: Option<u32>,
    /// 最近一次结束本机拖放时，拖放桥承诺自己抬起左键（上层让注入器忘掉该左键）。
    bridge_releases: bool,
}

impl DragTracker {
    pub fn new(bridge: Box<dyn DragBridge>) -> Self {
        Self {
            bridge,
            left_down: false,
            count_at_press: None,
            carrying: None,
            injected_left_down: false,
            count_at_injected_press: None,
            held: None,
            awaiting_release: None,
            carry_started: None,
            bridge_releases: false,
        }
    }

    /// 拖放板是否在 `before` 之后开始了新的拖放且含文件；是则取消本机拖放并返回文件。
    fn take_new_drag(&mut self, before: Option<u64>) -> Option<Vec<PathBuf>> {
        let before = before?;
        if self.bridge.drag_change_count() == Some(before) {
            return None; // 按下后没有开始新的拖放（例如拖动窗口或选区）
        }
        let files = self.bridge.dragged_files();
        if files.is_empty() {
            return None;
        }
        self.bridge_releases = self.bridge.cancel_local_drag();
        Some(files)
    }

    /// 每个本机捕获事件在喂给引擎**之前**调用（`state` 为喂入前的控制态）。
    pub fn on_local_event(&mut self, ev: &InputEvent, state: ControlState) -> Option<LocalOutcome> {
        let InputEvent::Button {
            btn: Button::Left,
            down,
        } = *ev
        else {
            return None;
        };
        if down {
            self.left_down = true;
            self.count_at_press = if state == ControlState::Local {
                self.bridge.set_armed(true);
                self.bridge.drag_change_count()
            } else {
                None
            };
            return None;
        }
        self.left_down = false;
        self.count_at_press = None;
        self.bridge.set_armed(false);
        match state {
            ControlState::Remote => self.carrying.take().map(LocalOutcome::Drop),
            ControlState::Local => self
                .awaiting_release
                .take()
                .filter(|(_, at)| at.elapsed() < HOLD_TTL)
                .map(|(ids, _)| LocalOutcome::Pull(ids)),
            ControlState::Controlled => None,
        }
    }

    /// 每次控制态变化后调用。
    pub fn on_transition(&mut self, prev: ControlState, now: ControlState) {
        let before = self.count_at_press;
        let take = prev == ControlState::Local && now == ControlState::Remote && self.left_down;
        let carried = if take {
            self.take_new_drag(before)
        } else {
            None
        };
        // 控制权一变就收起边缘接收条（穿越后光标被接管，接收条不能留在屏幕上）。
        self.bridge.set_armed(false);
        if now == ControlState::Remote {
            // 拖回了暂存文件的那一台：B 的控制端放弃等待。
            self.awaiting_release = None;
        }
        if now == ControlState::Controlled && self.held.take().is_some() {
            tracing::info!(target: "mouseshare::clip", "对端又回到本机，已放弃暂存的拖放文件");
        }
        if now != ControlState::Remote {
            if self.carrying.take().is_some() {
                tracing::info!(target: "mouseshare::clip", "拖着文件回到本机，已放弃这次跨屏拖放");
            }
            return;
        }
        if let Some(files) = carried {
            tracing::info!(target: "mouseshare::clip", files = files.len(), "拖着文件穿过屏幕边缘");
            self.carry_started = Some(files.len() as u32);
            self.carrying = Some(files);
        }
    }

    /// 对端发来的消息在喂给引擎**之前**调用（`state` 为喂入前的控制态）。
    /// 返回 B 的源端应告知对端的暂存文件 id（上层发 DragHold）。
    pub fn on_peer_message(&mut self, msg: &Msg, state: ControlState) -> Option<Vec<Uuid>> {
        if state != ControlState::Controlled {
            return None;
        }
        match msg {
            Msg::MouseButton(button) if button.btn == WIRE_LEFT => {
                self.injected_left_down = button.down;
                self.bridge.set_armed(button.down);
                self.count_at_injected_press = if button.down {
                    self.bridge.drag_change_count()
                } else {
                    None
                };
                None
            }
            Msg::ReleaseAll(_) | Msg::LeaveScreen(_) if self.injected_left_down => {
                self.injected_left_down = false;
                self.bridge.set_armed(false);
                let before = self.count_at_injected_press.take();
                let files = self.take_new_drag(before)?;
                let files: Vec<(PathBuf, Uuid)> = files
                    .into_iter()
                    .map(|path| (path, Uuid::new_v4()))
                    .collect();
                let ids = files.iter().map(|(_, id)| *id).collect();
                tracing::info!(target: "mouseshare::clip", files = files.len(), "拖着文件回到对端屏幕，已暂存等对端松手");
                self.held = Some((files, Instant::now()));
                Some(ids)
            }
            _ => None,
        }
    }

    /// 拖放桥是否承诺自己抬起被拖住的左键（只返回一次）。
    pub fn take_bridge_releases(&mut self) -> bool {
        std::mem::take(&mut self.bridge_releases)
    }

    /// A：刚带着文件进入对端，返回文件数（只返回一次），上层据此让对端显示图标。
    pub fn take_carry_started(&mut self) -> Option<u32> {
        self.carry_started.take()
    }

    /// B 的控制端：正等本机松手的对端暂存文件数（本机光标旁显示图标）。
    pub fn awaiting_files(&self) -> Option<u32> {
        self.awaiting_release
            .as_ref()
            .filter(|(_, at)| at.elapsed() < HOLD_TTL)
            .map(|(ids, _)| ids.len() as u32)
    }

    /// B 的控制端：对端告知暂存了这些文件，等本机松手。
    pub fn on_drag_hold(&mut self, ids: Vec<Uuid>) {
        self.awaiting_release = Some((ids, Instant::now()));
    }

    /// B 的源端：对端已松手，取出要发送的暂存文件（只取对端点名的 id）。
    pub fn take_held(&mut self, ids: &[Uuid]) -> Vec<(PathBuf, Uuid)> {
        let Some((files, at)) = self.held.take() else {
            return Vec::new();
        };
        if at.elapsed() >= HOLD_TTL {
            return Vec::new();
        }
        files
            .into_iter()
            .filter(|(_, id)| ids.contains(id))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Fake {
        count: u64,
        files: Vec<PathBuf>,
        cancelled: u32,
    }

    struct FakeBridge(Arc<Mutex<Fake>>);

    impl DragBridge for FakeBridge {
        fn drag_change_count(&mut self) -> Option<u64> {
            Some(self.0.lock().unwrap().count)
        }
        fn dragged_files(&mut self) -> Vec<PathBuf> {
            self.0.lock().unwrap().files.clone()
        }
        fn cancel_local_drag(&mut self) -> bool {
            self.0.lock().unwrap().cancelled += 1;
            false
        }
    }

    fn left(down: bool) -> InputEvent {
        InputEvent::Button {
            btn: Button::Left,
            down,
        }
    }

    fn peer_left(down: bool) -> Msg {
        Msg::from(ms_proto::MouseButton {
            btn: WIRE_LEFT,
            down,
            shadow: (0.0, 0.0),
        })
    }

    use ControlState::{Controlled, Local, Remote};

    fn tracker() -> (DragTracker, Arc<Mutex<Fake>>) {
        let fake = Arc::new(Mutex::new(Fake {
            count: 5,
            ..Fake::default()
        }));
        (DragTracker::new(Box::new(FakeBridge(fake.clone()))), fake)
    }

    fn start_drag(fake: &Arc<Mutex<Fake>>) {
        let mut f = fake.lock().unwrap();
        f.count += 1;
        f.files = vec![PathBuf::from("/tmp/a.pdf")];
    }

    #[test]
    fn a_拖着文件过边缘_在对端松手交出文件并取消本机拖放() {
        let (mut t, fake) = tracker();
        assert!(t.on_local_event(&left(true), Local).is_none());
        start_drag(&fake);
        t.on_transition(Local, Remote);
        assert_eq!(fake.lock().unwrap().cancelled, 1);
        assert_eq!(
            t.on_local_event(&left(false), Remote),
            Some(LocalOutcome::Drop(vec![PathBuf::from("/tmp/a.pdf")]))
        );
        assert!(t.on_local_event(&left(false), Remote).is_none());
    }

    #[test]
    fn a_按下后没有新拖放_如拖窗口_不当作拖文件() {
        let (mut t, fake) = tracker();
        fake.lock().unwrap().files = vec![PathBuf::from("/tmp/old.txt")]; // 上次拖放的残留
        t.on_local_event(&left(true), Local);
        t.on_transition(Local, Remote);
        assert_eq!(fake.lock().unwrap().cancelled, 0);
        assert!(t.on_local_event(&left(false), Remote).is_none());
    }

    #[test]
    fn a_未按左键过边缘或拖放板无文件_不交出() {
        let (mut t, fake) = tracker();
        fake.lock().unwrap().count = 9;
        t.on_transition(Local, Remote);
        t.on_local_event(&left(true), Local);
        fake.lock().unwrap().count = 10; // 有拖放但不是文件
        t.on_transition(Local, Remote);
        assert!(t.on_local_event(&left(false), Remote).is_none());
        assert_eq!(fake.lock().unwrap().cancelled, 0);
    }

    #[test]
    fn a_拖回本机才松手_放弃这次拖放() {
        let (mut t, fake) = tracker();
        t.on_local_event(&left(true), Local);
        start_drag(&fake);
        t.on_transition(Local, Remote);
        t.on_transition(Remote, Local);
        assert!(t.on_local_event(&left(false), Local).is_none());
    }

    #[test]
    fn b_被控端拖起文件回到对端_先取消本机拖放再暂存() {
        let (mut src, fake) = tracker();
        assert!(src.on_peer_message(&peer_left(true), Controlled).is_none());
        start_drag(&fake);
        // 对端收回控制：ReleaseAll 先到，必须在它注入左键抬起之前取消拖放。
        let ids = src
            .on_peer_message(&Msg::from(ms_proto::ReleaseAll {}), Controlled)
            .unwrap();
        assert_eq!(ids.len(), 1);
        assert_eq!(fake.lock().unwrap().cancelled, 1);
        // 随后的 LeaveScreen 不再重复处理。
        assert!(
            src.on_peer_message(&Msg::from(ms_proto::LeaveScreen {}), Controlled)
                .is_none()
        );
        src.on_transition(Controlled, Local);

        // 控制端：收到 DragHold，本机松手时要文件。
        let (mut ctl, _) = tracker();
        ctl.on_drag_hold(ids.clone());
        assert_eq!(
            ctl.on_local_event(&left(false), Local),
            Some(LocalOutcome::Pull(ids.clone()))
        );
        // 源端按 id 交出文件，只交一次。
        let files = src.take_held(&ids);
        assert_eq!(files, vec![(PathBuf::from("/tmp/a.pdf"), ids[0])]);
        assert!(src.take_held(&ids).is_empty());
    }

    #[test]
    fn b_未开始新拖放或左键已抬起_不暂存() {
        let (mut src, fake) = tracker();
        fake.lock().unwrap().files = vec![PathBuf::from("/tmp/old.txt")];
        src.on_peer_message(&peer_left(true), Controlled);
        assert!(
            src.on_peer_message(&Msg::from(ms_proto::ReleaseAll {}), Controlled)
                .is_none()
        );
        src.on_peer_message(&peer_left(true), Controlled);
        start_drag(&fake);
        src.on_peer_message(&peer_left(false), Controlled);
        assert!(
            src.on_peer_message(&Msg::from(ms_proto::LeaveScreen {}), Controlled)
                .is_none()
        );
        assert_eq!(fake.lock().unwrap().cancelled, 0);
    }

    #[test]
    fn b_控制端拖回源端才松手_双方都放弃() {
        let (mut src, fake) = tracker();
        src.on_peer_message(&peer_left(true), Controlled);
        start_drag(&fake);
        let ids = src
            .on_peer_message(&Msg::from(ms_proto::LeaveScreen {}), Controlled)
            .unwrap();
        src.on_transition(Controlled, Local);
        let (mut ctl, _) = tracker();
        ctl.on_drag_hold(ids.clone());
        ctl.on_transition(Local, Remote); // 拖回源端
        src.on_transition(Local, Controlled);
        assert!(ctl.on_local_event(&left(false), Remote).is_none());
        assert!(src.take_held(&ids).is_empty());
    }
}
