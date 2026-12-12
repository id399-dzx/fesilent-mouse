//! T-102 验证：事件管道热路径零分配（DEVELOPMENT.md §6.2）。
//! 用计数分配器统计 push/pop 期间**测试线程自己**的堆分配次数，必须为 0。
//! 热路径全部在测试线程上执行；测试框架主线程同时打印输出等分配不属于热路径，
//! 曾让全进程计数偶发得到 3（F-1064），故只计本线程，其它线程的次数写进失败信息备查。

// 例外说明：实现 GlobalAlloc 必须 unsafe。这是测试夹具（不进发布产物），
// 每处 unsafe 均有 SAFETY 注释，不违反 SPEC §7"unsafe 仅平台 crate"的产品红线。
#![allow(unsafe_code)]
#![allow(clippy::unwrap_used)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

struct CountingAlloc;

/// 全进程分配次数（诊断用）。
static ALLOC_COUNT: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// 本线程分配次数。const 初始化的 Cell 不分配，可在分配器内部使用。
    static THREAD_ALLOCS: Cell<u64> = const { Cell::new(0) };
}

// SAFETY: 完全委托给 System 分配器，仅附加计数，不改变任何分配语义。
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        // 线程退出析构阶段取不到线程局部变量时忽略（不影响测试线程的计数）。
        let _ = THREAD_ALLOCS.try_with(|c| c.set(c.get() + 1));
        // SAFETY: 入参 layout 由调用方保证合法，直接转发。
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: ptr/layout 来自本分配器先前的 alloc，直接转发。
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static A: CountingAlloc = CountingAlloc;

#[test]
fn 热路径push_pop零分配() {
    // InputEvent 等价的 Copy 载荷（管道对 T 泛型，零分配性质与 T 无关，
    // 只要 T 本身不含堆数据——InputEvent 满足 Copy）
    #[derive(Clone, Copy)]
    struct Ev(#[allow(dead_code)] [u64; 4]); // 仅作占位载荷，模拟 InputEvent 的体积

    let (tx, rx) = ms_core::pipeline::event_pipe::<Ev>(1024);

    // 预热：让一次性懒初始化（消费线程注册等）发生在测量窗口外
    tx.push(Ev([0; 4]));
    rx.try_recv().unwrap();

    let before = THREAD_ALLOCS.with(Cell::get);
    let process_before = ALLOC_COUNT.load(Ordering::Relaxed);
    for i in 0..100_000u64 {
        assert!(tx.push(Ev([i; 4])));
        assert!(rx.try_recv().is_some());
    }
    let after = THREAD_ALLOCS.with(Cell::get);
    let process = ALLOC_COUNT.load(Ordering::Relaxed) - process_before;

    assert_eq!(
        after - before,
        0,
        "热路径出现了 {} 次堆分配（同期全进程 {} 次）",
        after - before,
        process
    );
}
