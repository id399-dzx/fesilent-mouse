//! Windows 键鼠捕获（低级钩子 WH_KEYBOARD_LL/WH_MOUSE_LL；DEVELOPMENT.md §3.1）。
//!
//! 仅在 Windows 编译。专用线程装钩子并跑消息循环；grab=true 时钩子返回 1 吞掉事件。
//! 鼠标移动：grab 期间把光标重置到屏幕中心，用与中心的偏移作相对位移（FPS 式相对
//! 捕获），非 grab 期间用与上次位置的差。
//!
//! 键盘钩子看门狗（TECH-REVIEW A-3）：回调一旦超时（Win10 1709+ 固定 1 秒），系统会
//! 静默摘除低级钩子且不通知——表现为鼠标照常、键盘却不再转发到对端。捕获线程另用
//! Raw Input（`RIDEV_INPUTSINK`，系统不会摘除）作参照：每个物理按下与钩子看到的物理
//! 按下对账，钩子连续漏掉 [`crate::hook_watch::KBD_MISS_LIMIT`] 个即判定被摘，立即卸载并重装。
//! 重装后仍收不到时不再反复重装，只记录一次前台窗口与权限（F-1063，见 hook_watch）。

use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::JoinHandle;

use ms_platform::synthetic::is_own_event;
use ms_platform::{EventSink, InputCapture, InputEvent, PlatformError, Result};

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RAWKEYBOARD, RID_INPUT,
    RIDEV_INPUTSINK, RIM_TYPEKEYBOARD, RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, GetMessageW,
    GetSystemMetrics, HHOOK, HWND_MESSAGE, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, MSLLHOOKSTRUCT,
    PM_NOREMOVE, PeekMessageW, PostThreadMessageW, RegisterClassExW, SM_CXSCREEN, SM_CYSCREEN,
    SetCursorPos, SetWindowsHookExW, ShowCursor, TranslateMessage, UnhookWindowsHookEx,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WINDOW_EX_STYLE, WINDOW_STYLE, WM_INPUT, WM_QUIT, WNDCLASSEXW,
};

use crate::event_decode::{key_down, mouse_button, wheel, wm};
use crate::hook_watch::{HookWatch, MissAction, hook_lost};
use crate::keymap::{scancode_to_hid, vk_modifier_to_hid};

const LLKHF_EXTENDED: u32 = 0x01;
const HC_ACTION: i32 = 0;
/// RAWKEYBOARD.Flags 的抬起位。
const RI_KEY_BREAK: u16 = 1;

thread_local! {
    static CTX: RefCell<Option<HookCtx>> = const { RefCell::new(None) };
    /// 当前键盘钩子与模块句柄（看门狗重装用；HHOOK 原始值）。
    static KBD_HOOK: Cell<(isize, isize)> = const { Cell::new((0, 0)) };
    /// 钩子看到的物理按下数 / Raw Input 看到的物理按下数。
    static HOOK_DOWNS: Cell<u64> = const { Cell::new(0) };
    static RAW_DOWNS: Cell<u64> = const { Cell::new(0) };
    /// 钩子回调收到的按下：全部 / 被当成本程序注入而放过 / 带「注入」标记（F-1063 诊断）。
    static CALL_DOWNS: Cell<u64> = const { Cell::new(0) };
    static OWN_DOWNS: Cell<u64> = const { Cell::new(0) };
    static INJECTED_DOWNS: Cell<u64> = const { Cell::new(0) };
    /// 本轮漏键处理到哪一步（重装一次；仍收不到则只报告一次，F-1063）。
    static WATCH: RefCell<HookWatch> = RefCell::new(HookWatch::default());
}

/// 当前前台窗口的一行描述（诊断日志用）。
fn foreground_summary() -> (String, String) {
    let fg = crate::foreground::foreground();
    let elevated = match fg.elevated {
        Some(true) => "是",
        Some(false) => "否",
        None => "读不到（多半是管理员权限）",
    };
    (format!("{} (pid {})", fg.exe, fg.pid), elevated.to_string())
}

