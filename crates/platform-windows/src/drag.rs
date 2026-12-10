//! 跨屏拖放桥（T-508）Windows 侧：求松手处光标下的落点文件夹。
//!
//! - 资源管理器窗口（`CabinetWClass` / `ExploreWClass`）：经 `IShellWindows` 枚举
//!   找到同一顶层窗口的浏览器，取 `IShellBrowser → IFolderView → IPersistFolder2`
//!   当前目录。Windows 11 多标签共享顶层窗口，优先取可见的那个标签。
//! - 桌面（`Progman` / `WorkerW`）：用户桌面目录。
//! - 其它窗口：`None`，上层落到默认接收目录。
//!
//! COM 在调用线程上以 STA 初始化、用完反初始化，调用方应在专用阻塞线程上调用。
//! **真机验证归 H-2**（AI 无法在本机运行 Windows Shell）。

#![cfg(target_os = "windows")]

use std::path::PathBuf;

use ms_platform::DragBridge;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, IServiceProvider,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, IFolderView, IPersistFolder2, IShellBrowser, IShellWindows, IWebBrowserApp,
    KF_FLAG_DEFAULT, SHGetKnownFolderPath, SHGetPathFromIDListW, SID_STopLevelBrowser,
    ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GetAncestor, GetClassNameW, GetCursorPos, IsWindowVisible, WindowFromPoint,
};
use windows::core::Interface;

pub struct WinDrag;

impl DragBridge for WinDrag {
    fn set_armed(&mut self, armed: bool) {
        crate::drag_source::set_armed(armed);
    }

    fn drag_change_count(&mut self) -> Option<u64> {
        Some(crate::drag_source::generation())
    }

    fn dragged_files(&mut self) -> Vec<PathBuf> {
        crate::drag_source::files()
    }

    fn cancel_local_drag(&mut self) {
        crate::drag_source::cancel();
    }

    fn drop_folder_at_cursor(&mut self) -> Option<PathBuf> {
        let root = root_window_at_cursor()?;
        match class_name(root).as_str() {
            "CabinetWClass" | "ExploreWClass" => with_com(|| explorer_folder(root)),
            "Progman" | "WorkerW" => desktop_folder(),
            _ => None,
        }
    }
}

fn root_window_at_cursor() -> Option<HWND> {
    let mut pt = POINT::default();
    // SAFETY: pt 为有效可写的栈变量。
    unsafe { GetCursorPos(&mut pt) }.ok()?;
    // SAFETY: WindowFromPoint/GetAncestor 只读系统窗口树，句柄无效时返回空句柄。
    let hwnd = unsafe { WindowFromPoint(pt) };
    if hwnd.is_invalid() {
        return None;
    }
    // SAFETY: 同上。
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    (!root.is_invalid()).then_some(root)
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: buf 为栈上缓冲区，函数按其长度写入并返回写入字符数。
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// 在本线程初始化 STA COM 后运行 `f`，结束时反初始化（仅当本次初始化成功）。
fn with_com<T>(f: impl FnOnce() -> Option<T>) -> Option<T> {
    // SAFETY: 本线程首次或重复初始化 COM；失败（如已是 MTA）时不配对反初始化。
    let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    let result = f();
    if initialized {
        // SAFETY: 与上面成功的 CoInitializeEx 配对。
        unsafe { CoUninitialize() };
    }
    result
}

fn desktop_folder() -> Option<PathBuf> {
    // SAFETY: 传入已知文件夹 GUID 常量；成功返回的字符串用 CoTaskMemFree 释放。
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()?;
        let result = path.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(path.0 as *const _));
        result
    }
}

fn explorer_folder(root: HWND) -> Option<PathBuf> {
    // SAFETY: 以下均为 COM 接口调用：接口由 windows-rs 智能指针持有并在离开作用域时
    // Release；ITEMIDLIST 由 GetCurFolder 分配，转换路径后立即 CoTaskMemFree。
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).ok()?;
        let count = windows.Count().ok()?;
        let mut fallback = None;
        for i in 0..count {
            let Ok(item) = windows.Item(&VARIANT::from(i)) else {
                continue;
            };
            let Ok(browser_app) = item.cast::<IWebBrowserApp>() else {
                continue;
            };
            let Ok(handle) = browser_app.HWND() else {
                continue;
            };
            if handle.0 != root.0 as isize {
                continue;
            }
            let Some((path, visible)) = folder_of(&browser_app) else {
                continue;
            };
            if visible {
                return Some(path);
            }
            fallback.get_or_insert(path);
        }
        fallback
    }
}

/// 一个资源管理器标签的当前目录，及该标签当前是否可见（多标签时只有一个可见）。
///
/// # Safety
/// 调用线程已初始化 COM。
unsafe fn folder_of(browser_app: &IWebBrowserApp) -> Option<(PathBuf, bool)> {
    // SAFETY: 见函数约定；接口引用计数由 windows-rs 管理。
    unsafe {
        let provider: IServiceProvider = browser_app.cast().ok()?;
        let browser: IShellBrowser = provider.QueryService(&SID_STopLevelBrowser).ok()?;
        let visible = browser
            .GetWindow()
            .map(|tab| IsWindowVisible(tab).as_bool())
            .unwrap_or(true);
        let view = browser.QueryActiveShellView().ok()?;
        let folder_view: IFolderView = view.cast().ok()?;
        let folder: IPersistFolder2 = folder_view.GetFolder().ok()?;
        let pidl = folder.GetCurFolder().ok()?;
        let mut buf = [0u16; 260];
        let ok = SHGetPathFromIDListW(pidl, &mut buf).as_bool();
        CoTaskMemFree(Some(pidl as *const _));
        if !ok {
            return None; // 虚拟文件夹（此电脑、回收站等）没有文件系统路径
        }
        let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
        Some((
            PathBuf::from(String::from_utf16_lossy(&buf[..len])),
            visible,
        ))
    }
}
