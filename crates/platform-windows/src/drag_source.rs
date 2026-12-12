//! 跨屏拖放桥（T-508）Windows 源端：识别「正拖着哪些文件」。
//!
//! Windows 没有可读的全局拖放板。做法：左键按下（本机物理或对端注入）后，若光标确实
//! 在拖动（离开按下点 8px 以上、且按下点不在屏幕边缘），在虚拟屏幕四条边各放一条 2px、
//! 近乎透明（alpha 1）的置顶「接收条」，注册为 OLE 拖放目标。用户把文件拖到边缘时
//! 先经过接收条，`DragEnter` 从 `IDataObject` 读出 `CF_HDROP` 文件列表并记一个代数；
//! 上层比较代数即知「按下之后拖着文件到了边缘」。松开左键或穿越后立即收起接收条。
//!
//! 穿越后不再用 Esc 取消（会播放「弹回原处」动画，像是失败了）：把光标临时移回接收条、
//! 注入一次左键抬起，让源应用把这次拖放当作「已被接收（复制）」正常结束——接收条不做
//! 任何文件操作，原文件不动。期间捕获钩子暂停「拉回中心」，结束后恢复光标；超时退回 Esc。
//!
//! 接收条在专用 STA 线程上创建并跑消息循环（OLE 拖放目标的要求）。`IDropTarget` 手写
//! vtable 实现（避免为 `implement` 宏引入 windows-core 直接依赖），对象常驻不释放。
//! **真机验证归 H-2**（AI 无法在本机运行 Windows OLE 拖放）。

#![cfg(target_os = "windows")]

use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use ms_platform::synthetic::OWN_EVENT_MARKER;
use windows::Win32::Foundation::{
    COLORREF, E_NOINTERFACE, E_POINTER, HGLOBAL, HWND, LPARAM, LRESULT, POINT, POINTL, S_OK, WPARAM,
};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::{
    DROPEFFECT_COPY, DROPEFFECT_NONE, IDropTarget, OleInitialize, RegisterDragDrop,
    ReleaseStgMedium,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTUP, MOUSEINPUT, SendInput, VK_ESCAPE, VK_LBUTTON,
};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics,
    HWND_TOPMOST, KillTimer, LWA_ALPHA, MSG, PostMessageW, RegisterClassExW, SM_CXVIRTUALSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_HIDEWINDOW, SWP_NOACTIVATE,
    SWP_SHOWWINDOW, SetCursorPos, SetLayeredWindowAttributes, SetTimer, SetWindowPos,
    TranslateMessage, WM_APP, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{GUID, HRESULT, Interface, PCWSTR, w};

/// 接收条厚度（物理像素；进程为 Per-Monitor v2 DPI 感知）。
const STRIP: i32 = 2;
/// 按下后光标移动超过此距离才视为拖动并放出接收条，普通点击不受影响。
const DRAG_THRESHOLD: i32 = 8;
/// 按下点离屏幕边缘小于此距离时不放接收条（避免抢走边缘按钮如开始菜单的抬起）。
const EDGE_MARGIN: i32 = 24;
const TIMER_ID: usize = 1;
const TIMER_COMPLETE: usize = 2;
const WM_ARM: u32 = WM_APP + 1;
const WM_DISARM: u32 = WM_APP + 2;
/// 把拖放「放」到接收条上结束它。
const WM_COMPLETE: u32 = WM_APP + 3;
/// 接收条已收到 Drop：恢复光标、收起接收条。
const WM_FINISH: u32 = WM_APP + 4;
/// 等待 Drop 的上限；超时退回 Esc 取消。
const COMPLETE_TIMEOUT_MS: u32 = 500;
const CF_HDROP: u16 = 15;

/// 接收条读到的文件与代数（每次 DragEnter 读到文件 +1）。
struct Captured {
    files: Vec<PathBuf>,
}

