//! 接上、断开手机屏。走 Windows 自己的显示设置，不用管理员权限，也不和驱动说话。

use std::sync::Mutex;
use std::time::{Duration, Instant};

use ms_platform::{PlatformError, Result};
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
    DISPLAYCONFIG_DEVICE_INFO_TYPE, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo, DisplayConfigSetDeviceInfo,
    GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows::Win32::Foundation::{BOOL, LPARAM, LUID, POINTL, RECT};
use windows::Win32::Graphics::Gdi::{
    CDS_NORESET, CDS_TYPE, CDS_UPDATEREGISTRY, ChangeDisplaySettingsExW, DEVMODEW,
    DISP_CHANGE_SUCCESSFUL, DISPLAY_DEVICE_ATTACHED_TO_DESKTOP, DISPLAY_DEVICEW,
    DM_DISPLAYFREQUENCY, DM_PELSHEIGHT, DM_PELSWIDTH, DM_POSITION, ENUM_CURRENT_SETTINGS,
    ENUM_DISPLAY_SETTINGS_FLAGS, ENUM_DISPLAY_SETTINGS_MODE, EnumDisplayDevicesW,
    EnumDisplayMonitors, EnumDisplaySettingsExW, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    MONITORINFOEXW,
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

/// 屏已经向 Windows 报到，能接上了：这时才列得出尺寸。驱动启动以后要过一会儿才有。
pub(super) fn arrived(screen: &Screen) -> bool {
    let mut mode = devmode();
    // SAFETY: 名字以 0 结尾；mode 的 dmSize 已填。
    let ok = unsafe {
        EnumDisplaySettingsExW(
            PCWSTR(screen.device.as_ptr()),
            ENUM_DISPLAY_SETTINGS_MODE(0),
            &mut mode,
            ENUM_DISPLAY_SETTINGS_FLAGS(0),
        )
    };
    ok.as_bool() && mode.dmPelsWidth != 0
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
    // 刚装好、刚开机时要等它报到
    let screen = wait_for(|now| now.filter(arrived)).ok_or_else(|| {
        PlatformError::Api(format!("手机屏没有出现（驱动 {:?}）", super::state()))
    })?;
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
    let wanted = (size.0 as i32, size.1 as i32);
    let settled = wait_for(|now| {
        now?.area
            .filter(|area| (area.right - area.left, area.bottom - area.top) == wanted)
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

/// 手机屏接着，而且没有和别的屏共用一段边。插拔显示器以后可能就不是了，重新 [`attach`] 一次就好。
pub fn in_place() -> bool {
    let Some(Screen {
        device,
        area: Some(area),
    }) = screen()
    else {
        return false;
    };
    let others = monitors();
    let mut others = others.iter().filter(|(_, other)| *other != device);
    !others.any(|(other, _)| area.joins(other))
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
    match wait_for(|now| now.is_none_or(|s| s.area.is_none()).then_some(())) {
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

/// 等手机屏变成想要的样子。
fn wait_for<T>(ready: impl Fn(Option<Screen>) -> Option<T>) -> Option<T> {
    let deadline = Instant::now() + SETTLE;
    loop {
        if let Some(done) = ready(screen()) {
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

/// Windows 的显示设置就是用这两条没写进文档的查询读、改缩放比例的，编号从 Windows 10 起没变过。
const GET_SCALE: DISPLAYCONFIG_DEVICE_INFO_TYPE = DISPLAYCONFIG_DEVICE_INFO_TYPE(-3);
const SET_SCALE: DISPLAYCONFIG_DEVICE_INFO_TYPE = DISPLAYCONFIG_DEVICE_INFO_TYPE(-4);

/// 三个数都是和推荐值差几档，见 [`super::scale_steps`]。
#[repr(C)]
struct GetScale {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    min: i32,
    now: i32,
    max: i32,
}

#[repr(C)]
struct SetScale {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    steps: i32,
}

/// 把手机屏的缩放设成 `percent`，只动这一块。Windows 按尺寸限制最大能放多大，超过就用最大的；返回实际的。
pub fn set_scale(percent: u32) -> Result<u32> {
    let failed = |what: &str, code: i32| PlatformError::Api(format!("{what}（{code}）"));
    let (adapter, source) = screen()
        .and_then(|screen| source_of(&screen.device))
        .ok_or_else(|| PlatformError::Api("手机屏没有接上".into()))?;
    let header = |kind, size: usize| DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: kind,
        size: size as u32,
        adapterId: adapter,
        id: source,
    };
    let mut range = GetScale {
        header: header(GET_SCALE, std::mem::size_of::<GetScale>()),
        min: 0,
        now: 0,
        max: 0,
    };
    // SAFETY: 头部的种类和大小如实填写，结构体按 C 布局。
    let read = unsafe { DisplayConfigGetDeviceInfo(&mut range.header) };
    if read != 0 {
        return Err(failed("读不到手机屏的缩放", read));
    }
    let (steps, actual) = super::scale_steps(range.min, range.max, percent);
    if steps != range.now {
        let change = SetScale {
            header: header(SET_SCALE, std::mem::size_of::<SetScale>()),
            steps,
        };
        // SAFETY: 同上。
        let set = unsafe { DisplayConfigSetDeviceInfo(&change.header) };
        if set != 0 {
            return Err(failed("改不了手机屏的缩放", set));
        }
    }
    tracing::info!(target: "mouseshare::phone", percent, actual, min = range.min, max = range.max, "手机屏的缩放已设好");
    Ok(actual)
}

/// 这个名字的屏在显示配置里的编号；没接上就没有。
fn source_of(device: &[u16; 32]) -> Option<(LUID, u32)> {
    let (mut path_count, mut mode_count) = (0, 0);
    // SAFETY: 先查大小，再按大小分配并查询，实际个数由系统写回；结构体头部的大小与种类如实填写。
    unsafe {
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
            .ok()
            .ok()?;
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        )
        .ok()
        .ok()?;
        paths.truncate(path_count as usize);
        paths.iter().find_map(|path| {
            let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            name.header.size = std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            name.header.adapterId = path.sourceInfo.adapterId;
            name.header.id = path.sourceInfo.id;
            let found = DisplayConfigGetDeviceInfo(&mut name.header) == 0
                && text(&name.viewGdiDeviceName) == text(device);
            found.then_some((path.sourceInfo.adapterId, path.sourceInfo.id))
        })
    }
}
