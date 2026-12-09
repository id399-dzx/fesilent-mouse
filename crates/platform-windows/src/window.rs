//! 用户重复启动时，把前台激活权限交给已运行实例。

/// 用户刚启动的副实例可以将自己的前台权限转给同一用户的主实例。
/// 仅在校验本机实例记录后调用；失败时仍发送激活请求，由系统决定焦点。
pub fn allow_existing_instance_foreground(process_id: u32) -> bool {
    if process_id == 0 {
        return false;
    }
    // SAFETY: Win32只接收进程ID标量，不传指针、不持有句柄；失败返回错误。
    unsafe { windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(process_id).is_ok() }
}

/// GUI 子系统没有控制台，启动阶段错误用系统对话框给出可见原因。
pub fn show_startup_error(message: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use windows::core::{PCWSTR, w};
    let text: Vec<u16> = message
        .encode_utf16()
        .filter(|value| *value != 0)
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: text在调用期间保持有效且以NUL结尾，标题为静态宽字符串；系统不保留指针。
    unsafe {
        let _ = MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            w!("Fesilent Mouse"),
            MB_OK | MB_ICONERROR,
        );
    }
}

/// 查询 Windows 系统是否关闭了客户端区域动画（辅助功能 → 视觉效果 → 动画效果）。
/// 关闭动画时返回 `true`（即启用减弱动态效果）；查询失败时返回 `false`。
pub fn prefers_reduced_motion() -> bool {
    use std::ffi::c_void;
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    let mut enabled: i32 = 1;
    // SAFETY: 传入指向局部有效 i32 的指针接收 Win32 BOOL 标志，系统在调用返回前写入完毕且不保留指针。
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut enabled as *mut i32).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok() && enabled == 0
}

/// 把穿越提示浮层设为：置顶、工具窗口（不进任务栏/Alt-Tab）、永不激活。
/// 鼠标穿透由 winit `set_cursor_hittest(false)` 负责（它同时设置分层窗口所需的
/// 透明度属性；这里不手动加 WS_EX_LAYERED，否则未设属性的分层窗口不会显示）。
/// `hwnd` 为 winit 窗口句柄（`Win32WindowHandle::hwnd`），须在创建它的 UI 线程调用。
pub fn configure_overlay(hwnd: isize) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, SetWindowLongPtrW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_EX_TOPMOST,
    };
    if hwnd == 0 {
        return false;
    }
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    // SAFETY: hwnd 为本进程 UI 线程上存活的窗口句柄；只读写其扩展样式位。
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let extra = (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST).0 as isize;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | extra);
    }
    true
}

/// 不激活地显示浮层并置于最顶层（不抢走用户当前窗口的焦点）。
pub fn show_overlay(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_TOPMOST, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
        ShowWindow,
    };
    if hwnd == 0 {
        return;
    }
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    // SAFETY: hwnd 为本进程 UI 线程上存活的窗口句柄；仅改变显示状态与 Z 序。
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// 隐藏浮层。
pub fn hide_overlay(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};
    if hwnd == 0 {
        return;
    }
    // SAFETY: hwnd 为本进程 UI 线程上存活的窗口句柄；仅隐藏。
    unsafe {
        let _ = ShowWindow(HWND(hwnd as *mut core::ffi::c_void), SW_HIDE);
    }
}

/// 当前光标位置（物理像素；进程已声明 Per-Monitor v2 DPI 感知）。
pub fn cursor_position() -> Option<(f64, f64)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut point = POINT::default();
    // SAFETY: 传入栈上 POINT 的可变引用，由系统填充。
    unsafe { GetCursorPos(&mut point) }.ok()?;
    Some((f64::from(point.x), f64::from(point.y)))
}