static CAPTURED: Mutex<Captured> = Mutex::new(Captured { files: Vec::new() });
static GENERATION: AtomicU64 = AtomicU64::new(0);
/// 最近一次拖放经过接收条的位置（屏幕坐标打包，0 = 无）。
static LAST_POINT: AtomicU64 = AtomicU64::new(0);
/// 正在把拖放放到接收条上（`cancel()` 同步置位）：捕获钩子暂停拉回中心，Drop 报「已复制」。
static HOLD_CURSOR: AtomicBool = AtomicBool::new(false);
/// 本次结束中接收条已收到 Drop（可能早于 WM_COMPLETE 被处理：对端注入的左键抬起先到）。
static DROPPED: AtomicBool = AtomicBool::new(false);

fn pack(x: i32, y: i32) -> u64 {
    // 加 1 以区分「无」（0）：坐标 (0,0) 也是合法位置。
    ((u64::from(x as u32) << 32) | u64::from(y as u32)).wrapping_add(1)
}

fn unpack(v: u64) -> POINT {
    let v = v.wrapping_sub(1);
    POINT {
        x: (v >> 32) as u32 as i32,
        y: v as u32 as i32,
    }
}

/// 捕获钩子查询：是否暂停「拉回中心」。
pub fn holding_cursor() -> bool {
    HOLD_CURSOR.load(Ordering::Acquire)
}
/// 接收条线程的控制窗口（0 = 尚未就绪或创建失败）。
static CONTROL: AtomicIsize = AtomicIsize::new(0);

fn lock_captured() -> std::sync::MutexGuard<'static, Captured> {
    CAPTURED.lock().unwrap_or_else(|e| e.into_inner())
}

/// 启动接收条线程（首次调用时，进程内只一次）。
fn ensure_thread() -> Option<HWND> {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("fesilent-drag-strip".into())
            .spawn(move || strip_thread(tx));
        if spawned.is_ok() {
            let _ = rx.recv_timeout(std::time::Duration::from_secs(2));
        }
    });
    let raw = CONTROL.load(Ordering::Acquire);
    (raw != 0).then_some(HWND(raw as *mut c_void))
}

/// 按下左键时调用（armed=true）；抬起/穿越时 false。
pub fn set_armed(armed: bool) {
    let Some(control) = ensure_thread() else {
        return;
    };
    let msg = if armed { WM_ARM } else { WM_DISARM };
    // SAFETY: control 为接收条线程创建的有效窗口；PostMessageW 只投递消息，不同步等待。
    let _ = unsafe { PostMessageW(Some(control), msg, WPARAM(0), LPARAM(0)) };
}

pub fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

pub fn files() -> Vec<PathBuf> {
    lock_captured().files.clone()
}

/// 结束源应用的拖放：优先放到接收条上（不弹回），做不到再 Esc 取消。
pub fn cancel() {
    DROPPED.store(false, Ordering::Release);
    HOLD_CURSOR.store(true, Ordering::Release);
    match ensure_thread() {
        // SAFETY: control 为接收条线程创建的有效窗口；只投递消息。
        Some(control) => unsafe {
            let _ = PostMessageW(Some(control), WM_COMPLETE, WPARAM(0), LPARAM(0));
        },
        None => {
            HOLD_CURSOR.store(false, Ordering::Release);
            press_escape();
        }
    }
}

/// 注入 Esc（带本程序标记）：DoDragDrop 收到即取消拖放。
fn press_escape() {
    let key = |up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_ESCAPE,
                wScan: 0,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: OWN_EVENT_MARKER as usize,
            },
        },
    };
    let inputs = [key(false), key(true)];
    // SAFETY: inputs 为栈上有效的 INPUT 数组，长度与 cbsize 一致；带本程序标记，捕获钩子放行。
    unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
}

/// 注入一次左键抬起（带本程序标记，捕获钩子放行）。
fn release_left() {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_LEFTUP,
                time: 0,
                dwExtraInfo: OWN_EVENT_MARKER as usize,
            },
        },
    };
    // SAFETY: 单个有效 INPUT，cbsize 与结构一致；带本程序标记。
    unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
}

