//! 注入端按下状态跟踪（防卡键 FR-305 的纯逻辑）。
//!
//! 注入每个 key/button 的 down/up 时更新集合；`release_all` 据此对仍按下的键
//! 生成抬起。与 FFI 解耦，可在任何平台单测（真实注入回放归 H-5）。

use std::collections::BTreeSet;

use ms_platform::{Button, HidKey};

#[derive(Debug, Default)]
pub struct PressTracker {
    keys: BTreeSet<u16>,
    buttons: BTreeSet<u8>,
}

impl PressTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// 记录一次按键事件。返回是否产生了状态变化（用于幂等去重，可忽略）。
    pub fn on_key(&mut self, key: HidKey, down: bool) -> bool {
        if down {
            self.keys.insert(key.0)
        } else {
            self.keys.remove(&key.0)
        }
    }

    pub fn is_key_pressed(&self, key: HidKey) -> bool {
        self.keys.contains(&key.0)
    }

    pub fn on_button(&mut self, btn: Button, down: bool) -> bool {
        let b = button_code(btn);
        if down {
            self.buttons.insert(b)
        } else {
            self.buttons.remove(&b)
        }
    }

    /// 取出当前所有按下的键与按钮并清空（release_all 用）。
    /// 返回顺序确定（BTreeSet 升序），便于测试与可复现。
    pub fn drain_pressed(&mut self) -> (Vec<HidKey>, Vec<Button>) {
        let keys = self.keys.iter().map(|k| HidKey(*k)).collect();
        let buttons = self
            .buttons
            .iter()
            .filter_map(|b| code_button(*b))
            .collect();
        self.keys.clear();
        self.buttons.clear();
        (keys, buttons)
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.buttons.is_empty()
    }

    /// 除 `key` 外是否还有键或鼠标键按着（单按 Shift 判定用）。
    pub fn holds_other_than(&self, key: HidKey) -> bool {
        self.keys.iter().any(|k| *k != key.0) || !self.buttons.is_empty()
    }
}

const HID_LSHIFT: u16 = 0xE1;
const HID_RSHIFT: u16 = 0xE5;

/// 单按 Shift 判定（F-1062）：Shift 按下时没有别的键或鼠标键按着，抬起前也没有按别的键、
/// 鼠标键或滚动，抬起时判为一次「单按」。与 Windows 微软拼音的中英切换习惯一致。
/// 按住期间的系统自动重复（同一个 Shift 的重复按下）不打断判定。
#[derive(Debug, Default)]
pub struct ShiftTap {
    armed: Option<u16>,
}

impl ShiftTap {
    /// `others_held`：本事件之前除这个键外是否还有键或鼠标键按着。返回是否构成一次单按。
    pub fn on_key(&mut self, hid: u16, down: bool, others_held: bool) -> bool {
        if down {
            let is_shift = hid == HID_LSHIFT || hid == HID_RSHIFT;
            let fresh = self.armed.is_none() || self.armed == Some(hid);
            self.armed = (is_shift && !others_held && fresh).then_some(hid);
            false
        } else {
            let hit = self.armed == Some(hid);
            if hit {
                self.armed = None;
            }
            hit
        }
    }

    /// 鼠标键、滚动或全部释放时取消（Shift+点击是选区操作，不是单按）。
    pub fn cancel(&mut self) {
        self.armed = None;
    }
}

/// Button → 稳定数字编码（仅内部跟踪用）。
pub fn button_code(btn: Button) -> u8 {
    match btn {
        Button::Left => 0,
        Button::Right => 1,
        Button::Middle => 2,
        Button::X1 => 3,
        Button::X2 => 4,
    }
}

