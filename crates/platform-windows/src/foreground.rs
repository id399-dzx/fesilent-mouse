//! 前台窗口与进程权限诊断（F-1063）：钩子收不到按键时记录「按键正发往哪个程序、
//! 它是不是管理员权限」，用来区分 UIPI 隔离与其他原因。只读查询，失败时如实标注。

use windows::Win32::Foundation::HWND;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GW_HWNDNEXT, GWL_EXSTYLE, GetForegroundWindow, GetShellWindow, GetWindow, GetWindowLongPtrW,
    GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow,
    WS_EX_TOOLWINDOW,
};
use windows::core::PWSTR;

use crate::focus_handoff::{WindowTraits, is_handoff_candidate};

/// 前台窗口所属进程的诊断信息。
#[derive(Debug)]
pub struct Foreground {
    pub pid: u32,
    /// 进程可执行文件名；读不到时为 "?"。
    pub exe: String,
    /// 是否以管理员权限运行；`None` = 无权读取（普通权限读管理员进程的令牌通常被拒）。
    pub elevated: Option<bool>,
}

/// 当前前台窗口的进程信息；没有前台窗口（如锁屏、切换中）时 pid 为 0。
pub fn foreground() -> Foreground {
    let mut pid = 0u32;
    // SAFETY: 只读查询；hwnd 可为空，GetWindowThreadProcessId 对空窗口返回 0 且不写 pid。
    unsafe {
        let hwnd = GetForegroundWindow();
        if !hwnd.is_invalid() {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
    }
    if pid == 0 {
        return Foreground {
            pid,
            exe: "（无前台窗口）".into(),
            elevated: None,
        };
    }
    // SAFETY: 以最小查询权限打开进程，句柄在本函数内关闭。
    let Ok(process) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
    else {
        return Foreground {
            pid,
            exe: "?（无权打开进程）".into(),
            elevated: None,
        };
    };
    let exe = image_name(process);
    let elevated = token_elevated(process);
    // SAFETY: process 为上面打开的有效句柄。
    unsafe {
        let _ = CloseHandle(process);
    }
    Foreground { pid, exe, elevated }
}

/// 本进程是否以管理员权限运行。
pub fn self_elevated() -> Option<bool> {
    // SAFETY: 伪句柄无需关闭。
    token_elevated(unsafe { GetCurrentProcess() })
}

fn image_name(process: HANDLE) -> String {
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    // SAFETY: 缓冲区长度如实传入；成功时 len 为写入字符数。
    let ok = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    };
    if ok.is_err() {
        return "?".into();
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    path.rsplit(['\\', '/']).next().unwrap_or(&path).to_string()
}

fn token_elevated(process: HANDLE) -> Option<bool> {
    let mut token = HANDLE::default();
    // SAFETY: 只读打开令牌；成功后在本函数内关闭。
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.ok()?;
    let mut elevation = TOKEN_ELEVATION::default();
    let mut size = 0u32;
    // SAFETY: 输出缓冲区为 TOKEN_ELEVATION，大小如实传入。
    let result = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some((&raw mut elevation).cast()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        )
    };
    // SAFETY: token 为上面打开的有效句柄。
    unsafe {
        let _ = CloseHandle(token);
    }
    result.ok().map(|()| elevation.TokenIsElevated != 0)
}

fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: 只读查询；无效窗口返回 0 且不写 pid。
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    pid
}

fn window_traits(hwnd: HWND, own_pid: u32) -> WindowTraits {
    let mut cloaked = 0u32;
    // SAFETY: 只读查询窗口属性；DWMWA_CLOAKED 输出为 4 字节，缓冲区大小如实传入。
    unsafe {
        let cloaked_ok = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            std::mem::size_of::<u32>() as u32,
        )
        .is_ok();
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        WindowTraits {
            visible: IsWindowVisible(hwnd).as_bool(),
            minimized: IsIconic(hwnd).as_bool(),
            own_process: window_pid(hwnd) == own_pid,
            tool_window: ex_style & WS_EX_TOOLWINDOW.0 != 0,
            cloaked: cloaked_ok && cloaked != 0,
            has_title: GetWindowTextLengthW(hwnd) > 0,
        }
    }
}

/// 前台交还的结果（写日志用）。
#[derive(Debug)]
pub enum Handoff {
    /// 前台不是本程序窗口，无需处理。
    NotOwn,
    /// 已交给他人窗口或桌面（附接手程序名）。
    Done(String),
    /// 交还失败（附原因）。
    Failed(String),
}

/// 前台若是本程序窗口，交给 Z 序中下一个可见的他人窗口，没有就交给桌面（F-1063）。
/// 本程序此刻是前台进程，系统允许它设置前台窗口。
pub fn yield_foreground_if_own() -> Handoff {
    // SAFETY: 只读查询当前进程 ID 与前台窗口。
    let (own_pid, foreground) = unsafe { (GetCurrentProcessId(), GetForegroundWindow()) };
    if foreground.is_invalid() || window_pid(foreground) != own_pid {
        return Handoff::NotOwn;
    }
    let mut target = HWND::default();
    // SAFETY: 沿 Z 序只读遍历顶层窗口；GetWindow 到末尾返回错误即停止。最多看 256 个防异常循环。
    unsafe {
        let mut next = GetWindow(foreground, GW_HWNDNEXT);
        for _ in 0..256 {
            let Ok(hwnd) = next else { break };
            if hwnd.is_invalid() {
                break;
            }
            if is_handoff_candidate(window_traits(hwnd, own_pid)) {
                target = hwnd;
                break;
            }
            next = GetWindow(hwnd, GW_HWNDNEXT);
        }
        if target.is_invalid() {
            target = GetShellWindow();
        }
        if target.is_invalid() {
            return Handoff::Failed("找不到可接手的窗口（连桌面也没有）".into());
        }
        let _ = SetForegroundWindow(target);
        if GetForegroundWindow() == target {
            let pid = window_pid(target);
            let exe = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
                .map(|process| {
                    let name = image_name(process);
                    let _ = CloseHandle(process);
                    name
                })
                .unwrap_or_else(|_| "?".into());
            Handoff::Done(format!("{exe} (pid {pid})"))
        } else {
            Handoff::Failed("系统未接受前台切换".into())
        }
    }
}
