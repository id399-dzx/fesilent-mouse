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
///
/// 鼠标穿透由 winit `set_cursor_hittest(false)` 设置（它给窗口加上
/// `WS_EX_TRANSPARENT | WS_EX_LAYERED`）。注意 winit 0.30.13 加了 `WS_EX_LAYERED`
/// 却从不调用 `SetLayeredWindowAttributes`：按 Win32 规则，没有设置分层属性的分层
/// 窗口不显示任何像素，浮层会完全隐形。这里补设不透明度 255 + `LWA_ALPHA`，
/// 窗口照常由 DWM 按帧缓冲 alpha 逐像素合成（透明部分仍透明）。
/// 须在 `set_cursor_hittest(false)` 之后、UI 线程上调用；`hwnd` 为 winit 窗口句柄。
pub fn configure_overlay(hwnd: isize) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, SetWindowLongPtrW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_EX_TOPMOST,
    };
    if hwnd == 0 {
        return false;
    }
    let handle = HWND(hwnd as *mut core::ffi::c_void);
    // SAFETY: handle 为本进程 UI 线程上存活的窗口句柄；只读写其扩展样式位。
    unsafe {
        let style = GetWindowLongPtrW(handle, GWL_EXSTYLE);
        let extra = (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST).0 as isize;
        SetWindowLongPtrW(handle, GWL_EXSTYLE, style | extra);
    }
    ensure_layered_visible(hwnd)
}

/// 窗口带 `WS_EX_LAYERED` 时确保分层属性为不透明度 255 + `LWA_ALPHA`，否则分层
/// 窗口不显示。已是该属性时不重复设置（重复设置会让 DWM 重建分层状态）；没有分层
/// 样式时不做任何事。返回窗口此刻是否可显示。
fn ensure_layered_visible(hwnd: isize) -> bool {
    use windows::Win32::Foundation::{COLORREF, HWND};
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetLayeredWindowAttributes, GetWindowLongPtrW,
        LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA, SetLayeredWindowAttributes, WS_EX_LAYERED,
    };
    let handle = HWND(hwnd as *mut core::ffi::c_void);
    // SAFETY: handle 为本进程 UI 线程上存活的窗口句柄；读取扩展样式与分层属性
    // （输出参数指向栈上变量，系统在调用返回前写完且不保留指针），必要时设置分层属性。
    unsafe {
        let style = GetWindowLongPtrW(handle, GWL_EXSTYLE);
        if style & (WS_EX_LAYERED.0 as isize) == 0 {
            return true;
        }
        let mut key = COLORREF(0);
        let mut alpha = 0u8;
        let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
        let current =
            GetLayeredWindowAttributes(handle, Some(&mut key), Some(&mut alpha), Some(&mut flags));
        if current.is_ok() && alpha == 255 && flags.contains(LWA_ALPHA) {
            return true;
        }
        SetLayeredWindowAttributes(handle, COLORREF(0), 255, LWA_ALPHA).is_ok()
    }
}

/// 不激活地显示浮层并置于最顶层（不抢走用户当前窗口的焦点）。
/// 每次显示前重新确认分层属性：样式若被重建过，属性也会随之丢失。
pub fn show_overlay(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_TOPMOST, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
        ShowWindow,
    };
    if hwnd == 0 {
        return;
    }
    ensure_layered_visible(hwnd);
    let handle = HWND(hwnd as *mut core::ffi::c_void);
    // SAFETY: handle 为本进程 UI 线程上存活的窗口句柄；仅改变显示状态与 Z 序。
    unsafe {
        let _ = ShowWindow(handle, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(
            handle,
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

/// 展开胶囊前记录的原前台窗口句柄，用于收起与一键直贴时准确归还焦点。
static PREV_FOREGROUND_HWND: std::sync::atomic::AtomicIsize =
    std::sync::atomic::AtomicIsize::new(0);

/// 把顶部液态玻璃状态胶囊设为：置顶、工具窗口（不进任务栏/Alt-Tab）、默认不激活，
/// 但**不**穿透鼠标事件（允许悬停与点击），同时确保分层属性可见（防 DWM 隐形）。
pub fn configure_capsule(hwnd: isize) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, SetWindowLongPtrW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_EX_TOPMOST,
    };
    if hwnd == 0 {
        return false;
    }
    let handle = HWND(hwnd as *mut core::ffi::c_void);
    // SAFETY: handle 为本进程 UI 线程上存活的窗口句柄；只读写扩展样式位。
    unsafe {
        let style = GetWindowLongPtrW(handle, GWL_EXSTYLE);
        let extra = (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST).0 as isize;
        SetWindowLongPtrW(handle, GWL_EXSTYLE, style | extra);
    }
    ensure_layered_visible(hwnd)
}

/// 切换胶囊窗口是否允许获取键盘焦点（展开检索时开启，收起常驻时恢复 `WS_EX_NOACTIVATE`）。
pub fn set_capsule_activatable(hwnd: isize, activatable: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, SetWindowLongPtrW, WS_EX_NOACTIVATE,
    };
    if hwnd == 0 {
        return;
    }
    let handle = HWND(hwnd as *mut core::ffi::c_void);
    // SAFETY: handle 为本进程 UI 线程上存活的窗口句柄；更新 `WS_EX_NOACTIVATE` 位。
    unsafe {
        let style = GetWindowLongPtrW(handle, GWL_EXSTYLE);
        let bit = WS_EX_NOACTIVATE.0 as isize;
        let next = if activatable {
            style & !bit
        } else {
            style | bit
        };
        if next != style {
            SetWindowLongPtrW(handle, GWL_EXSTYLE, next);
        }
    }
}

/// 捕获展开胶囊前的前台窗口句柄（忽略本进程自身窗口）。
pub fn capture_previous_foreground() {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let self_pid = std::process::id();
    // SAFETY: 仅查询当前前台窗口句柄及其所属 PID，不持有资源。
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return;
        }
        let mut pid = 0u32;
        let _ = GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid != 0 && pid != self_pid {
            PREV_FOREGROUND_HWND.store(fg.0 as isize, std::sync::atomic::Ordering::Release);
        }
    }
}

/// 激活胶囊窗口以接收搜索输入与键盘导航。
pub fn focus_capsule(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{SW_SHOW, SetForegroundWindow, ShowWindow};
    if hwnd == 0 {
        return;
    }
    capture_previous_foreground();
    set_capsule_activatable(hwnd, true);
    ensure_layered_visible(hwnd);
    let handle = HWND(hwnd as *mut core::ffi::c_void);
    // SAFETY: handle 为本进程 UI 线程上存活的窗口句柄；仅激活并置前。
    unsafe {
        let _ = ShowWindow(handle, SW_SHOW);
        let _ = SetForegroundWindow(handle);
    }
}

/// 将键盘焦点交回展开胶囊前的前台窗口（用于收起与一键直贴）。
pub fn restore_previous_foreground(capsule_hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow;
    set_capsule_activatable(capsule_hwnd, false);
    let prev = PREV_FOREGROUND_HWND.swap(0, std::sync::atomic::Ordering::AcqRel);
    if prev == 0 {
        return;
    }
    // SAFETY: 若原窗口已关闭，`SetForegroundWindow` 安全返回 FALSE，无未定义行为。
    unsafe {
        let _ = SetForegroundWindow(HWND(prev as *mut core::ffi::c_void));
    }
}
