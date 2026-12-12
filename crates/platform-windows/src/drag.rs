//! 跨屏拖放桥（T-508）Windows 侧：落点解析与落地后的选中 / 摆放。
//!
//! - 资源管理器窗口（`CabinetWClass` / `ExploreWClass`）：经 `IShellWindows` 找到同一顶层
//!   窗口的浏览器（Windows 11 多标签时优先可见标签），取 `IShellBrowser → IFolderView →
//!   IPersistFolder2` 当前目录。
//! - 桌面（`Progman` / `WorkerW`）：用户桌面目录，浏览器经 `FindWindowSW(SWC_DESKTOP)`。
//! - 光标正落在某个子文件夹图标上（UI 自动化命中列表项、且同名目录存在）：落进该子文件夹。
//! - 落地后：窗口里选中新文件；桌面上把它摆到松手处（`SelectAndPositionItems`）。
//!
//! COM 在调用线程上以 STA 初始化、用完反初始化，调用方在专用阻塞线程上调用。
//! **真机验证归 H-2**（AI 无法在本机运行 Windows Shell）。

#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};

use ms_platform::{DragBridge, DropKind, DropTarget};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, IDispatch, IServiceProvider,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, UIA_DataItemControlTypeId, UIA_ListItemControlTypeId,
};
use windows::Win32::UI::Shell::{
    CSIDL_DESKTOP, FOLDERID_Desktop, IFolderView, ILFindLastID, ILFree, IPersistFolder2,
    IShellBrowser, IShellWindows, IWebBrowserApp, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
    SHGetPathFromIDListW, SHParseDisplayName, SID_STopLevelBrowser, SVSI_DESELECTOTHERS,
    SVSI_ENSUREVISIBLE, SVSI_FOCUSED, SVSI_POSITIONITEM, SVSI_SELECT, SWC_DESKTOP,
    SWFO_NEEDDISPATCH, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GetAncestor, GetClassNameW, GetCursorPos, IsWindowVisible, WindowFromPoint,
};
use windows::core::{HSTRING, Interface};

/// 桌面上多个文件依次错开的距离（物理像素）。
const DESKTOP_SPREAD: i32 = 96;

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

    fn cancel_local_drag(&mut self) -> bool {
        // 对端注入的左键抬起也会落在接收条上（作为「已复制」处理），不必压住它。
        crate::drag_source::cancel();
        false
    }

    fn drop_target_at_cursor(&mut self) -> Option<DropTarget> {
        let pt = cursor()?;
        let root = root_window_at(pt)?;
        let (folder, kind) = match class_name(root).as_str() {
            "CabinetWClass" | "ExploreWClass" => (
                with_com(|| explorer_browser(root).and_then(|b| folder_of(&b)))?,
                DropKind::FolderWindow,
            ),
            "Progman" | "WorkerW" => (desktop_folder()?, DropKind::Desktop),
            _ => return None,
        };
        let point = (f64::from(pt.x), f64::from(pt.y));
        let window = root.0 as isize;
        if let Some(sub) = with_com(|| item_dir_at(pt, &folder)) {
            return Some(DropTarget {
                folder: sub,
                kind: DropKind::Subfolder,
                point,
                window,
            });
        }
        Some(DropTarget {
            folder,
            kind,
            point,
            window,
        })
    }

    fn after_drop(&mut self, file: &Path, target: &DropTarget, index: usize) {
        let place = match target.kind {
            DropKind::Subfolder => return,
            DropKind::FolderWindow => None,
            DropKind::Desktop => Some(POINT {
                x: target.point.0 as i32 + DESKTOP_SPREAD * index as i32,
                y: target.point.1 as i32,
            }),
        };
        let window = HWND(target.window as *mut core::ffi::c_void);
        let file = file.to_path_buf();
        with_com(|| {
            // 新文件出现在视图里要等资源管理器收到变更通知，失败就稍等重试。
            for _ in 0..8 {
                std::thread::sleep(std::time::Duration::from_millis(120));
                let browser = match target.kind {
                    DropKind::Desktop => desktop_browser(),
                    _ => explorer_browser(window),
                };
                if let Some(browser) = browser
                    && select_item(&browser, &file, place)
                {
                    return Some(());
                }
            }
            None
        });
    }
}

fn cursor() -> Option<POINT> {
    let mut pt = POINT::default();
    // SAFETY: pt 为有效可写的栈变量。
    unsafe { GetCursorPos(&mut pt) }.ok()?;
    Some(pt)
}

