//! 前台窗口与进程权限诊断（F-1063）：钩子收不到按键时记录「按键正发往哪个程序、
//! 它是不是管理员权限」，用来区分 UIPI 隔离与其他原因。只读查询，失败时如实标注。

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
use windows::core::PWSTR;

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
