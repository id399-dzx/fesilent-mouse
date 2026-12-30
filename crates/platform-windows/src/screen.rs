//! Windows 屏幕信息（GetSystemMetrics 虚拟桌面；DEVELOPMENT.md §3.1，FR-204）。
//! 仅在 Windows 编译。键盘布局标识 v1 返回空（不误报）。

use ms_platform::{PhysicalMonitor, Rect, Result, ScreenInfo, VirtualScreen};

use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

use crate::phone_display::{self, Area, without_phone_screen};

pub struct WinScreenInfo;

impl WinScreenInfo {
    pub fn new() -> Self {
        Self
    }
}

impl Default for WinScreenInfo {
    fn default() -> Self {
        Self::new()
    }
}

impl ScreenInfo for WinScreenInfo {
    /// 整个桌面的范围，不算手机屏：它在角落里占着地方，算进去穿屏的边就错位了（F-1124）。
    fn virtual_screen(&mut self) -> Result<VirtualScreen> {
        // SAFETY: 查询虚拟桌面矩形（物理像素），无副作用
        let (x, y, w, h) = unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        };
        Ok(VirtualScreen {
            rect: rect_of(without_phone_screen(Area::new(x, y, w, h))),
            scale: 1.0,
        })
    }

    fn coordinate_scale(&mut self) -> f32 {
        // SAFETY: 只读查询系统 DPI，无参数、无副作用；进程已声明 Per-Monitor V2 感知。
        let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForSystem() };
        if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
    }

    fn keyboard_layout(&mut self) -> Result<String> {
        Ok(String::new()) // v1：未知
    }

    /// 各显示器物理像素矩形 + EDID 毫米尺寸（F-1067）。读不到的显示器毫米为 0，
    /// `source` 写清断在哪一步，真机日志一次即可定位。
    fn monitors_physical(&mut self) -> Vec<PhysicalMonitor> {
        let phone = phone_display::screen()
            .and_then(|screen| screen.area)
            .map(rect_of);
        let mut monitors = physical::monitors();
        monitors.retain(|monitor| Some(monitor.rect) != phone);
        monitors
    }
}

fn rect_of(area: Area) -> Rect {
    Rect {
        x: f64::from(area.left),
        y: f64::from(area.top),
        w: f64::from(area.right - area.left),
        h: f64::from(area.bottom - area.top),
    }
}

