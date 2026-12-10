//! 跨屏拖放桥（T-508）macOS 侧。
//!
//! 源端：系统拖放共用一块命名 pasteboard（`NSPasteboardNameDrag`），拖动开始时源应用
//! 把被拖内容写进去、changeCount 递增，任何进程都可读。上层在按下左键时记下序号、
//! 穿越屏幕边缘时比较：变了且含文件，即「正拖着这些文件过边缘」。
//!
//! 取消本机拖放：注入一次 Esc（带本程序事件标记，捕获层放行）。Finder 等拖放源在
//! 拖动中收到 Esc 会取消拖动并让文件回到原处；此时物理左键仍按着，之后的抬起已被
//! 转发给对端，不会落在本机。

use std::path::PathBuf;

use ms_platform::DragBridge;
use ms_platform::synthetic::OWN_EVENT_MARKER;
use objc2_app_kit::{NSPasteboard, NSPasteboardNameDrag};

use crate::clipboard::files_on;

type CGEventRef = *mut std::ffi::c_void;
type CGEventSourceRef = *mut std::ffi::c_void;

/// kCGEventSourceStateHIDSystemState
const SOURCE_STATE_HID: u32 = 1;
/// kCGHIDEventTap
const POST_TAP_HID: u32 = 0;
/// kCGEventSourceUserData
const FIELD_SOURCE_USER_DATA: u32 = 42;
/// kVK_Escape
const VK_ESCAPE: u16 = 53;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceCreate(state_id: u32) -> CGEventSourceRef;
    fn CGEventCreateKeyboardEvent(
        source: CGEventSourceRef,
        keycode: u16,
        key_down: bool,
    ) -> CGEventRef;
    fn CGEventSetIntegerValueField(event: CGEventRef, field: u32, value: i64);
    fn CGEventPost(tap: u32, event: CGEventRef);
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: *const std::ffi::c_void);
}

pub struct MacDrag;

impl MacDrag {
    fn drag_pasteboard() -> objc2::rc::Retained<NSPasteboard> {
        // SAFETY: NSPasteboardNameDrag 是 AppKit 导出的不可变全局字符串常量，读取安全。
        let name = unsafe { NSPasteboardNameDrag };
        NSPasteboard::pasteboardWithName(name)
    }

    fn post_escape(down: bool) {
        // SAFETY: 事件源与事件均检查空指针后使用；事件 post 后立即释放，源用完释放。
        unsafe {
            let source = CGEventSourceCreate(SOURCE_STATE_HID);
            if source.is_null() {
                return;
            }
            let ev = CGEventCreateKeyboardEvent(source, VK_ESCAPE, down);
            if !ev.is_null() {
                CGEventSetIntegerValueField(ev, FIELD_SOURCE_USER_DATA, OWN_EVENT_MARKER as i64);
                CGEventPost(POST_TAP_HID, ev);
                CFRelease(ev as *const _);
            }
            CFRelease(source as *const _);
        }
    }
}

impl DragBridge for MacDrag {
    fn drag_change_count(&mut self) -> Option<u64> {
        Some(Self::drag_pasteboard().changeCount() as u64)
    }

    fn dragged_files(&mut self) -> Vec<PathBuf> {
        files_on(&Self::drag_pasteboard())
    }

    fn cancel_local_drag(&mut self) {
        Self::post_escape(true);
        Self::post_escape(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 需要图形会话（CI 无头环境可能拿不到 pasteboard 服务），本机手动跑。
    #[test]
    #[ignore = "需要 macOS 图形会话"]
    fn 拖放板可读_无拖放时文件为空或为上次残留() {
        let mut drag = MacDrag;
        assert!(drag.drag_change_count().is_some());
        let _ = drag.dragged_files();
    }
}