// ── 接收条线程 ──

/// 窗口句柄存为整数（HWND 含裸指针、不是 Send），用时还原。
struct StripWindows {
    strips: [isize; 4],
    press: Option<POINT>,
    /// 正在把拖放放到接收条上：完成后要把光标恢复到的位置。
    completing: Option<POINT>,
    /// 接收条当前是否显示。
    shown: bool,
}

fn hwnds(raw: &[isize; 4]) -> [HWND; 4] {
    raw.map(|h| HWND(h as *mut c_void))
}

static STRIPS: Mutex<Option<StripWindows>> = Mutex::new(None);

fn strip_thread(ready: std::sync::mpsc::Sender<()>) {
    // SAFETY: 本线程专用于 OLE 拖放目标，以 STA 初始化，进程生命周期内不反初始化。
    if unsafe { OleInitialize(None) }.is_err() {
        let _ = ready.send(());
        return;
    }
    // SAFETY: 取本模块句柄；类名与窗口过程均为 'static。
    let created = unsafe { create_windows() };
    let _ = ready.send(());
    if !created {
        return;
    }
    let mut msg = MSG::default();
    // SAFETY: 标准消息循环，msg 为有效可写缓冲区。
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// # Safety
/// 只在接收条线程（已 OleInitialize）上调用。
unsafe fn create_windows() -> bool {
    // SAFETY: 见函数约定；所有句柄检查后使用。
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return false;
        };
        let class = w!("FesilentDragStrip");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: module.into(),
            lpszClassName: class,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            return false;
        }
        let make = |ex| {
            CreateWindowExW(
                ex,
                class,
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(module.into()),
                None,
            )
        };
        let Ok(control) = make(WS_EX_TOOLWINDOW) else {
            return false;
        };
        let mut strips = [0isize; 4];
        let target = drop_target();
        for slot in &mut strips {
            let Ok(hwnd) =
                make(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED)
            else {
                return false;
            };
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 1, LWA_ALPHA);
            if RegisterDragDrop(hwnd, &*target).is_err() {
                return false;
            }
            *slot = hwnd.0 as isize;
        }
        *STRIPS.lock().unwrap_or_else(|e| e.into_inner()) = Some(StripWindows {
            strips,
            press: None,
            completing: None,
            shown: false,
        });
        CONTROL.store(control.0 as isize, Ordering::Release);
        true
    }
}

