//! 跨屏拖放桥（T-508）macOS 侧。
//!
//! 源端：系统拖放共用一块命名 pasteboard（`NSPasteboardNameDrag`），拖动开始时源应用
//! 把被拖内容写进去、changeCount 递增，任何进程都可读。上层在按下左键时记下序号、
//! 穿越屏幕边缘时比较：变了且含文件，即「正拖着这些文件过边缘」。
//!
//! 目标端：松手处光标下最上层的普通窗口若属于 Finder，经 osascript 问 Finder 哪个窗口
//! 的范围包含该点并取其目录（首次会弹出「允许控制 Finder」授权）；没有窗口即桌面
//! （`~/Desktop`）；其它应用的窗口返回 `None`（上层落到默认接收目录）。
//!
//! 取消本机拖放：注入一次 Esc（带本程序事件标记，捕获层放行）。Finder 等拖放源在
//! 拖动中收到 Esc 会取消拖动并让文件回到原处；此时物理左键仍按着，之后的抬起已被
//! 转发给对端，不会落在本机。

use std::path::PathBuf;

use ms_platform::synthetic::OWN_EVENT_MARKER;
use ms_platform::{DragBridge, DropKind, DropTarget};
use objc2_app_kit::{NSPasteboard, NSPasteboardNameDrag};

use crate::clipboard::files_on;

type CGEventRef = *mut std::ffi::c_void;
type CFTypeRef = *const std::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CGRect {
    origin: CGPoint,
    size: CGPoint,
}

/// kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements
const WINDOW_LIST_ON_SCREEN: u32 = 1 | 16;
const CF_STRING_UTF8: u32 = 0x0800_0100;
const CF_NUMBER_SINT64: i32 = 4;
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
    fn CGEventCreateMouseEvent(
        source: CGEventSourceRef,
        mouse_type: u32,
        pos: CGPoint,
        button: u32,
    ) -> CGEventRef;
    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> CFTypeRef;
    fn CGRectMakeWithDictionaryRepresentation(dict: CFTypeRef, rect: *mut CGRect) -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: *const std::ffi::c_void);
    fn CFArrayGetCount(array: CFTypeRef) -> isize;
    fn CFArrayGetValueAtIndex(array: CFTypeRef, index: isize) -> CFTypeRef;
    fn CFDictionaryGetValue(dict: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
    fn CFStringCreateWithCString(
        alloc: CFTypeRef,
        s: *const std::ffi::c_char,
        encoding: u32,
    ) -> CFTypeRef;
    fn CFStringGetCString(
        s: CFTypeRef,
        buf: *mut std::ffi::c_char,
        size: isize,
        encoding: u32,
    ) -> bool;
    fn CFNumberGetValue(number: CFTypeRef, kind: i32, out: *mut std::ffi::c_void) -> bool;
    fn CFGetTypeID(cf: CFTypeRef) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFURLGetTypeID() -> usize;
    fn CFURLGetFileSystemRepresentation(
        url: CFTypeRef,
        resolve: bool,
        buf: *mut u8,
        len: isize,
    ) -> bool;
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCreateSystemWide() -> CFTypeRef;
    fn AXUIElementCopyElementAtPosition(app: CFTypeRef, x: f32, y: f32, out: *mut CFTypeRef)
    -> i32;
    fn AXUIElementCopyAttributeValue(
        element: CFTypeRef,
        attr: CFTypeRef,
        out: *mut CFTypeRef,
    ) -> i32;
}

/// 读 AX 属性（Copy 规则，调用方负责释放返回值）。
///
/// # Safety
/// element 为有效 AXUIElement。
unsafe fn ax_attr(element: CFTypeRef, name: &std::ffi::CStr) -> CFTypeRef {
    // SAFETY: 见函数约定；临时属性名 CFString 用完释放。
    unsafe {
        let key = CFStringCreateWithCString(std::ptr::null(), name.as_ptr(), CF_STRING_UTF8);
        if key.is_null() {
            return std::ptr::null();
        }
        let mut out: CFTypeRef = std::ptr::null();
        let err = AXUIElementCopyAttributeValue(element, key, &mut out);
        CFRelease(key);
        if err == 0 { out } else { std::ptr::null() }
    }
}