fn code_button(code: u8) -> Option<Button> {
    Some(match code {
        0 => Button::Left,
        1 => Button::Right,
        2 => Button::Middle,
        3 => Button::X1,
        4 => Button::X2,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 按下后release_all生成抬起() {
        let mut t = PressTracker::new();
        t.on_key(HidKey(0x04), true); // A down
        t.on_key(HidKey(0xE1), true); // LShift down
        t.on_button(Button::Left, true);
        assert!(!t.is_empty());

        let (keys, buttons) = t.drain_pressed();
        assert_eq!(keys, vec![HidKey(0x04), HidKey(0xE1)]);
        assert_eq!(buttons, vec![Button::Left]);
        assert!(t.is_empty(), "drain 后必须清空");
    }

    #[test]
    fn 抬起的键不再出现在release列表() {
        let mut t = PressTracker::new();
        t.on_key(HidKey(0x04), true);
        t.on_key(HidKey(0x04), false); // 已正常抬起
        let (keys, _) = t.drain_pressed();
        assert!(keys.is_empty());
    }

    #[test]
    fn 重复按下幂等() {
        let mut t = PressTracker::new();
        assert!(t.on_key(HidKey(0x04), true));
        assert!(!t.on_key(HidKey(0x04), true)); // 第二次无变化
        let (keys, _) = t.drain_pressed();
        assert_eq!(keys, vec![HidKey(0x04)]); // 仍只需抬起一次
    }

    /// 按注入器的调用方式喂一串按键：先算 others_held，再更新按下集合。
    fn feed(tracker: &mut PressTracker, tap: &mut ShiftTap, hid: u16, down: bool) -> bool {
        let others = tracker.holds_other_than(HidKey(hid));
        tracker.on_key(HidKey(hid), down);
        tap.on_key(hid, down, others)
    }

    #[test]
    fn 单按左右shift都触发且按住自动重复不打断() {
        for shift in [0xE1, 0xE5] {
            let (mut t, mut tap) = (PressTracker::new(), ShiftTap::default());
            assert!(!feed(&mut t, &mut tap, shift, true));
            assert!(!feed(&mut t, &mut tap, shift, true)); // 自动重复
            assert!(feed(&mut t, &mut tap, shift, false));
        }
    }

    #[test]
    fn shift组合大写或其他修饰键不触发() {
        let (mut t, mut tap) = (PressTracker::new(), ShiftTap::default());
        feed(&mut t, &mut tap, 0xE1, true);
        feed(&mut t, &mut tap, 0x04, true); // A：输入大写
        feed(&mut t, &mut tap, 0x04, false);
        assert!(!feed(&mut t, &mut tap, 0xE1, false));
        // 先按住 Ctrl 再按 Shift（如 Ctrl+Shift 切换输入法的习惯）
        feed(&mut t, &mut tap, 0xE0, true);
        feed(&mut t, &mut tap, 0xE1, true);
        assert!(!feed(&mut t, &mut tap, 0xE1, false));
        feed(&mut t, &mut tap, 0xE0, false);
        // 左右 Shift 同时按
        feed(&mut t, &mut tap, 0xE1, true);
        feed(&mut t, &mut tap, 0xE5, true);
        assert!(!feed(&mut t, &mut tap, 0xE5, false));
        assert!(!feed(&mut t, &mut tap, 0xE1, false));
        // 之后的单按不受前面影响
        feed(&mut t, &mut tap, 0xE1, true);
        assert!(feed(&mut t, &mut tap, 0xE1, false));
    }

    #[test]
    fn shift加鼠标点击或滚动不触发() {
        let (mut t, mut tap) = (PressTracker::new(), ShiftTap::default());
        feed(&mut t, &mut tap, 0xE1, true);
        tap.cancel(); // 注入器在鼠标键按下 / 滚动时调用
        assert!(!feed(&mut t, &mut tap, 0xE1, false));
        // 鼠标键按着时按 Shift
        t.on_button(Button::Left, true);
        feed(&mut t, &mut tap, 0xE1, true);
        assert!(!feed(&mut t, &mut tap, 0xE1, false));
    }

    #[test]
    fn button编码双向一致() {
        for b in [
            Button::Left,
            Button::Right,
            Button::Middle,
            Button::X1,
            Button::X2,
        ] {
            assert_eq!(code_button(button_code(b)), Some(b));
        }
    }
}