fn virtual_screen() -> (i32, i32, i32, i32) {
    // SAFETY: GetSystemMetrics 只读系统度量。
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

fn cursor() -> Option<POINT> {
    let mut pt = POINT::default();
    // SAFETY: pt 为有效可写的栈变量。
    unsafe { GetCursorPos(&mut pt) }.ok().map(|()| pt)
}

fn near_edge(pt: POINT) -> bool {
    let (x, y, w, h) = virtual_screen();
    pt.x - x < EDGE_MARGIN
        || x + w - pt.x <= EDGE_MARGIN
        || pt.y - y < EDGE_MARGIN
        || y + h - pt.y <= EDGE_MARGIN
}

/// # Safety
/// 只在接收条线程上调用；hwnd 为本模块创建的窗口。
unsafe fn show_strips(strips: &[HWND; 4]) {
    let (x, y, w, h) = virtual_screen();
    let rects = [
        (x, y, STRIP, h),
        (x + w - STRIP, y, STRIP, h),
        (x, y, w, STRIP),
        (x, y + h - STRIP, w, STRIP),
    ];
    for (hwnd, (rx, ry, rw, rh)) in strips.iter().zip(rects) {
        // SAFETY: 见函数约定。
        let _ = unsafe {
            SetWindowPos(
                *hwnd,
                Some(HWND_TOPMOST),
                rx,
                ry,
                rw,
                rh,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        };
    }
}

/// # Safety
/// 同上。
unsafe fn hide_strips(strips: &[HWND; 4]) {
    for hwnd in strips {
        // SAFETY: 见函数约定。
        let _ = unsafe { SetWindowPos(*hwnd, None, 0, 0, 1, 1, SWP_NOACTIVATE | SWP_HIDEWINDOW) };
    }
}

/// 窗口过程里对接收条要做的事；先在锁内决定，**释放锁后**再操作窗口——SetWindowPos
/// 会同步向本线程窗口发消息、重入本过程，持锁调用会死锁。
enum StripAction {
    None,
    StartTimer,
    Show([isize; 4]),
    Hide([isize; 4]),
    /// 把光标移到接收条（该点）并抬起左键。
    Complete(POINT),
    /// 结束（Drop 已到或超时）：恢复光标（若移过）、收起接收条；`escape` 为超时退回 Esc。
    Finish {
        restore: Option<POINT>,
        strips: [isize; 4],
        escape: bool,
    },
    /// 不在拖放中：直接 Esc 并收起接收条。
    Escape([isize; 4]),
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let timer = msg == WM_TIMER && (wparam.0 == TIMER_ID || wparam.0 == TIMER_COMPLETE);
    if !matches!(msg, WM_ARM | WM_DISARM | WM_COMPLETE | WM_FINISH) && !timer {
        // SAFETY: 未处理的消息交给系统默认处理。
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let action = {
        let mut guard = STRIPS.lock().unwrap_or_else(|e| e.into_inner());
        let Some(state) = guard.as_mut() else {
            return LRESULT(0);
        };
        match msg {
            WM_ARM => {
                // 记下按下点，定时检查是否真的在拖动（普通点击不放接收条）。
                state.press = cursor().filter(|pt| !near_edge(*pt));
                if state.press.is_some() {
                    StripAction::StartTimer
                } else {
                    StripAction::None
                }
            }
            // 正在把拖放放到接收条上：接收条要留到 Drop 到达。
            WM_DISARM if state.completing.is_some() => StripAction::None,
            WM_DISARM => {
                state.press = None;
                state.shown = false;
                StripAction::Hide(state.strips)
            }
            // 对端注入的左键抬起已先把拖放落到接收条上：直接收尾。
            WM_COMPLETE if DROPPED.load(Ordering::Acquire) => {
                state.press = None;
                state.shown = false;
                StripAction::Finish {
                    restore: None,
                    strips: state.strips,
                    escape: false,
                }
            }
            WM_COMPLETE => {
                let last = LAST_POINT.load(Ordering::Acquire);
                match (state.shown && last != 0, cursor()) {
                    (true, Some(now)) => {
                        state.completing = Some(now);
                        StripAction::Complete(unpack(last))
                    }
                    _ => {
                        state.press = None;
                        state.shown = false;
                        StripAction::Escape(state.strips)
                    }
                }
            }
            _ if msg == WM_FINISH || wparam.0 == TIMER_COMPLETE => {
                // WM_COMPLETE 尚未处理（Drop 先到）时由它收尾，这里不动。
                let Some(restore) = state.completing.take() else {
                    return LRESULT(0);
                };
                state.press = None;
                state.shown = false;
                StripAction::Finish {
                    restore: Some(restore),
                    strips: state.strips,
                    escape: !DROPPED.load(Ordering::Acquire),
                }
            }
            _ => {
                // SAFETY: 只读异步键状态（注入的左键同样反映在其中）。
                let left_held = unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) } < 0;
                let moved = match (state.press, cursor()) {
                    (Some(p), Some(c)) => {
                        (c.x - p.x).abs().max((c.y - p.y).abs()) >= DRAG_THRESHOLD
                    }
                    _ => false,
                };
                if !left_held {
                    state.press = None;
                    StripAction::Hide(state.strips)
                } else if moved {
                    state.shown = true;
                    StripAction::Show(state.strips)
                } else {
                    StripAction::None
                }
            }
        }
    };
    // SAFETY: hwnd 为本线程的控制窗口，strips 为本模块创建的窗口；锁已释放。
    unsafe {
        match action {
            StripAction::None => {}
            StripAction::StartTimer => {
                SetTimer(Some(hwnd), TIMER_ID, 30, None);
            }
            StripAction::Show(strips) => {
                let _ = KillTimer(Some(hwnd), TIMER_ID);
                show_strips(&hwnds(&strips));
            }
            StripAction::Hide(strips) => {
                let _ = KillTimer(Some(hwnd), TIMER_ID);
                hide_strips(&hwnds(&strips));
            }
            StripAction::Complete(at) => {
                let _ = KillTimer(Some(hwnd), TIMER_ID);
                HOLD_CURSOR.store(true, Ordering::Release);
                let _ = SetCursorPos(at.x, at.y);
                release_left();
                SetTimer(Some(hwnd), TIMER_COMPLETE, COMPLETE_TIMEOUT_MS, None);
            }
            StripAction::Finish {
                restore,
                strips,
                escape,
            } => {
                let _ = KillTimer(Some(hwnd), TIMER_COMPLETE);
                if escape {
                    press_escape();
                }
                if let Some(restore) = restore {
                    let _ = SetCursorPos(restore.x, restore.y);
                }
                HOLD_CURSOR.store(false, Ordering::Release);
                DROPPED.store(false, Ordering::Release);
                hide_strips(&hwnds(&strips));
                LAST_POINT.store(0, Ordering::Release);
            }
            StripAction::Escape(strips) => {
                let _ = KillTimer(Some(hwnd), TIMER_ID);
                HOLD_CURSOR.store(false, Ordering::Release);
                press_escape();
                hide_strips(&hwnds(&strips));
                LAST_POINT.store(0, Ordering::Release);
            }
        }
    }
    LRESULT(0)
}

// ── 手写 IDropTarget ──

#[repr(C)]
struct DropTargetVtbl {
    query_interface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    drag_enter:
        unsafe extern "system" fn(*mut c_void, *mut c_void, u32, POINTL, *mut u32) -> HRESULT,
    drag_over: unsafe extern "system" fn(*mut c_void, u32, POINTL, *mut u32) -> HRESULT,
    drag_leave: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    drop: unsafe extern "system" fn(*mut c_void, *mut c_void, u32, POINTL, *mut u32) -> HRESULT,
}

#[repr(C)]
struct DropTargetObject {
    vtbl: &'static DropTargetVtbl,
}

static VTBL: DropTargetVtbl = DropTargetVtbl {
    query_interface: dt_query_interface,
    add_ref: dt_add_ref,
    release: dt_release,
    drag_enter: dt_drag_enter,
    drag_over: dt_drag_over,
    drag_leave: dt_drag_leave,
    drop: dt_drop,
};

/// 常驻对象（进程生命周期），引用计数无需真正释放。
fn drop_target() -> ManuallyDrop<IDropTarget> {
    static OBJECT: DropTargetObject = DropTargetObject { vtbl: &VTBL };
    let raw = &OBJECT as *const DropTargetObject as *mut c_void;
    // SAFETY: raw 指向布局为 [vtbl 指针] 的常驻 COM 对象，vtable 符合 IDropTarget ABI；
    // ManuallyDrop 避免 windows-rs 在 drop 时调用 Release（对象不需要释放）。
    ManuallyDrop::new(unsafe { IDropTarget::from_raw(raw) })
}

unsafe extern "system" fn dt_query_interface(
    this: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    if out.is_null() || iid.is_null() {
        return E_POINTER;
    }
    // SAFETY: iid/out 由 COM 调用方保证有效（已判空）。
    unsafe {
        if *iid == windows::core::IUnknown::IID || *iid == IDropTarget::IID {
            *out = this;
            S_OK
        } else {
            *out = std::ptr::null_mut();
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn dt_add_ref(_this: *mut c_void) -> u32 {
    1
}

unsafe extern "system" fn dt_release(_this: *mut c_void) -> u32 {
    1
}

/// 从拖放数据对象读出 CF_HDROP 文件列表。
///
/// # Safety
/// data 为 OLE 传入的有效 IDataObject 指针（可为空）。
unsafe fn files_of(data: *mut c_void) -> Vec<PathBuf> {
    if data.is_null() {
        return Vec::new();
    }
    // SAFETY: 见函数约定；借用不改变引用计数。
    unsafe {
        let Some(data) = IDataObject::from_raw_borrowed(&data) else {
            return Vec::new();
        };
        let format = FORMATETC {
            cfFormat: CF_HDROP,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        let Ok(mut medium) = data.GetData(&format) else {
            return Vec::new();
        };
        let global: HGLOBAL = medium.u.hGlobal;
        let locked = GlobalLock(global);
        let mut out = Vec::new();
        if !locked.is_null() {
            let hdrop = HDROP(locked);
            let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, None) as usize;
                let mut buf = vec![0u16; len + 1];
                let n = DragQueryFileW(hdrop, i, Some(&mut buf)) as usize;
                if n > 0 {
                    out.push(PathBuf::from(String::from_utf16_lossy(&buf[..n])));
                }
            }
            let _ = GlobalUnlock(global);
        }
        ReleaseStgMedium(&mut medium);
        out
    }
}

unsafe extern "system" fn dt_drag_enter(
    _this: *mut c_void,
    data: *mut c_void,
    _keys: u32,
    pt: POINTL,
    effect: *mut u32,
) -> HRESULT {
    LAST_POINT.store(pack(pt.x, pt.y), Ordering::Release);
    // SAFETY: data 为 OLE 传入的数据对象。
    let files = unsafe { files_of(data) };
    if !files.is_empty() {
        lock_captured().files = files;
        GENERATION.fetch_add(1, Ordering::AcqRel);
    }
    if !effect.is_null() {
        // SAFETY: effect 由 OLE 提供、已判空。
        unsafe { *effect = DROPEFFECT_COPY.0 };
    }
    S_OK
}

unsafe extern "system" fn dt_drag_over(
    _this: *mut c_void,
    _keys: u32,
    pt: POINTL,
    effect: *mut u32,
) -> HRESULT {
    LAST_POINT.store(pack(pt.x, pt.y), Ordering::Release);
    if !effect.is_null() {
        // SAFETY: 同上。
        unsafe { *effect = DROPEFFECT_COPY.0 };
    }
    S_OK
}

unsafe extern "system" fn dt_drag_leave(_this: *mut c_void) -> HRESULT {
    S_OK
}

unsafe extern "system" fn dt_drop(
    _this: *mut c_void,
    _data: *mut c_void,
    _keys: u32,
    _pt: POINTL,
    effect: *mut u32,
) -> HRESULT {
    let completing = HOLD_CURSOR.load(Ordering::Acquire);
    if !effect.is_null() {
        // 跨屏完成：报「已复制」让源应用正常结束（不弹回，原文件不动）；
        // 用户在本机接收条上直接松手：报「无操作」（文件留在原处）。
        // SAFETY: effect 由 OLE 提供、已判空。
        unsafe {
            *effect = if completing {
                DROPEFFECT_COPY.0
            } else {
                DROPEFFECT_NONE.0
            }
        };
    }
    let control = CONTROL.load(Ordering::Acquire);
    if completing {
        DROPPED.store(true, Ordering::Release);
    }
    if completing && control != 0 {
        // 不能在 COM 调用里持锁操作窗口：投递消息，由窗口过程恢复光标、收起接收条。
        // SAFETY: 控制窗口有效；只投递消息。
        let _ = unsafe {
            PostMessageW(
                Some(HWND(control as *mut c_void)),
                WM_FINISH,
                WPARAM(0),
                LPARAM(0),
            )
        };
    } else {
        set_armed(false);
    }
    S_OK
}
