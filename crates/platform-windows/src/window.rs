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

/// 查询 Windows 当前系统应用主题是否为深色模式（`AppsUseLightTheme == 0`）。
pub fn system_prefers_dark() -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::w;
    let mut value: u32 = 1;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    // SAFETY: 栈上 u32 与 size 变量在调用期间保持有效，仅读取当前用户主题注册表标量。
    let err = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast::<core::ffi::c_void>()),
            Some(&mut size),
        )
    };
    err.is_ok() && value == 0
}

type DwmSetWindowAttributeFn = unsafe extern "system" fn(
    hwnd: *mut core::ffi::c_void,
    attribute: u32,
    pv_attribute: *const core::ffi::c_void,
    cb_attribute: u32,
) -> i32;

fn dwm_set_attr_i32(hwnd: isize, attr: u32, val: i32) -> bool {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::core::{s, w};
    if hwnd == 0 {
        return false;
    }
    // SAFETY: `dwmapi.dll` 为 Windows 系统自带 DLL；动态查找标准导出函数 `DwmSetWindowAttribute`
    // 并按其 C ABI 传入有效句柄与栈上 i32 指针。
    unsafe {
        let Ok(module) = LoadLibraryW(w!("dwmapi.dll")) else {
            return false;
        };
        let Some(raw) = GetProcAddress(module, s!("DwmSetWindowAttribute")) else {
            return false;
        };
        let func: DwmSetWindowAttributeFn = std::mem::transmute(raw);
        let hr = func(
            hwnd as *mut core::ffi::c_void,
            attr,
            (&val as *const i32).cast::<core::ffi::c_void>(),
            std::mem::size_of::<i32>() as u32,
        );
        hr >= 0
    }
}

/// 为 Windows 11 主窗口开启原生 Mica 材质与深/浅色沉浸式标题栏。
/// 先将 DWM 玻璃帧延伸至客户区全屏（`-1`），使 OpenGL 清屏透明区透出系统 Mica 壁纸混色；
/// Windows 10 或不支持的版本安全返回 `false`（回退应用自绘背景）。
pub fn install_window_material(hwnd: isize, dark: bool) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::DwmExtendFrameIntoClientArea;
    use windows::Win32::UI::Controls::MARGINS;
    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
    const DWMSBT_MAINWINDOW: i32 = 2;
    let _ = dwm_set_attr_i32(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, i32::from(dark));
    if !dwm_set_attr_i32(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_MAINWINDOW) {
        return false;
    }
    let margins = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    // SAFETY: hwnd 为本进程存活主窗口句柄，margins 为栈上有效结构体。
    unsafe {
        let _ = DwmExtendFrameIntoClientArea(HWND(hwnd as *mut core::ffi::c_void), &margins);
    }
    true
}

/// 释放空闲 GL 窗口与缓存后，提示操作系统回收已释放的工作集物理页，降低托盘常驻内存。
pub fn trim_working_set() {
    use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
    // SAFETY: 传入当前进程伪句柄与 `(usize::MAX, usize::MAX)`，Windows 规范定义为裁剪工作集，
    // 不影响任何已分配指针的有效性。
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

/// 查询当前进程是否以管理员（提权）令牌运行。
pub fn is_running_elevated() -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let mut token = HANDLE::default();
    // SAFETY: 只读打开当前进程令牌查询提权标志，句柄用完即关。
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some((&raw mut elevation).cast()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

/// 动态更新 Windows 窗口的深/浅色沉浸式标题栏外观。
pub fn set_window_dark_mode(hwnd: isize, dark: bool) {
    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    let _ = dwm_set_attr_i32(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, i32::from(dark));
}

/// 查询当前前台进程名与是否处于全屏独占状态（用于全屏/按应用自动防误触锁定）。
pub fn foreground_app_state() -> (Option<String>, bool) {
    use windows::Win32::Foundation::{CloseHandle, RECT};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId,
    };
    use windows::core::PWSTR;

    let self_pid = std::process::id();
    // SAFETY: 仅查询当前前台窗口矩形、所在显示器矩形与进程可执行文件名，句柄即时关闭。
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return (None, false);
        }
        let mut pid = 0u32;
        let _ = GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == 0 || pid == self_pid {
            return (None, false);
        }
        let name = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
            .ok()
            .and_then(|handle| {
                let mut buf = [0u16; 512];
                let mut len = buf.len() as u32;
                let ok = QueryFullProcessImageNameW(
                    handle,
                    PROCESS_NAME_FORMAT(0),
                    PWSTR(buf.as_mut_ptr()),
                    &mut len,
                )
                .is_ok();
                let _ = CloseHandle(handle);
                if !ok || len == 0 {
                    return None;
                }
                let full = String::from_utf16_lossy(&buf[..len as usize]);
                std::path::Path::new(&full)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(str::to_owned)
            });
        if name.as_deref().is_some_and(|n| {
            n.eq_ignore_ascii_case("explorer") || n.eq_ignore_ascii_case("SearchHost")
        }) {
            return (name, false);
        }
        let mut win_rect = RECT::default();
        if GetWindowRect(fg, &mut win_rect).is_err() {
            return (name, false);
        }
        let monitor = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        if monitor.0.is_null() {
            return (name, false);
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let fullscreen = GetMonitorInfoW(monitor, &mut info).as_bool()
            && win_rect.left <= info.rcMonitor.left + 1
            && win_rect.top <= info.rcMonitor.top + 1
            && win_rect.right >= info.rcMonitor.right - 1
            && win_rect.bottom >= info.rcMonitor.bottom - 1;
        (name, fullscreen)
    }
}
