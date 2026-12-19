//! 后台线程的自动释放池回收（F-1078）。
//!
//! AppKit / CoreFoundation 的很多调用会返回「自动释放」的临时对象，要等所在线程的自动释放池
//! 排空才真正释放。主线程每轮事件循环会排空一次；自己起的后台线程没有事件循环，
//! 这些对象会一直堆到线程退出。互控主循环所在线程每 700ms 查一次前台应用、切换时读剪贴板，
//! 实测 42 小时堆了 75 万个对象（约 270 MB）。主循环定期调用 [`drain_thread_pool`] 回收。

use std::cell::Cell;
use std::ffi::c_void;

unsafe extern "C" {
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(token: *mut c_void);
}

thread_local! {
    static POOL: Cell<*mut c_void> = const { Cell::new(std::ptr::null_mut()) };
}

/// 释放本线程自上次调用以来积累的自动释放对象，并开始新一轮收集。首次调用只开始收集。
///
/// 只能在「循环顶层」调用：调用时本线程不能处在任何 `autoreleasepool` 作用域内，
/// 也不能还拿着上一轮得到的、未 retain 的 Objective-C 对象指针（它们会在这里被释放）。
pub fn drain_thread_pool() {
    POOL.with(|pool| {
        let old = pool.get();
        // SAFETY: old 要么为空，要么是本线程上一次调用时 push 得到、尚未 pop 的池标记；
        // 按上面的约定此刻没有更内层的池，pop 后立即 push 新池，标记只存于本线程的 TLS。
        unsafe {
            if !old.is_null() {
                objc_autoreleasePoolPop(old);
            }
            pool.set(objc_autoreleasePoolPush());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::drain_thread_pool;
    use objc2::rc::{Retained, Weak};
    use objc2::runtime::NSObject;

    #[test]
    fn 后台线程排空后_自动释放对象被回收() {
        let worker = std::thread::spawn(|| {
            drain_thread_pool();
            let obj = NSObject::new();
            let weak = Weak::from_retained(&obj);
            let _ = Retained::autorelease_ptr(obj);
            assert!(weak.load().is_some(), "排空前对象应仍由自动释放池持有");
            drain_thread_pool();
            assert!(weak.load().is_none(), "排空后自动释放对象应已释放");
        });
        assert!(worker.join().is_ok(), "线程不应崩溃");
    }
}