/// 把 AX 返回的 CFString / CFURL 转成路径候选（`base` 为当前目录，名字拼在其下）。
///
/// # Safety
/// value 为有效 CF 对象（调用方之后释放）。
unsafe fn path_from_value(value: CFTypeRef, base: &std::path::Path) -> Option<PathBuf> {
    // SAFETY: 见函数约定；按类型 ID 分支读取，缓冲区长度足够。
    unsafe {
        let kind = CFGetTypeID(value);
        if kind == CFURLGetTypeID() {
            let mut buf = [0u8; 1024];
            if CFURLGetFileSystemRepresentation(value, true, buf.as_mut_ptr(), buf.len() as isize) {
                let len = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
                return Some(PathBuf::from(
                    String::from_utf8_lossy(&buf[..len]).into_owned(),
                ));
            }
        } else if kind == CFStringGetTypeID() {
            let mut buf = [0 as std::ffi::c_char; 1024];
            if CFStringGetCString(value, buf.as_mut_ptr(), buf.len() as isize, CF_STRING_UTF8) {
                let name = std::ffi::CStr::from_ptr(buf.as_ptr())
                    .to_string_lossy()
                    .into_owned();
                let name = name.trim();
                if !name.is_empty() && !name.contains('/') {
                    return Some(base.join(name));
                }
            }
        }
        None
    }
}

/// 光标正落在 Finder 里某个子文件夹图标上时返回该子文件夹：AX 命中点下元素，沿父元素
/// 往上找 AXURL / AXFilename / AXTitle / AXValue，得到已存在且不同于当前目录的目录即是。
fn item_dir_at(p: CGPoint, base: &std::path::Path) -> Option<PathBuf> {
    // SAFETY: AX 对象均按 Copy/Create 规则获取并在用完后释放；只读属性。
    unsafe {
        let system = AXUIElementCreateSystemWide();
        if system.is_null() {
            return None;
        }
        let mut element: CFTypeRef = std::ptr::null();
        let err = AXUIElementCopyElementAtPosition(system, p.x as f32, p.y as f32, &mut element);
        CFRelease(system);
        if err != 0 || element.is_null() {
            return None;
        }
        let mut found = None;
        for _ in 0..5 {
            for attr in [c"AXURL", c"AXFilename", c"AXTitle", c"AXValue"] {
                let value = ax_attr(element, attr);
                if value.is_null() {
                    continue;
                }
                let candidate = path_from_value(value, base);
                CFRelease(value);
                if let Some(dir) = candidate.filter(|d| d.is_dir() && d.as_path() != base) {
                    found = Some(dir);
                    break;
                }
            }
            if found.is_some() {
                break;
            }
            let parent = ax_attr(element, c"AXParent");
            CFRelease(element);
            if parent.is_null() {
                return None;
            }
            element = parent;
        }
        CFRelease(element);
        found
    }
}