/// 累计按下计数（诊断用）：物理按下（Raw Input）/ 钩子计入 / 钩子回调全部 / 本程序注入 / 带注入标记。
/// 两行日志之间的差值说明漏掉的按键去了哪：回调没被调用、被当成自家注入，还是被别的软件改成注入。
fn down_counters() -> String {
    format!(
        "raw={} hook={} calls={} own={} injected={}",
        RAW_DOWNS.get(),
        HOOK_DOWNS.get(),
        CALL_DOWNS.get(),
        OWN_DOWNS.get(),
        INJECTED_DOWNS.get()
    )
}

/// 钩子重装后仍收不到按键：不是被系统摘除，记录前台窗口与计数供定位（F-1063）。
fn report_hook_starved() {
    let (foreground, elevated) = foreground_summary();
    tracing::warn!(
        target: "mouseshare::win",
        %foreground, foreground_admin = %elevated, self_admin = ?crate::foreground::self_elevated(),
        counters = %down_counters(),
        "键盘钩子重装后仍收不到按键（不是被系统摘除）"
    );
}

/// 重装键盘钩子（在捕获线程上调用）。
fn reinstall_keyboard_hook() {
    let (old, hmod) = KBD_HOOK.get();
    // SAFETY: 句柄均为本线程先前安装/取得；旧钩子可能已被系统摘除，卸载失败无妨。
    unsafe {
        if old != 0 {
            let _ = UnhookWindowsHookEx(HHOOK(old as *mut _));
        }
        match SetWindowsHookExW(
            WH_KEYBOARD_LL,
            Some(keyboard_proc),
            Some(HINSTANCE(hmod as *mut _)),
            0,
        ) {
            Ok(hook) => {
                KBD_HOOK.set((hook.0 as isize, hmod));
                let (foreground, elevated) = foreground_summary();
                tracing::warn!(target: "mouseshare::win", %foreground, foreground_admin = %elevated, counters = %down_counters(), "键盘钩子漏掉按键（疑被系统摘除），已重新安装");
            }
            Err(error) => {
                tracing::error!(target: "mouseshare::win", %error, "键盘钩子重装失败");
            }
        }
    }
    HOOK_DOWNS.set(RAW_DOWNS.get());
}

/// 看门狗窗口：只处理 WM_INPUT（物理键盘按下计数并对账）。
unsafe extern "system" fn watch_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_INPUT {
        let mut buf = [0u64; 8];
        let mut size = std::mem::size_of_val(&buf) as u32;
        let header = std::mem::size_of::<RAWINPUTHEADER>() as u32;
        // SAFETY: lparam 为本消息携带的 HRAWINPUT；buf 足够容纳键盘 RAWINPUT（头 + RAWKEYBOARD）。
        let read = unsafe {
            GetRawInputData(
                HRAWINPUT(lparam.0 as *mut _),
                RID_INPUT,
                Some(buf.as_mut_ptr().cast()),
                &mut size,
                header,
            )
        };
        if read != u32::MAX && read as usize >= header as usize + std::mem::size_of::<RAWKEYBOARD>()
        {
            // SAFETY: 读到的数据以 RAWINPUTHEADER 开头，键盘数据紧随其后（已校验长度）。
            let (head, kb) = unsafe {
                let base = buf.as_ptr().cast::<u8>();
                (
                    std::ptr::read_unaligned(base.cast::<RAWINPUTHEADER>()),
                    std::ptr::read_unaligned(base.add(header as usize).cast::<RAWKEYBOARD>()),
                )
            };
            // 只数真实设备的按下（注入事件的 hDevice 为空）。
            let physical_down = head.dwType == RIM_TYPEKEYBOARD.0
                && !head.hDevice.is_invalid()
                && kb.Flags & RI_KEY_BREAK == 0;
            if physical_down {
                RAW_DOWNS.set(RAW_DOWNS.get() + 1);
                // 钩子在系统投递 Raw Input 之前回调：此刻钩子应已数到这一下。
                if hook_lost(RAW_DOWNS.get(), HOOK_DOWNS.get()) {
                    match WATCH.with_borrow_mut(HookWatch::on_lost) {
                        MissAction::Reinstall => reinstall_keyboard_hook(),
                        MissAction::ReportStuck => {
                            report_hook_starved();
                            HOOK_DOWNS.set(RAW_DOWNS.get());
                        }
                        MissAction::Nothing => HOOK_DOWNS.set(RAW_DOWNS.get()),
                    }
                } else if HOOK_DOWNS.get() > RAW_DOWNS.get() {
                    HOOK_DOWNS.set(RAW_DOWNS.get());
                }
            }
        }
    }
    // SAFETY: 其余消息交给系统默认处理（WM_INPUT 也须交给 DefWindowProc 做清理）。
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// 在捕获线程上建只收消息的窗口并注册键盘 Raw Input（后台也收）。失败只告警。
///
/// # Safety
/// 只在捕获线程上调用。
unsafe fn start_keyboard_watchdog(hmod: HINSTANCE) {
    // SAFETY: 见函数约定；类名/窗口过程为 'static，窗口为消息专用。
    unsafe {
        let class = windows::core::w!("FesilentKbdWatch");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(watch_proc),
            hInstance: hmod,
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            windows::core::PCWSTR::null(),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(hmod),
            None,
        ) else {
            tracing::warn!(target: "mouseshare::win", "键盘钩子看门狗窗口创建失败");
            return;
        };
        let device = RAWINPUTDEVICE {
            usUsagePage: 0x01,
            usUsage: 0x06,
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        };
        if let Err(error) =
            RegisterRawInputDevices(&[device], std::mem::size_of::<RAWINPUTDEVICE>() as u32)
        {
            tracing::warn!(target: "mouseshare::win", %error, "键盘 Raw Input 注册失败，钩子看门狗不可用");
        }
    }
}