fn root_window_at(pt: POINT) -> Option<HWND> {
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

/// 某个 Shell 浏览器（资源管理器窗口或标签）的 `IShellBrowser`。
fn browser_of(dispatch: &IDispatch) -> Option<IShellBrowser> {
    // SAFETY: COM 接口调用，引用计数由 windows-rs 管理。
    unsafe {
        let provider: IServiceProvider = dispatch.cast().ok()?;
        provider.QueryService(&SID_STopLevelBrowser).ok()
    }
}

/// 顶层窗口 `root` 对应的资源管理器浏览器；多标签时优先当前可见的标签。
fn explorer_browser(root: HWND) -> Option<IShellBrowser> {
    // SAFETY: COM 接口调用，引用计数由 windows-rs 管理；调用线程已初始化 COM。
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).ok()?;
        let mut fallback = None;
        for i in 0..windows.Count().ok()? {
            let Ok(item) = windows.Item(&VARIANT::from(i)) else {
                continue;
            };
            let Ok(app) = item.cast::<IWebBrowserApp>() else {
                continue;
            };
            if app.HWND().map(|h| h.0) != Ok(root.0 as isize) {
                continue;
            }
            let Some(browser) = browser_of(&item) else {
                continue;
            };
            let visible = browser
                .GetWindow()
                .map(|tab| IsWindowVisible(tab).as_bool())
                .unwrap_or(true);
            if visible {
                return Some(browser);
            }
            fallback.get_or_insert(browser);
        }
        fallback
    }
}

/// 桌面的 Shell 浏览器。
fn desktop_browser() -> Option<IShellBrowser> {
    // SAFETY: COM 接口调用；VARIANT 由 windows-rs 管理释放。
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).ok()?;
        let loc = VARIANT::from(CSIDL_DESKTOP as i32);
        let empty = VARIANT::default();
        let mut hwnd = 0i32;
        let dispatch = windows
            .FindWindowSW(&loc, &empty, SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH)
            .ok()?;
        browser_of(&dispatch)
    }
}

fn folder_view(browser: &IShellBrowser) -> Option<IFolderView> {
    // SAFETY: COM 接口调用。
    unsafe { browser.QueryActiveShellView().ok()?.cast().ok() }
}

/// 浏览器当前目录；虚拟文件夹（此电脑、回收站等）没有文件系统路径，返回 None。
fn folder_of(browser: &IShellBrowser) -> Option<PathBuf> {
    // SAFETY: COM 接口调用；ITEMIDLIST 由 GetCurFolder 分配，转换后立即释放。
    unsafe {
        let folder: IPersistFolder2 = folder_view(browser)?.GetFolder().ok()?;
        let pidl = folder.GetCurFolder().ok()?;
        let mut buf = [0u16; 260];
        let ok = SHGetPathFromIDListW(pidl, &mut buf).as_bool();
        CoTaskMemFree(Some(pidl as *const _));
        if !ok {
            return None;
        }
        let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
        Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])))
    }
}

/// 光标正落在文件夹视图里的某个子文件夹图标上时返回该子文件夹。
/// UI 自动化命中点下元素（含其上两层父元素），取列表项的名字拼成路径，必须是已存在的目录。
fn item_dir_at(pt: POINT, folder: &Path) -> Option<PathBuf> {
    // SAFETY: COM 接口调用，引用计数由 windows-rs 管理；调用线程已初始化 COM。
    unsafe {
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_ALL).ok()?;
        let walker = uia.ControlViewWalker().ok()?;
        let mut element = uia.ElementFromPoint(pt).ok()?;
        for _ in 0..3 {
            let kind = element.CurrentControlType().ok()?;
            if kind == UIA_ListItemControlTypeId || kind == UIA_DataItemControlTypeId {
                let name = element.CurrentName().ok()?.to_string();
                let dir = folder.join(name.trim());
                return (!name.trim().is_empty() && dir.is_dir()).then_some(dir);
            }
            element = walker.GetParentElement(&element).ok()?;
        }
        None
    }
}

/// 在浏览器视图里选中 `file`；给了 `place`（屏幕坐标）就同时摆到该处。成功返回 true。
fn select_item(browser: &IShellBrowser, file: &Path, place: Option<POINT>) -> bool {
    // SAFETY: COM 接口调用；绝对 PIDL 由 SHParseDisplayName 分配、用完 ILFree；
    // 子项指针指向该 PIDL 内部，在释放前使用。
    unsafe {
        let Some(view) = folder_view(browser) else {
            return false;
        };
        let mut pidl = std::ptr::null_mut();
        let path = HSTRING::from(file.as_os_str());
        if SHParseDisplayName(&path, None, &mut pidl, 0, None).is_err() || pidl.is_null() {
            return false;
        }
        let child = ILFindLastID(pidl) as *const _;
        let mut flags =
            SVSI_SELECT.0 | SVSI_DESELECTOTHERS.0 | SVSI_ENSUREVISIBLE.0 | SVSI_FOCUSED.0;
        let mut client = None;
        if let Some(mut pt) = place
            && let Ok(shell_view) = browser.QueryActiveShellView()
            && let Ok(view_hwnd) = shell_view.GetWindow()
            && ScreenToClient(view_hwnd, &mut pt).as_bool()
        {
            flags |= SVSI_POSITIONITEM.0;
            client = Some(pt);
        }
        let result = view.SelectAndPositionItems(
            1,
            &child,
            client.as_ref().map(|p| p as *const POINT),
            flags as u32,
        );
        ILFree(Some(pidl as *const _));
        result.is_ok()
    }
}