/// 落地后让 Finder 选中文件；桌面上同时摆到 `place`（全局坐标，左上原点）。
fn finder_select(file: &std::path::Path, place: Option<(f64, f64)>) {
    const SCRIPT: &str = r#"on run argv
set f to POSIX file (item 1 of argv) as alias
tell application "Finder"
if (item 2 of argv) is not "" then
try
set desktop position of f to {(item 2 of argv) as integer, (item 3 of argv) as integer}
end try
end if
try
select f
end try
end tell
end run"#;
    let (x, y) = place.map_or((String::new(), String::new()), |(x, y)| {
        ((x as i64).to_string(), (y as i64).to_string())
    });
    // 新文件要等 Finder 收到变更通知才出现在视图里。
    std::thread::sleep(std::time::Duration::from_millis(250));
    let child = std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(SCRIPT)
        .arg(file.as_os_str())
        .arg(x)
        .arg(y)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Ok(mut child) = child {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while std::time::Instant::now() < deadline {
            if matches!(child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// 桌面上多个文件依次错开的距离（逻辑点）。
const DESKTOP_SPREAD: f64 = 90.0;

/// 光标下最上层普通窗口的归属。
#[derive(Debug, PartialEq, Eq)]
enum UnderCursor {
    /// 没有普通窗口：桌面。
    Desktop,
    Finder,
    Other,
}

/// 读字典里的整数/字符串值（键为 C 字符串）。
///
/// # Safety
/// dict 为有效 CFDictionary。
unsafe fn dict_value(dict: CFTypeRef, key: &std::ffi::CStr) -> CFTypeRef {
    // SAFETY: 见函数约定；临时 CFString 用完释放。
    unsafe {
        let k = CFStringCreateWithCString(std::ptr::null(), key.as_ptr(), CF_STRING_UTF8);
        if k.is_null() {
            return std::ptr::null();
        }
        let v = CFDictionaryGetValue(dict, k);
        CFRelease(k);
        v
    }
}

/// # Safety
/// dict 为有效 CFDictionary。
unsafe fn dict_i64(dict: CFTypeRef, key: &std::ffi::CStr) -> Option<i64> {
    // SAFETY: 见函数约定。
    unsafe {
        let v = dict_value(dict, key);
        let mut out = 0i64;
        (!v.is_null() && CFNumberGetValue(v, CF_NUMBER_SINT64, (&mut out as *mut i64).cast()))
            .then_some(out)
    }
}

/// # Safety
/// dict 为有效 CFDictionary。
unsafe fn dict_string(dict: CFTypeRef, key: &std::ffi::CStr) -> Option<String> {
    // SAFETY: 见函数约定；缓冲区足够，失败返回 None。
    unsafe {
        let v = dict_value(dict, key);
        if v.is_null() {
            return None;
        }
        let mut buf = [0 as std::ffi::c_char; 256];
        CFStringGetCString(v, buf.as_mut_ptr(), buf.len() as isize, CF_STRING_UTF8).then(|| {
            std::ffi::CStr::from_ptr(buf.as_ptr())
                .to_string_lossy()
                .into_owned()
        })
    }
}

fn cursor_location() -> Option<CGPoint> {
    crate::window::cursor_position().map(|(x, y)| CGPoint { x, y })
}

fn window_under(p: CGPoint) -> UnderCursor {
    let own_pid = i64::from(std::process::id());
    // SAFETY: 窗口列表为 Copy 规则返回的 CFArray，遍历只读、结束释放；元素为 CFDictionary。
    unsafe {
        let list = CGWindowListCopyWindowInfo(WINDOW_LIST_ON_SCREEN, 0);
        if list.is_null() {
            return UnderCursor::Other;
        }
        let mut result = UnderCursor::Desktop;
        for i in 0..CFArrayGetCount(list) {
            let w = CFArrayGetValueAtIndex(list, i);
            if dict_i64(w, c"kCGWindowLayer") != Some(0)
                || dict_i64(w, c"kCGWindowOwnerPID") == Some(own_pid)
            {
                continue;
            }
            let bounds = dict_value(w, c"kCGWindowBounds");
            let mut r = CGRect::default();
            if bounds.is_null() || !CGRectMakeWithDictionaryRepresentation(bounds, &mut r) {
                continue;
            }
            let inside = p.x >= r.origin.x
                && p.x < r.origin.x + r.size.x
                && p.y >= r.origin.y
                && p.y < r.origin.y + r.size.y;
            if inside {
                result = if dict_string(w, c"kCGWindowOwnerName").as_deref() == Some("Finder") {
                    UnderCursor::Finder
                } else {
                    UnderCursor::Other
                };
                break;
            }
        }
        CFRelease(list);
        result
    }
}

/// 问 Finder：哪个窗口（前到后）的范围包含该点，返回其目录。
fn finder_folder_at(p: CGPoint) -> Option<PathBuf> {
    const SCRIPT: &str = r#"on run argv
set x to (item 1 of argv) as integer
set y to (item 2 of argv) as integer
tell application "Finder"
repeat with w in Finder windows
try
set b to bounds of w
if x ≥ item 1 of b and x ≤ item 3 of b and y ≥ item 2 of b and y ≤ item 4 of b then
return POSIX path of (target of w as alias)
end if
end try
end repeat
end tell
return ""
end run"#;
    let mut child = std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(SCRIPT)
        .arg((p.x as i64).to_string())
        .arg((p.y as i64).to_string())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    // 首次授权弹窗会让 osascript 等待用户；超时放弃（文件落默认目录）。
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut out = String::new();
    use std::io::Read;
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    let path = out.trim();
    (!path.is_empty()).then(|| PathBuf::from(path))
}

pub struct MacDrag;

/// UI 注册的「接住拖放」回调：把接收窗口移到光标下并注入拖动+抬起。返回是否已受理。
type Catcher = Box<dyn Fn() -> bool + Send + Sync>;

fn catcher() -> std::sync::MutexGuard<'static, Option<Catcher>> {
    static CATCHER: std::sync::Mutex<Option<Catcher>> = std::sync::Mutex::new(None);
    CATCHER.lock().unwrap_or_else(|e| e.into_inner())
}

/// UI 启动时注册接收窗口（主线程会在回调发出的事件里处理）。
pub fn set_drop_catcher(catch: Option<Catcher>) {
    *catcher() = catch;
}

/// kCGEventLeftMouseUp / kCGEventLeftMouseDragged / kCGMouseButtonLeft
const EV_LEFT_UP: u32 = 2;
const EV_LEFT_DRAGGED: u32 = 6;
const MOUSE_LEFT: u32 = 0;

fn post_mouse(etype: u32, at: CGPoint) {
    // SAFETY: 事件源与事件均检查空指针后使用；事件 post 后立即释放，源用完释放。
    unsafe {
        let source = CGEventSourceCreate(SOURCE_STATE_HID);
        if source.is_null() {
            return;
        }
        let ev = CGEventCreateMouseEvent(source, etype, at, MOUSE_LEFT);
        if !ev.is_null() {
            CGEventSetIntegerValueField(ev, FIELD_SOURCE_USER_DATA, OWN_EVENT_MARKER as i64);
            CGEventPost(POST_TAP_HID, ev);
            CFRelease(ev as *const _);
        }
        CFRelease(source as *const _);
    }
}

/// 在 `(x, y)`（全局点坐标，左上原点）注入一次左键拖动：拖放会话据此更新落点窗口。
pub fn post_drag_to(x: f64, y: f64) {
    post_mouse(EV_LEFT_DRAGGED, CGPoint { x, y });
}

/// 在 `(x, y)` 注入左键抬起：拖放在此处落下。
pub fn post_left_up(x: f64, y: f64) {
    post_mouse(EV_LEFT_UP, CGPoint { x, y });
}

/// 接收窗口没接住时的退路：Esc 取消拖放，再抬起左键。
pub fn abort_held_drag() {
    MacDrag::post_escape(true);
    MacDrag::post_escape(false);
    if let Some((x, y)) = crate::window::cursor_position() {
        post_mouse(EV_LEFT_UP, CGPoint { x, y });
    }
}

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
        // 后台线程没有自动释放池，不包起来临时对象会一直堆积。
        objc2::rc::autoreleasepool(|_| files_on(&Self::drag_pasteboard()))
    }

    fn cancel_local_drag(&mut self) -> bool {
        // 有 UI 的接收窗口：交给它「接住」拖放（不弹回），左键由它抬起。
        if let Some(catch) = catcher().as_ref()
            && catch()
        {
            return true;
        }
        Self::post_escape(true);
        Self::post_escape(false);
        false
    }

    fn drop_target_at_cursor(&mut self) -> Option<DropTarget> {
        let p = cursor_location()?;
        let (folder, kind) = match window_under(p) {
            UnderCursor::Desktop => (
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Desktop"))?,
                DropKind::Desktop,
            ),
            UnderCursor::Finder => (finder_folder_at(p)?, DropKind::FolderWindow),
            UnderCursor::Other => return None,
        };
        let point = (p.x, p.y);
        if let Some(sub) = item_dir_at(p, &folder) {
            return Some(DropTarget {
                folder: sub,
                kind: DropKind::Subfolder,
                point,
                window: 0,
            });
        }
        Some(DropTarget {
            folder,
            kind,
            point,
            window: 0,
        })
    }

    fn after_drop(&mut self, file: &std::path::Path, target: &DropTarget, index: usize) {
        match target.kind {
            DropKind::Subfolder => {}
            DropKind::FolderWindow => finder_select(file, None),
            DropKind::Desktop => finder_select(
                file,
                Some((
                    target.point.0 + DESKTOP_SPREAD * index as f64,
                    target.point.1,
                )),
            ),
        }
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

#[cfg(test)]
mod target_tests {
    use super::*;

    /// 本机手动跑：打印系统拖放板上一次拖放留下的类型。
    #[test]
    #[ignore = "需要 macOS 图形会话"]
    fn 打印拖放板类型() {
        let pb = MacDrag::drag_pasteboard();
        let types: Vec<String> = pb
            .types()
            .map(|t| t.iter().map(|s| s.to_string()).collect())
            .unwrap_or_default();
        println!("drag pasteboard types={types:?}");
    }

    /// 本机手动跑：打印光标下的落点（Finder 窗口目录 / 桌面 / None）。
    #[test]
    #[ignore = "需要 macOS 图形会话与 Finder 自动化授权"]
    fn 打印光标下落点() {
        let p = cursor_location().unwrap_or_default();
        println!(
            "cursor=({}, {}) under={:?} folder={:?}",
            p.x,
            p.y,
            window_under(p),
            MacDrag.drop_target_at_cursor()
        );
    }
}