mod physical {
    use ms_platform::{PhysicalMonitor, Rect};
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        DICS_FLAG_GLOBAL, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, DIREG_DEV, HDEVINFO,
        SP_DEVICE_INTERFACE_DATA, SP_DEVINFO_DATA, SetupDiDestroyDeviceInfoList,
        SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW, SetupDiOpenDevRegKey,
        SetupDiOpenDeviceInterfaceW,
    };
    use windows::Win32::Foundation::{BOOL, ERROR_SUCCESS, LPARAM, RECT};
    use windows::Win32::Graphics::Gdi::{
        DISPLAY_DEVICEW, EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR,
        MONITORINFO, MONITORINFOEXW,
    };
    use windows::Win32::System::Registry::{KEY_READ, RegCloseKey, RegQueryValueExW};
    use windows::Win32::UI::WindowsAndMessaging::EDD_GET_DEVICE_INTERFACE_NAME;
    use windows::core::{GUID, PCWSTR, w};

    use crate::edid::{edid_size_mm, orient_edid_mm};

    /// GUID_DEVINTERFACE_MONITOR {E6F07B5F-EE97-4A90-B076-33F57BF4EAA7}。
    const MONITOR_INTERFACE: GUID = GUID::from_u128(0xe6f0_7b5f_ee97_4a90_b076_33f5_7bf4_eaa7);
    /// DISPLAY_DEVICE_ACTIVE：该显示器正在输出画面。
    const DISPLAY_DEVICE_ACTIVE: u32 = 0x1;

    pub(super) fn monitors() -> Vec<PhysicalMonitor> {
        let mut found: Vec<(RECT, [u16; 32])> = Vec::new();
        // SAFETY: 回调只在本调用期间执行，LPARAM 指向栈上的 found，回调内只追加元素。
        unsafe {
            let _ = EnumDisplayMonitors(None, None, Some(collect), LPARAM(&raw mut found as isize));
        }
        found
            .into_iter()
            .map(|(rect, device)| {
                let pixel_w = f64::from(rect.right - rect.left);
                let pixel_h = f64::from(rect.bottom - rect.top);
                let (width_mm, height_mm, source) = match edid_for(&device) {
                    Ok(edid) => match edid_size_mm(&edid) {
                        Some((w, h, source)) => {
                            let (ow, oh) = orient_edid_mm(w, h, pixel_w, pixel_h);
                            (ow, oh, source.to_string())
                        }
                        None => (0.0, 0.0, "EDID 里没有尺寸".to_string()),
                    },
                    Err(reason) => (0.0, 0.0, reason),
                };
                PhysicalMonitor {
                    rect: Rect {
                        x: f64::from(rect.left),
                        y: f64::from(rect.top),
                        w: pixel_w,
                        h: pixel_h,
                    },
                    width_mm,
                    height_mm,
                    source,
                }
            })
            .collect()
    }

    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let mut info = MONITORINFOEXW {
            monitorInfo: MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFOEXW>() as u32,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: data 为 monitors() 传入的 Vec 指针，仅在 EnumDisplayMonitors 期间有效；
        // info 为带正确 cbSize 的 MONITORINFOEXW，系统按 EX 版本写入设备名。
        unsafe {
            if GetMonitorInfoW(monitor, (&raw mut info).cast()).as_bool() {
                let found = &mut *(data.0 as *mut Vec<(RECT, [u16; 32])>);
                found.push((info.monitorInfo.rcMonitor, info.szDevice));
            }
        }
        BOOL(1)
    }

    /// 显示器设备名（如 `\\.\DISPLAY1`）→ 设备接口路径 → 设备注册表键里的 EDID。
    fn edid_for(device: &[u16; 32]) -> Result<Vec<u8>, String> {
        let path = interface_path(device)?;
        // SAFETY: 设备信息集在本函数末尾销毁；接口与设备数据结构带正确 cbSize；
        // 注册表键用完即关；EDID 缓冲区大小如实传入。
        unsafe {
            let set: HDEVINFO = SetupDiGetClassDevsW(
                Some(&MONITOR_INTERFACE),
                PCWSTR::null(),
                None,
                DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
            )
            .map_err(|e| format!("枚举显示器设备失败：{e}"))?;
            let result = (|| {
                let mut iface = SP_DEVICE_INTERFACE_DATA {
                    cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                    ..Default::default()
                };
                SetupDiOpenDeviceInterfaceW(set, PCWSTR(path.as_ptr()), 0, Some(&mut iface))
                    .map_err(|e| format!("打开显示器设备接口失败：{e}"))?;
                let mut devinfo = SP_DEVINFO_DATA {
                    cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
                    ..Default::default()
                };
                // 不取接口详情，只要顺带填好的 devinfo；缓冲区为空时返回「缓冲区不足」属正常。
                let _ = SetupDiGetDeviceInterfaceDetailW(
                    set,
                    &iface,
                    None,
                    0,
                    None,
                    Some(&mut devinfo),
                );
                let key = SetupDiOpenDevRegKey(
                    set,
                    &devinfo,
                    DICS_FLAG_GLOBAL.0,
                    0,
                    DIREG_DEV,
                    KEY_READ.0,
                )
                .map_err(|e| format!("打开显示器注册表键失败：{e}"))?;
                let mut data = vec![0u8; 512];
                let mut size = data.len() as u32;
                let status = RegQueryValueExW(
                    key,
                    w!("EDID"),
                    None,
                    None,
                    Some(data.as_mut_ptr()),
                    Some(&mut size),
                );
                let _ = RegCloseKey(key);
                if status != ERROR_SUCCESS {
                    return Err(format!("读取 EDID 失败：{status:?}"));
                }
                data.truncate(size as usize);
                Ok(data)
            })();
            let _ = SetupDiDestroyDeviceInfoList(set);
            result
        }
    }

    /// 显示器设备名下第一个处于活动状态的显示器的设备接口路径（以 NUL 结尾）。
    fn interface_path(device: &[u16; 32]) -> Result<Vec<u16>, String> {
        for index in 0..8u32 {
            let mut info = DISPLAY_DEVICEW {
                cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            // SAFETY: device 为 GetMonitorInfoW 写入的以 NUL 结尾的设备名；info 带正确 cb。
            let ok = unsafe {
                EnumDisplayDevicesW(
                    PCWSTR(device.as_ptr()),
                    index,
                    &mut info,
                    EDD_GET_DEVICE_INTERFACE_NAME,
                )
            };
            if !ok.as_bool() {
                break;
            }
            if info.StateFlags.0 & DISPLAY_DEVICE_ACTIVE != 0 {
                let len = info.DeviceID.iter().position(|&c| c == 0).unwrap_or(0);
                if len > 0 {
                    return Ok(info.DeviceID[..=len].to_vec());
                }
            }
        }
        Err("找不到该显示器的设备接口".to_string())
    }
}
