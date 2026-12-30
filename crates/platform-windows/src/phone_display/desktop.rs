//! 接上、断开手机屏。走 Windows 自己的显示设置，不用管理员权限，也不和驱动说话。

use std::sync::Mutex;
use std::time::{Duration, Instant};

use ms_platform::{PlatformError, Result};
use windows::Win32::Foundation::{BOOL, LPARAM, POINTL, RECT};
use windows::Win32::Graphics::Gdi::{
    CDS_NORESET, CDS_TYPE, CDS_UPDATEREGISTRY, ChangeDisplaySettingsExW, DEVMODEW,
    DISP_CHANGE_SUCCESSFUL, DISPLAY_DEVICE_ATTACHED_TO_DESKTOP, DISPLAY_DEVICEW,
    DM_DISPLAYFREQUENCY, DM_PELSHEIGHT, DM_PELSWIDTH, DM_POSITION, ENUM_CURRENT_SETTINGS,
    ENUM_DISPLAY_SETTINGS_FLAGS, EnumDisplayDevicesW, EnumDisplayMonitors, EnumDisplaySettingsExW,
    GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CMONITORS};
use windows::core::PCWSTR;

use super::{Area, HZ, bounds, corner};

/// 换显示设置要让整个桌面重排，慢的机器要几秒。
const SETTLE: Duration = Duration::from_secs(8);

/// 装好的手机屏。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    /// 在桌面上占的位置；没接上就是 `None`
    pub area: Option<Area>,
    /// `\\.\DISPLAY5` 这样的名字，以 0 结尾
    pub(super) device: [u16; 32],
}

/// 找到手机屏；驱动没装、没启动就没有。
pub fn screen() -> Option<Screen> {
    (0..)
        .map_while(adapter)
        .find(is_ours)
        .map(|adapter| Screen {
            area: (adapter.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP
                == DISPLAY_DEVICE_ATTACHED_TO_DESKTOP)
                .then(|| area_of(&adapter.DeviceName))
                .flatten(),
            device: adapter.DeviceName,
        })
}

fn adapter(index: u32) -> Option<DISPLAY_DEVICEW> {
    let mut found = DISPLAY_DEVICEW {
        cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32,
        ..Default::default()
    };
    // SAFETY: found 的 cb 已填；第一个参数为空表示列出显示适配器。
    let ok = unsafe { EnumDisplayDevicesW(PCWSTR::null(), index, &mut found, 0) };
    ok.as_bool().then_some(found)
}

/// 名字来自驱动的 INF（`DeviceName`）。
fn is_ours(adapter: &DISPLAY_DEVICEW) -> bool {
    text(&adapter.DeviceString) == "Virtual Display Driver"
}

fn text(wide: &[u16]) -> String {
    let end = wide.iter().position(|c| *c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..end])
}

