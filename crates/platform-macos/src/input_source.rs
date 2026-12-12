//! 中英输入法切换（F-1062）：Windows 键盘控制 Mac 时，单按 Shift 在当前中文输入法与 ABC 之间切换。
//!
//! 不注入快捷键（Ctrl+空格是系统符号热键，macOS 可能过滤合成事件，见 TECH-REVIEW B-9），
//! 直接调用 Text Input Sources 接口选择输入源。该接口不需要辅助功能权限，但 macOS 要求在
//! 主线程调用，所以注入线程只投递到主队列，实际切换在主线程执行。
//! 无界面的开发模式（`--headless` 等）主线程不跑事件循环，投递不会执行：日志里只有「请求切换」
//! 没有「已切换」即属此情况。

use std::cell::Cell;
use std::ffi::{CStr, c_char, c_void};

type CFTypeRef = *const c_void;
type CFStringRef = *const c_void;
type CFArrayRef = *const c_void;
type TISInputSourceRef = *const c_void;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn TISCopyCurrentKeyboardInputSource() -> TISInputSourceRef;
    fn TISCopyCurrentASCIICapableKeyboardLayoutInputSource() -> TISInputSourceRef;
    fn TISCreateInputSourceList(properties: CFTypeRef, include_all_installed: u8) -> CFArrayRef;
    fn TISGetInputSourceProperty(source: TISInputSourceRef, key: CFStringRef) -> CFTypeRef;
    fn TISSelectInputSource(source: TISInputSourceRef) -> i32;
    static kTISPropertyInputSourceID: CFStringRef;
    static kTISPropertyInputSourceType: CFStringRef;
    static kTISPropertyInputSourceCategory: CFStringRef;
    static kTISPropertyInputSourceIsSelectCapable: CFStringRef;
    static kTISTypeKeyboardLayout: CFStringRef;
    static kTISCategoryKeyboardInputSource: CFStringRef;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
    fn CFRelease(cf: CFTypeRef);
    fn CFEqual(a: CFTypeRef, b: CFTypeRef) -> u8;
    fn CFArrayGetCount(array: CFArrayRef) -> isize;
    fn CFArrayGetValueAtIndex(array: CFArrayRef, index: isize) -> CFTypeRef;
    fn CFBooleanGetValue(boolean: CFTypeRef) -> u8;
    fn CFStringGetCString(s: CFStringRef, buf: *mut c_char, size: isize, encoding: u32) -> bool;
}

#[link(name = "System", kind = "dylib")]
unsafe extern "C" {
    static _dispatch_main_q: c_void;
    fn dispatch_async_f(
        queue: *const c_void,
        context: *mut c_void,
        work: extern "C" fn(*mut c_void),
    );
}

const UTF8: u32 = 0x0800_0100;

thread_local! {
    /// 上次切到 ABC 之前所用的中文输入法（已 retain；只在主线程读写）。
    static REMEMBERED: Cell<TISInputSourceRef> = const { Cell::new(std::ptr::null()) };
}

/// 请求切换一次中英输入法（任意线程可调用，立即返回）。
pub fn request_toggle() {
    extern "C" fn run(_: *mut c_void) {
        toggle_on_main();
    }
    // SAFETY: _dispatch_main_q 是 libdispatch 导出的主队列对象（即 dispatch_get_main_queue()），
    // 回调不使用 context；主线程运行 AppKit 事件循环，会执行主队列任务。
    unsafe { dispatch_async_f(&raw const _dispatch_main_q, std::ptr::null_mut(), run) };
}

fn toggle_on_main() {
    // SAFETY: 本函数只经主队列在主线程执行。各 Copy/Create 返回的对象按 CF 规则在末尾释放；
    // Get 返回的属性不归调用方所有、不释放；REMEMBERED 持有的对象另外 retain。
    unsafe {
        let current = TISCopyCurrentKeyboardInputSource();
        if current.is_null() {
            tracing::warn!(target: "mouseshare::mac", "切换输入法失败：读不到当前输入法");
            return;
        }
        let from = source_id(current);
        let target = if is_layout(current) {
            // 当前是英文布局（ABC）：切回上次用的中文输入法，没有记录时取第一个启用的输入法。
            let remembered = REMEMBERED.with(Cell::get);
            if remembered.is_null() {
                first_input_method()
            } else {
                CFRetain(remembered)
            }
        } else {
            // 当前是中文等输入法：记住它，再切到系统当前的英文布局。
            CFRetain(current);
            let old = REMEMBERED.with(|r| r.replace(current));
            if !old.is_null() {
                CFRelease(old);
            }
            TISCopyCurrentASCIICapableKeyboardLayoutInputSource()
        };
        if target.is_null() {
            tracing::warn!(target: "mouseshare::mac", from = %from, "切换输入法失败：没有可切换的另一个输入法（系统设置→键盘→输入法里需同时启用中文和 ABC）");
        } else {
            let to = source_id(target);
            let status = TISSelectInputSource(target);
            if status == 0 {
                tracing::info!(target: "mouseshare::mac", from = %from, to = %to, "单按 Shift 已切换输入法");
            } else {
                tracing::warn!(target: "mouseshare::mac", from = %from, to = %to, status, "切换输入法失败：系统拒绝选择该输入法");
            }
            CFRelease(target);
        }
        CFRelease(current);
    }
}

/// 第一个已启用、可选择、属于键盘类但不是键盘布局的输入源（即输入法）。返回已 retain 的对象。
///
/// # Safety
/// 须在主线程调用。
unsafe fn first_input_method() -> TISInputSourceRef {
    // SAFETY: 列表由 Create 返回并在末尾释放；元素在列表释放前 retain 后才返回。
    unsafe {
        let list = TISCreateInputSourceList(std::ptr::null(), 0);
        if list.is_null() {
            return std::ptr::null();
        }
        let mut found = std::ptr::null();
        for i in 0..CFArrayGetCount(list) {
            let source = CFArrayGetValueAtIndex(list, i);
            let category = TISGetInputSourceProperty(source, kTISPropertyInputSourceCategory);
            let selectable =
                TISGetInputSourceProperty(source, kTISPropertyInputSourceIsSelectCapable);
            if !category.is_null()
                && CFEqual(category, kTISCategoryKeyboardInputSource) != 0
                && !selectable.is_null()
                && CFBooleanGetValue(selectable) != 0
                && !is_layout(source)
            {
                found = CFRetain(source);
                break;
            }
        }
        CFRelease(list);
        found
    }
}

/// # Safety
/// `source` 须为有效的输入源对象。
unsafe fn is_layout(source: TISInputSourceRef) -> bool {
    // SAFETY: 由调用方保证 source 有效；属性对象不归调用方所有。
    unsafe {
        let kind = TISGetInputSourceProperty(source, kTISPropertyInputSourceType);
        !kind.is_null() && CFEqual(kind, kTISTypeKeyboardLayout) != 0
    }
}

/// # Safety
/// `source` 须为有效的输入源对象。
unsafe fn source_id(source: TISInputSourceRef) -> String {
    let mut buf = [0 as c_char; 256];
    // SAFETY: 由调用方保证 source 有效；缓冲区长度如实传入，成功时以 NUL 结尾。
    unsafe {
        let id = TISGetInputSourceProperty(source, kTISPropertyInputSourceID);
        if id.is_null() || !CFStringGetCString(id, buf.as_mut_ptr(), buf.len() as isize, UTF8) {
            return "?".into();
        }
        CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned()
    }
}
