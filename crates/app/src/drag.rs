//! 跨屏拖放（T-508，FR-501）源端状态机：识别「拖着文件穿过屏幕边缘」并在对端松手时
//! 交出这批文件。平台差异全部在 [`DragBridge`] 后面，本模块是纯逻辑、可单测。
//!
//! 流程（源端 = 正在拖文件的本机）：
//! 1. 本机（LOCAL）按下左键：记下系统拖放板序号。
//! 2. 左键仍按着、控制权从本机转到对端（LOCAL→REMOTE）：若拖放板序号已变（按下之后
//!    开始了新的拖放）且含文件，取下这批文件并取消本机拖放会话（源应用不再等松手）。
//! 3. 在对端上松开左键：交出文件，上层先发 DragDrop 再发文件流，对端落到光标下的文件夹。
//! 4. 未松手就回到本机：放弃这次拖放（本机拖放已取消，文件留在原处）。

use std::path::PathBuf;

use ms_core::control::ControlState;
use ms_platform::{Button, DragBridge, InputEvent};

pub struct DragTracker {
    bridge: Box<dyn DragBridge>,
    left_down: bool,
    count_at_press: Option<u64>,
    carrying: Option<Vec<PathBuf>>,
}

impl DragTracker {
    pub fn new(bridge: Box<dyn DragBridge>) -> Self {
        Self {
            bridge,
            left_down: false,
            count_at_press: None,
            carrying: None,
        }
    }

    /// 每个本机捕获事件在喂给引擎**之前**调用（`state` 为喂入前的控制态）。
    /// 返回值为在对端松手、应交给对端落地的文件。
    pub fn on_local_event(&mut self, ev: &InputEvent, state: ControlState) -> Option<Vec<PathBuf>> {
        let InputEvent::Button {
            btn: Button::Left,
            down,
        } = *ev
        else {
            return None;
        };
        if down {
            self.left_down = true;
            self.count_at_press = (state == ControlState::Local)
                .then(|| self.bridge.drag_change_count())
                .flatten();
            return None;
        }
        self.left_down = false;
        self.count_at_press = None;
        if state == ControlState::Remote {
            self.carrying.take()
        } else {
            None
        }
    }

    /// 每次控制态变化后调用。
    pub fn on_transition(&mut self, prev: ControlState, now: ControlState) {
        if now != ControlState::Remote {
            if self.carrying.take().is_some() {
                tracing::info!(target: "mouseshare::clip", "拖着文件回到本机，已放弃这次跨屏拖放");
            }
            return;
        }
        if prev != ControlState::Local || !self.left_down {
            return;
        }
        let Some(before) = self.count_at_press else {
            return;
        };
        if self.bridge.drag_change_count() == Some(before) {
            return; // 按下后没有开始新的拖放（例如拖动窗口或选区）
        }
        let files = self.bridge.dragged_files();
        if files.is_empty() {
            return;
        }
        self.bridge.cancel_local_drag();
        tracing::info!(target: "mouseshare::clip", files = files.len(), "拖着文件穿过屏幕边缘");
        self.carrying = Some(files);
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
        fn cancel_local_drag(&mut self) {
            self.0.lock().unwrap().cancelled += 1;
        }
    }

    fn left(down: bool) -> InputEvent {
        InputEvent::Button {
            btn: Button::Left,
            down,
        }
    }

    use ControlState::{Local, Remote};

    fn tracker() -> (DragTracker, Arc<Mutex<Fake>>) {
        let fake = Arc::new(Mutex::new(Fake {
            count: 5,
            ..Fake::default()
        }));
        (DragTracker::new(Box::new(FakeBridge(fake.clone()))), fake)
    }

    #[test]
    fn 拖着文件过边缘_在对端松手交出文件并取消本机拖放() {
        let (mut t, fake) = tracker();
        assert!(t.on_local_event(&left(true), Local).is_none());
        {
            let mut f = fake.lock().unwrap();
            f.count = 6; // 按下后开始拖放
            f.files = vec![PathBuf::from("/tmp/a.pdf")];
        }
        t.on_transition(Local, Remote);
        assert_eq!(fake.lock().unwrap().cancelled, 1);
        let dropped = t.on_local_event(&left(false), Remote).unwrap();
        assert_eq!(dropped, vec![PathBuf::from("/tmp/a.pdf")]);
        // 只交出一次
        assert!(t.on_local_event(&left(false), Remote).is_none());
    }

    #[test]
    fn 按下后没有新拖放_如拖窗口_不当作拖文件() {
        let (mut t, fake) = tracker();
        fake.lock().unwrap().files = vec![PathBuf::from("/tmp/old.txt")]; // 上次拖放的残留
        t.on_local_event(&left(true), Local);
        t.on_transition(Local, Remote);
        assert_eq!(fake.lock().unwrap().cancelled, 0);
        assert!(t.on_local_event(&left(false), Remote).is_none());
    }

    #[test]
    fn 未按左键过边缘或拖放板无文件_不交出() {
        let (mut t, fake) = tracker();
        fake.lock().unwrap().count = 9;
        t.on_transition(Local, Remote); // 未按键
        t.on_local_event(&left(true), Local);
        fake.lock().unwrap().count = 10; // 有拖放但不是文件
        t.on_transition(Local, Remote);
        assert!(t.on_local_event(&left(false), Remote).is_none());
        assert_eq!(fake.lock().unwrap().cancelled, 0);
    }

    #[test]
    fn 拖回本机才松手_放弃这次拖放() {
        let (mut t, fake) = tracker();
        t.on_local_event(&left(true), Local);
        {
            let mut f = fake.lock().unwrap();
            f.count = 6;
            f.files = vec![PathBuf::from("/tmp/a.pdf")];
        }
        t.on_transition(Local, Remote);
        t.on_transition(Remote, Local);
        assert!(t.on_local_event(&left(false), Local).is_none());
    }
}