struct HookCtx {
    sink: EventSink,
    grab: Arc<AtomicBool>,
    /// grab 刚开启的一帧标志：建立位移基准，不产生跳变位移。
    grab_reset: Arc<AtomicBool>,
    /// 位移基准；自家注入的移动也会更新它（F-1087）。
    last_mouse: crate::move_baseline::MoveBaseline,
    center: (i32, i32),
}

impl HookCtx {
    fn grabbed(&self) -> bool {
        self.grab.load(Ordering::Acquire)
    }
}

/// 键盘钩子回调。
unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION {
        // SAFETY: 低级键盘钩子 lparam 指向有效 KBDLLHOOKSTRUCT
        let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let physical_down = key_down(wparam.0 as u32) == Some(true);
        if physical_down {
            CALL_DOWNS.set(CALL_DOWNS.get() + 1);
            if is_own_event(kb.dwExtraInfo as u64) {
                OWN_DOWNS.set(OWN_DOWNS.get() + 1);
            } else if kb.flags.0 & LLKHF_INJECTED.0 != 0 {
                INJECTED_DOWNS.set(INJECTED_DOWNS.get() + 1);
            }
        }
        if is_own_event(kb.dwExtraInfo as u64) {
            // 自家注入交给本机 OS，不进入 sink/快捷键，也不能被当前 grab 吞掉。
            // SAFETY: 仍在系统钩子回调中，原样透传有效参数给后续钩子。
            return unsafe { CallNextHookEx(None, code, wparam, lparam) };
        }
        let message = wparam.0 as u32;
        let extended = (kb.flags.0 & LLKHF_EXTENDED) != 0;
        // 看门狗对账：只数真实键盘的按下（其它软件注入的不计）。
        if key_down(message) == Some(true) && kb.flags.0 & LLKHF_INJECTED.0 == 0 {
            HOOK_DOWNS.set(HOOK_DOWNS.get() + 1);
            WATCH.with_borrow_mut(HookWatch::on_hook_key);
        }
        // 修饰键优先用 vkCode（左右区分可靠），其余键用 scanCode+extended
        if let Some(down) = key_down(message)
            && let Some(hid) = vk_modifier_to_hid(kb.vkCode)
                .or_else(|| scancode_to_hid(kb.scanCode as u16, extended))
        {
            let swallow = CTX.with_borrow_mut(|c| {
                if let Some(ctx) = c.as_mut() {
                    (ctx.sink)(InputEvent::Key { key: hid, down });
                    ctx.grabbed()
                } else {
                    false
                }
            });
            if swallow {
                return LRESULT(1);
            }
        }
    }
    // SAFETY: 透传给后续钩子
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// 鼠标钩子回调。
unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION {
        // SAFETY: 低级鼠标钩子 lparam 指向有效 MSLLHOOKSTRUCT
        let ms = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        if is_own_event(ms.dwExtraInfo as u64) {
            // F-1087：被控时对端注入的移动挪动了光标，基准跟着走；否则本机轻碰一下鼠标，
            // 算出的位移就是对端挪动的全部距离，会被误判为「人在本机」而收回控制。
            if wparam.0 as u32 == wm::MOUSEMOVE {
                // 用 try_borrow：即便系统在本线程别处回调中重入，也只是这一帧不更新基准。
                CTX.with(|c| {
                    if let Ok(mut c) = c.try_borrow_mut()
                        && let Some(ctx) = c.as_mut()
                        && !ctx.grabbed()
                    {
                        ctx.last_mouse.on_injected((ms.pt.x, ms.pt.y));
                    }
                });
            }
            // SAFETY: 与键盘相同，自家合成移动/按键/滚轮始终透传给系统。
            return unsafe { CallNextHookEx(None, code, wparam, lparam) };
        }
        let message = wparam.0 as u32;
        let swallow = CTX.with_borrow_mut(|c| {
            let Some(ctx) = c.as_mut() else {
                return false;
            };
            let grabbed = ctx.grabbed();
            if message == wm::MOUSEMOVE {
                let (x, y) = (ms.pt.x, ms.pt.y);
                if grabbed && crate::drag_source::holding_cursor() {
                    // 正在把跨屏拖放「放」到边缘接收条上（光标被临时移到接收条）：
                    // 吞掉移动、不拉回中心也不计位移，结束后重新建立基准。
                    ctx.last_mouse.set(None);
                    return true;
                }
                if grabbed {
                    // REMOTE：FPS 式相对捕获——用「与上一帧基准的差值」算位移，再把
                    // 光标拉回中心并以**真实落点**为下一帧基准。关键：不能假设
                    // SetCursorPos 精确落在 center——非整数 DPI 缩放（如 2194×1234）下
                    // 它有取整误差，旧实现按 (x-center) 算位移会让该误差每帧累积，
                    // 光标飞到右下角。读回真实落点当基准即可消除累积（本次修复）。
                    let first = ctx.grab_reset.swap(false, Ordering::AcqRel);
                    if !first && let Some((lx, ly)) = ctx.last_mouse.get() {
                        let dx = (x - lx) as f64;
                        let dy = (y - ly) as f64;
                        if dx != 0.0 || dy != 0.0 {
                            (ctx.sink)(InputEvent::MouseMove {
                                dx,
                                dy,
                                ax: x as f64,
                                ay: y as f64,
                            });
                        }
                    }
                    // SAFETY: 拉回中心并读回真实落点；GetCursorPos 失败回退到 center
                    unsafe {
                        let _ = SetCursorPos(ctx.center.0, ctx.center.1);
                        let mut p = POINT::default();
                        ctx.last_mouse.set(if GetCursorPos(&mut p).is_ok() {
                            Some((p.x, p.y))
                        } else {
                            Some(ctx.center)
                        });
                    }
                    return true; // 吞掉，本机光标不动
                } else {
                    // F-1088：位移 = 钩子落点 − 光标真实位置（与上方 REMOTE 分支同一原理）。
                    // SAFETY: GetCursorPos 只写入本地 POINT；钩子线程内调用。
                    let cursor = unsafe {
                        let mut p = POINT::default();
                        GetCursorPos(&mut p).is_ok().then_some((p.x, p.y))
                    };
                    let (dx, dy) = ctx.last_mouse.on_physical_at((x, y), cursor);
                    // LOCAL：始终上报绝对位置供边缘判定（即便 delta 为 0）
                    (ctx.sink)(InputEvent::MouseMove {
                        dx,
                        dy,
                        ax: x as f64,
                        ay: y as f64,
                    });
                    return false;
                }
            }
            if let Some((btn, down)) = mouse_button(message, ms.mouseData) {
                (ctx.sink)(InputEvent::Button { btn, down });
                return grabbed;
            }
            if let Some((dx, dy, precise)) = wheel(message, ms.mouseData) {
                (ctx.sink)(InputEvent::Scroll { dx, dy, precise });
                return grabbed;
            }
            false
        });
        if swallow {
            return LRESULT(1);
        }
    }
    // SAFETY: 透传给后续钩子
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