fn area_of(device: &[u16; 32]) -> Option<Area> {
    let mut mode = devmode();
    // SAFETY: device 是系统给的、以 0 结尾的名字；mode 的 dmSize 已填。
    let ok = unsafe {
        EnumDisplaySettingsExW(
            PCWSTR(device.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut mode,
            ENUM_DISPLAY_SETTINGS_FLAGS(0),
        )
    };
    if !ok.as_bool() || mode.dmPelsWidth == 0 {
        return None;
    }
    // SAFETY: 显示器的 DEVMODE 用的是联合体里的显示器字段（Anonymous2）。
    let at = unsafe { mode.Anonymous1.Anonymous2.dmPosition };
    Some(Area::new(
        at.x,
        at.y,
        mode.dmPelsWidth as i32,
        mode.dmPelsHeight as i32,
    ))
}

fn devmode() -> DEVMODEW {
    DEVMODEW {
        dmSize: std::mem::size_of::<DEVMODEW>() as u16,
        ..Default::default()
    }
}

/// 接上手机屏并设成 `size`（像素，要是 [`super::modes`] 里的一个）。已经接着就只换尺寸、挪位置。
/// `away_from_right` 见 [`corner`]。
pub fn attach(size: (u32, u32), away_from_right: bool) -> Result<Area> {
    let screen = screen().ok_or_else(|| PlatformError::Api("找不到手机屏的驱动".into()))?;
    let others: Vec<Area> = monitors()
        .into_iter()
        .filter(|(_, device)| *device != screen.device)
        .map(|(area, _)| area)
        .collect();
    let (left, top) = corner(&others, (size.0 as i32, size.1 as i32), away_from_right);
    let mut mode = devmode();
    mode.dmPelsWidth = size.0;
    mode.dmPelsHeight = size.1;
    mode.dmDisplayFrequency = HZ;
    mode.Anonymous1.Anonymous2.dmPosition = POINTL { x: left, y: top };
    mode.dmFields = DM_POSITION | DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY;
    apply(&screen.device, &mode)?;
    let settled = wait_for(|now| {
        now.filter(|area| {
            (area.right - area.left, area.bottom - area.top) == (size.0 as i32, size.1 as i32)
        })
    });
    match settled {
        Some(area) => {
            tracing::info!(target: "mouseshare::phone", ?area, wanted = ?(left, top), "手机屏已接上");
            Ok(area)
        }
        None => Err(PlatformError::Api(format!(
            "Windows 没有接上手机屏（现在是 {:?}）",
            self::screen().and_then(|s| s.area)
        ))),
    }
}

/// 断开手机屏；本来就没接上时什么都不做。上面的窗口由 Windows 挪回别的屏。
pub fn detach() -> Result<()> {
    let Some(screen) = screen().filter(|screen| screen.area.is_some()) else {
        return Ok(());
    };
    // 宽高都是 0 就是断开
    let mut mode = devmode();
    mode.dmFields = DM_POSITION | DM_PELSWIDTH | DM_PELSHEIGHT;
    apply(&screen.device, &mode)?;
    match wait_for(|now| now.is_none().then_some(())) {
        Some(()) => {
            tracing::info!(target: "mouseshare::phone", "手机屏已断开");
            Ok(())
        }
        None => Err(PlatformError::Api("Windows 没有断开手机屏".into())),
    }
}

/// 先记下这块屏的新设置，再让整个桌面一次生效。
fn apply(device: &[u16; 32], mode: &DEVMODEW) -> Result<()> {
    // SAFETY: device 以 0 结尾；mode 是完整的 DEVMODEW，dmFields 只标了要改的字段。
    // 第二次调用按文档传空，表示让记下的设置生效。
    let (noted, applied) = unsafe {
        let noted = ChangeDisplaySettingsExW(
            PCWSTR(device.as_ptr()),
            Some(mode),
            None,
            CDS_UPDATEREGISTRY | CDS_NORESET,
            None,
        );
        if noted != DISP_CHANGE_SUCCESSFUL {
            return Err(PlatformError::Api(format!(
                "Windows 不接受 {}×{} 的手机屏（{}）",
                mode.dmPelsWidth, mode.dmPelsHeight, noted.0
            )));
        }
        let applied = ChangeDisplaySettingsExW(PCWSTR::null(), None, None, CDS_TYPE(0), None);
        (noted, applied)
    };
    if applied != DISP_CHANGE_SUCCESSFUL {
        return Err(PlatformError::Api(format!(
            "显示设置没有生效（{}、{}）",
            noted.0, applied.0
        )));
    }
    Ok(())
}

/// 等桌面重排完。
fn wait_for<T>(ready: impl Fn(Option<Area>) -> Option<T>) -> Option<T> {
    let deadline = Instant::now() + SETTLE;
    loop {
        if let Some(done) = ready(screen().and_then(|screen| screen.area)) {
            return Some(done);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// 桌面上的每块屏和它的名字。
pub(super) fn monitors() -> Vec<(Area, [u16; 32])> {
    let mut found: Vec<(Area, [u16; 32])> = Vec::new();
    // SAFETY: 回调只在本调用期间执行，LPARAM 指向栈上的 found，回调内只追加元素。
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(collect), LPARAM(&raw mut found as isize));
    }
    found
}

unsafe extern "system" fn collect(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    let mut info = MONITORINFOEXW {
        monitorInfo: MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFOEXW>() as u32,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: data 是 monitors() 传入的 Vec 指针，仅在 EnumDisplayMonitors 期间有效；
    // info 带正确的 cbSize，系统按 EX 版本写入设备名。
    unsafe {
        if GetMonitorInfoW(monitor, (&raw mut info).cast()).as_bool() {
            let found = &mut *(data.0 as *mut Vec<(Area, [u16; 32])>);
            let rect = info.monitorInfo.rcMonitor;
            let area = Area {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            };
            found.push((area, info.szDevice));
        }
    }
    BOOL(1)
}

/// 桌面范围去掉手机屏；`all` 是系统报的整个桌面。穿屏按去掉以后的算，不然朝另一台的那条边会变远。
/// 每秒会问好几次，屏没变就用上次算的。
pub fn without_phone_screen(all: Area) -> Area {
    type Known = ((Area, i32), Area);
    static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
    // SAFETY: 只读查询屏的块数。
    let key = (all, unsafe { GetSystemMetrics(SM_CMONITORS) });
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, area)) = known.filter(|(at, _)| *at == key) {
        return area;
    }
    let screens = monitors();
    let areas: Vec<Area> = screens.iter().map(|(area, _)| *area).collect();
    // 正在重排，两边说的对不上：这次不算，也不记
    if bounds(&areas) != Some(all) {
        return all;
    }
    let phone = screen().map(|screen| screen.device);
    let others: Vec<Area> = screens
        .iter()
        .filter(|(_, device)| Some(*device) != phone)
        .map(|(area, _)| *area)
        .collect();
    let area = bounds(&others).unwrap_or(all);
    *known = Some((key, area));
    area
}