pub struct WinCapture {
    grab: Arc<AtomicBool>,
    grab_reset: Arc<AtomicBool>,
    thread_id: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
    confined: bool,
}

impl WinCapture {
    pub fn new() -> Self {
        Self {
            grab: Arc::new(AtomicBool::new(false)),
            grab_reset: Arc::new(AtomicBool::new(false)),
            thread_id: Arc::new(AtomicU32::new(0)),
            thread: None,
            confined: false,
        }
    }
}

impl Default for WinCapture {
    fn default() -> Self {
        Self::new()
    }
}

impl InputCapture for WinCapture {
    fn start(&mut self, sink: EventSink, grab: bool) -> Result<()> {
        if self.thread.is_some() {
            return Err(PlatformError::Api("捕获已在运行".into()));
        }
        self.grab.store(grab, Ordering::Release);
        self.grab_reset.store(grab, Ordering::Release);
        let grab_flag = Arc::clone(&self.grab);
        let grab_reset_flag = Arc::clone(&self.grab_reset);
        let tid_slot = Arc::clone(&self.thread_id);
        let (tx, rx) = std::sync::mpsc::channel::<std::result::Result<(), String>>();

        let handle = std::thread::Builder::new()
            .name("ms-win-capture".into())
            .spawn(move || {
                // SAFETY: 取模块句柄；低级钩子可传 NULL 模块
                let hmod: HINSTANCE = match unsafe { GetModuleHandleW(None) } {
                    Ok(h) => h.into(),
                    Err(e) => {
                        let _ = tx.send(Err(format!("GetModuleHandleW 失败: {e}")));
                        return;
                    }
                };
                // SAFETY: 屏幕尺寸查询
                let center = unsafe {
                    (
                        GetSystemMetrics(SM_CXSCREEN) / 2,
                        GetSystemMetrics(SM_CYSCREEN) / 2,
                    )
                };

                CTX.with_borrow_mut(|c| {
                    *c = Some(HookCtx {
                        sink,
                        grab: grab_flag,
                        grab_reset: grab_reset_flag,
                        last_mouse: Default::default(),
                        center,
                    });
                });

                // SAFETY: 安装低级键盘钩子，回调与模块句柄均有效。
                let kbd = match unsafe {
                    SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), Some(hmod), 0)
                } {
                    Ok(hook) => hook,
                    Err(error) => {
                        CTX.with_borrow_mut(|c| *c = None);
                        let _ = tx.send(Err(format!("安装键盘钩子失败: {error}")));
                        return;
                    }
                };
                // SAFETY: 同上；鼠标钩子失败时释放已安装的键盘钩子。
                let mouse = match unsafe {
                    SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), Some(hmod), 0)
                } {
                    Ok(hook) => hook,
                    Err(error) => {
                        // SAFETY: kbd 是本线程刚安装的有效句柄。
                        unsafe {
                            let _ = UnhookWindowsHookEx(kbd);
                        }
                        CTX.with_borrow_mut(|c| *c = None);
                        let _ = tx.send(Err(format!("安装鼠标钩子失败: {error}")));
                        return;
                    }
                };

                // 钩子回调超时（1 秒）会被系统摘除：捕获线程只做极轻的转发，提到最高优先级，
                // 避免系统繁忙或后台降频时被饿到超时。
                // SAFETY: 设置当前线程优先级，伪句柄始终有效。
                unsafe {
                    use windows::Win32::System::Threading::{
                        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
                    };
                    let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
                }
                KBD_HOOK.set((kbd.0 as isize, hmod.0 as isize));
                HOOK_DOWNS.set(0);
                RAW_DOWNS.set(0);
                // SAFETY: 在本捕获线程上建看门狗窗口；hmod 为本模块句柄。
                unsafe { start_keyboard_watchdog(hmod) };

                // PostThreadMessage 仅能向已有消息队列的线程投递。先强制建队列，
                // 再发布就绪，避免 start 后立即 stop 丢失 WM_QUIT 并永久 join。
                let mut msg = MSG::default();
                // SAFETY: msg 是有效出参；查询消息会创建当前线程的消息队列。
                unsafe {
                    let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                }
                tid_slot.store(current_thread_id(), Ordering::Release);
                let _ = tx.send(Ok(()));
                tracing::info!(target: "mouseshare::win", self_admin = ?crate::foreground::self_elevated(), "低级钩子已安装");

                // 消息循环（钩子必须有消息循环才会被回调）
                // SAFETY: 标准消息循环，GetMessageW 返回 0(WM_QUIT)/-1(错误) 时退出
                unsafe {
                    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }

                // SAFETY: 卸载钩子（键盘钩子可能已被看门狗重装，取当前句柄）。
                unsafe {
                    let (current, _) = KBD_HOOK.get();
                    let _ = UnhookWindowsHookEx(HHOOK(current as *mut _));
                    let _ = UnhookWindowsHookEx(mouse);
                }
                KBD_HOOK.set((0, 0));
                CTX.with_borrow_mut(|c| *c = None);
                tid_slot.store(0, Ordering::Release);
                tracing::info!(target: "mouseshare::win", "捕获线程退出");
            })
            .map_err(PlatformError::Io)?;

        match rx.recv() {
            Ok(Ok(())) => {
                self.thread = Some(handle);
                Ok(())
            }
            Ok(Err(msg)) => {
                let _ = handle.join();
                Err(PlatformError::Api(msg))
            }
            Err(_) => {
                let _ = handle.join();
                Err(PlatformError::Api("捕获线程未就绪即退出".into()))
            }
        }
    }

    fn set_grab(&mut self, grab: bool) -> Result<()> {
        self.grab.store(grab, Ordering::Release);
        if grab {
            // 进入 grab：要求钩子下一帧重建位移基准，避免从本地旧位置跳变
            self.grab_reset.store(true, Ordering::Release);
            // F-1063：本程序窗口在前台时钩子收不到按键，先把前台交还给他人窗口或桌面。
            match crate::foreground::yield_foreground_if_own() {
                crate::foreground::Handoff::NotOwn => {}
                crate::foreground::Handoff::Done(to) => tracing::info!(
                    target: "mouseshare::win", %to,
                    "前台是本程序窗口，已把前台交给其他窗口（避免键盘收不到，F-1063）"
                ),
                crate::foreground::Handoff::Failed(reason) => tracing::warn!(
                    target: "mouseshare::win", %reason,
                    "前台是本程序窗口，交还前台失败：键盘可能无法转发（F-1063）"
                ),
            }
            // 记录此刻按键会发往哪个程序（F-1063 诊断）。
            let (foreground, elevated) = foreground_summary();
            tracing::info!(target: "mouseshare::win", %foreground, foreground_admin = %elevated, "开始转发键鼠，当前前台窗口");
        }
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        // TECH-REVIEW A-1/B-2：兜底恢复先解除 grab；release_all 由上层事务执行。
        self.grab.store(false, Ordering::Release);
        let cursor_result = self.confine_cursor(false);
        let tid = self.thread_id.load(Ordering::Acquire);
        if tid != 0 {
            // SAFETY: 向捕获线程投递 WM_QUIT 结束其消息循环
            unsafe {
                let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
        self.thread_id.store(0, Ordering::Release);
        cursor_result
    }

    fn check_health(&self) -> Result<()> {
        if self.thread.as_ref().is_none_or(JoinHandle::is_finished) {
            return Err(PlatformError::Api(
                "Windows 捕获线程未运行（HookLost）".into(),
            ));
        }
        Ok(())
    }

    fn confine_cursor(&mut self, on: bool) -> Result<()> {
        if on == self.confined {
            return Ok(());
        }
        // SAFETY: 显示/隐藏光标计数
        unsafe {
            ShowCursor(!on);
        }
        self.confined = on;
        Ok(())
    }
}

impl Drop for WinCapture {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn current_thread_id() -> u32 {
    // SAFETY: 无副作用查询当前线程 ID
    unsafe { windows::Win32::System::Threading::GetCurrentThreadId() }
}
