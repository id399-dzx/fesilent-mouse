//! Windows 显示器亮度（F-1068）。
//!
//! - 显示器清单、名字、是否笔记本自带屏：`QueryDisplayConfig` + `DisplayConfigGetDeviceInfo`。
//! - 外接显示器：DDC/CI（dxva2）只读写 VCP 0x10。
//! - 自带屏：电源方案里的「显示器亮度」（AC 与 DC 同写后重新激活方案使其生效）。

use ms_platform::brightness::{
    Brightness, DisplayBrightness, VCP_BRIGHTNESS, VCP_CONTRAST, VCP_INPUT_SOURCE, VCP_VOLUME,
    percent_from_vcp, vcp_from_percent,
};
use ms_platform::{PlatformError, Result};
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME,
    DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY, DestroyPhysicalMonitor, DisplayConfigGetDeviceInfo,
    GetDisplayConfigBufferSizes, GetNumberOfPhysicalMonitorsFromHMONITOR,
    GetPhysicalMonitorsFromHMONITOR, GetVCPFeatureAndVCPFeatureReply, PHYSICAL_MONITOR,
    QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig, SetVCPFeature,
};
use windows::Win32::Foundation::{BOOL, ERROR_SUCCESS, HLOCAL, LPARAM, LocalFree, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::System::Power::{
    PowerGetActiveScheme, PowerReadACValueIndex, PowerSetActiveScheme, PowerWriteACValueIndex,
    PowerWriteDCValueIndex,
};
use windows::core::GUID;

/// 电源方案「显示」子组与「显示器亮度」设置。
const VIDEO_SUBGROUP: GUID = GUID::from_u128(0x7516_b95f_f776_4464_8c53_0616_7f40_cc99);
const VIDEO_BRIGHTNESS: GUID = GUID::from_u128(0xaded_5e82_b909_4619_9949_f5d7_1dac_0bcb);

/// 一块活动显示器。
#[derive(Debug, Clone)]
struct Output {
    gdi_name: Vec<u16>,
    name: String,
    internal: bool,
    /// 外接显示器 DDC 读到的亮度/对比度/音量最大值（写入换算用）。
    vcp_max: Option<u32>,
    contrast_max: Option<u32>,
    volume_max: Option<u32>,
}

pub struct WinBrightness {
    outputs: Vec<Output>,
}

impl WinBrightness {
    pub fn new() -> Self {
        Self {
            outputs: Vec::new(),
        }
    }
}

impl Default for WinBrightness {
    fn default() -> Self {
        Self::new()
    }
}

/// 判断 `QueryDisplayConfig` 输出接口是否属于笔记本/一体机内建面板。
///
/// 现代独显直连 / MUX 笔记本的内建 OLED/LCD 面板多经 eDP（`DISPLAYPORT_EMBEDDED`，0xB）
/// 或 LVDS / UDI_EMBEDDED 连接，而不仅限于旧式 `INTERNAL`（0x80000000）。
fn is_internal_output_technology(tech: DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY) -> bool {
    matches!(
        tech,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS
            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED
    )
}

fn wide_to_string(w: &[u16]) -> String {
    let len = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..len])
}

/// 活动显示路径：每条取源 GDI 名、目标友好名、是否自带屏。
fn active_outputs() -> std::result::Result<Vec<Output>, String> {
    let (mut paths_len, mut modes_len) = (0u32, 0u32);
    // SAFETY: 只读查询缓冲区大小；随后按返回大小分配并查询，长度如实回写。
    unsafe {
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths_len, &mut modes_len)
            .ok()
            .map_err(|e| format!("查询显示配置大小失败：{e}"))?;
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); paths_len as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); modes_len as usize];
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut paths_len,
            paths.as_mut_ptr(),
            &mut modes_len,
            modes.as_mut_ptr(),
            None,
        )
        .ok()
        .map_err(|e| format!("查询显示配置失败：{e}"))?;
        paths.truncate(paths_len as usize);
        let mut out = Vec::new();
        for path in &paths {
            let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            source.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            source.header.size = std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            source.header.adapterId = path.sourceInfo.adapterId;
            source.header.id = path.sourceInfo.id;
            if DisplayConfigGetDeviceInfo(&mut source.header) != 0 {
                continue;
            }
            let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            target.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            target.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            target.header.adapterId = path.targetInfo.adapterId;
            target.header.id = path.targetInfo.id;
            let friendly = if DisplayConfigGetDeviceInfo(&mut target.header) == 0 {
                wide_to_string(&target.monitorFriendlyDeviceName)
            } else {
                String::new()
            };
            let internal = is_internal_output_technology(path.targetInfo.outputTechnology);
            let name = if internal {
                "笔记本屏幕".to_string()
            } else if friendly.is_empty() {
                "外接显示器".to_string()
            } else {
                friendly
            };
            out.push(Output {
                gdi_name: source.viewGdiDeviceName.to_vec(),
                name,
                internal,
                vcp_max: None,
                contrast_max: None,
                volume_max: None,
            });
        }
        Ok(out)
    }
}

/// GDI 设备名 → HMONITOR。
fn monitor_for(gdi_name: &[u16]) -> Option<HMONITOR> {
    struct Search<'a> {
        name: &'a [u16],
        found: Option<HMONITOR>,
    }
    unsafe extern "system" fn visit(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        let mut info = MONITORINFOEXW {
            monitorInfo: MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFOEXW>() as u32,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: data 指向 monitor_for 栈上的 Search，只在 EnumDisplayMonitors 期间使用；
        // info 带正确 cbSize。
        unsafe {
            let search = &mut *(data.0 as *mut Search);
            if GetMonitorInfoW(monitor, (&raw mut info).cast()).as_bool()
                && wide_to_string(&info.szDevice) == wide_to_string(search.name)
            {
                search.found = Some(monitor);
                return BOOL(0);
            }
        }
        BOOL(1)
    }
    let mut search = Search {
        name: gdi_name,
        found: None,
    };
    // SAFETY: 回调只在本调用期间执行，LPARAM 指向栈上的 search。
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(visit), LPARAM(&raw mut search as isize));
    }
    search.found
}

/// 对某块显示器的第一个物理显示器句柄执行操作，用完销毁。
fn with_physical<T>(
    monitor: HMONITOR,
    f: impl FnOnce(windows::Win32::Foundation::HANDLE) -> std::result::Result<T, String>,
) -> std::result::Result<T, String> {
    let mut count = 0u32;
    // SAFETY: 句柄数组长度来自系统；用完逐个 DestroyPhysicalMonitor。
    unsafe {
        GetNumberOfPhysicalMonitorsFromHMONITOR(monitor, &mut count)
            .map_err(|e| format!("取物理显示器数量失败：{e}"))?;
        if count == 0 {
            return Err("没有物理显示器句柄".into());
        }
        let mut physical = vec![PHYSICAL_MONITOR::default(); count as usize];
        GetPhysicalMonitorsFromHMONITOR(monitor, &mut physical)
            .map_err(|e| format!("取物理显示器句柄失败：{e}"))?;
        let result = f(physical[0].hPhysicalMonitor);
        for p in &physical {
            let _ = DestroyPhysicalMonitor(p.hPhysicalMonitor);
        }
        result
    }
}

fn ddc_read_vcp(monitor: HMONITOR, vcp: u8) -> std::result::Result<(u32, u32), String> {
    with_physical(monitor, |handle| {
        let (mut cur, mut max) = (0u32, 0u32);
        // SAFETY: handle 为有效物理显示器句柄；输出参数为栈上变量。
        let ok =
            unsafe { GetVCPFeatureAndVCPFeatureReply(handle, vcp, None, &mut cur, Some(&mut max)) };
        if ok == 0 {
            Err("显示器没有响应 DDC/CI（可能未在显示器菜单里开启）".into())
        } else {
            Ok((cur, max))
        }
    })
}

fn ddc_write_vcp(monitor: HMONITOR, vcp: u8, value: u32) -> std::result::Result<(), String> {
    with_physical(monitor, |handle| {
        // SAFETY: handle 为有效物理显示器句柄。
        let ok = unsafe { SetVCPFeature(handle, vcp, value) };
        if ok == 0 {
            Err("DDC/CI 写入失败".into())
        } else {
            Ok(())
        }
    })
}

/// 当前电源方案的 GUID（用完 LocalFree）。
fn with_scheme<T>(
    f: impl FnOnce(&GUID) -> std::result::Result<T, String>,
) -> std::result::Result<T, String> {
    let mut scheme: *mut GUID = std::ptr::null_mut();
    // SAFETY: 系统分配 scheme，用完 LocalFree；只读其中的 GUID。
    unsafe {
        let status = PowerGetActiveScheme(None, &mut scheme);
        if status != ERROR_SUCCESS || scheme.is_null() {
            return Err(format!("取当前电源方案失败：{status:?}"));
        }
        let result = f(&*scheme);
        let _ = LocalFree(Some(HLOCAL(scheme.cast())));
        result
    }
}

fn internal_read() -> std::result::Result<u32, String> {
    with_scheme(|scheme| {
        let mut value = 0u32;
        // SAFETY: GUID 引用有效；输出为栈上 u32。
        let status = unsafe {
            PowerReadACValueIndex(
                None,
                Some(scheme),
                Some(&VIDEO_SUBGROUP),
                Some(&VIDEO_BRIGHTNESS),
                &mut value,
            )
        };
        if status == ERROR_SUCCESS {
            Ok(value.min(100))
        } else {
            Err(format!("读取电源方案亮度失败：{status:?}"))
        }
    })
}

fn internal_write(percent: u32) -> std::result::Result<(), String> {
    with_scheme(|scheme| {
        // SAFETY: GUID 引用有效；写入后重新激活方案让亮度立即生效。
        unsafe {
            let ac = PowerWriteACValueIndex(
                None,
                scheme,
                Some(&VIDEO_SUBGROUP),
                Some(&VIDEO_BRIGHTNESS),
                percent,
            );
            let dc = PowerWriteDCValueIndex(
                None,
                scheme,
                Some(&VIDEO_SUBGROUP),
                Some(&VIDEO_BRIGHTNESS),
                percent,
            );
            if ac != ERROR_SUCCESS || dc != 0 {
                return Err(format!("写入电源方案亮度失败：AC {ac:?} DC {dc:?}"));
            }
            let applied = PowerSetActiveScheme(None, Some(scheme));
            if applied != ERROR_SUCCESS {
                return Err(format!("重新激活电源方案失败：{applied:?}"));
            }
        }
        Ok(())
    })
}

impl Brightness for WinBrightness {
    fn list(&mut self) -> Vec<DisplayBrightness> {
        let outputs = match active_outputs() {
            Ok(outputs) => outputs,
            Err(reason) => {
                tracing::warn!(target: "mouseshare::win", %reason, "亮度：枚举显示器失败");
                return Vec::new();
            }
        };
        self.outputs = outputs;
        let mut out = Vec::new();
        for (index, output) in self.outputs.iter_mut().enumerate() {
            let mut contrast = None;
            let mut volume = None;
            let mut input_source = None;
            let (percent, unsupported, method) = if output.internal {
                match internal_read() {
                    Ok(value) => (Some(value as u8), None, "电源方案"),
                    Err(reason) => (None, Some(reason), "电源方案"),
                }
            } else {
                match monitor_for(&output.gdi_name)
                    .ok_or_else(|| "找不到显示器句柄".to_string())
                    .and_then(|monitor| {
                        let bri = ddc_read_vcp(monitor, VCP_BRIGHTNESS)?;
                        let con = ddc_read_vcp(monitor, VCP_CONTRAST).ok();
                        let vol = ddc_read_vcp(monitor, VCP_VOLUME).ok();
                        let inp = ddc_read_vcp(monitor, VCP_INPUT_SOURCE)
                            .ok()
                            .map(|(cur, _)| (cur & 0xFF) as u16)
                            .filter(|c| *c != 0);
                        Ok((bri, con, vol, inp))
                    }) {
                    Ok(((cur, max), con, vol, inp)) => {
                        output.vcp_max = Some(max);
                        if let Some((c_cur, c_max)) = con {
                            output.contrast_max = Some(c_max);
                            contrast = Some(percent_from_vcp(c_cur, c_max));
                        }
                        if let Some((v_cur, v_max)) = vol {
                            output.volume_max = Some(v_max);
                            volume = Some(percent_from_vcp(v_cur, v_max));
                        }
                        input_source = inp;
                        (Some(percent_from_vcp(cur, max)), None, "DDC/CI")
                    }
                    Err(reason) => (None, Some(reason), "DDC/CI"),
                }
            };
            tracing::info!(
                target: "mouseshare::win",
                name = %output.name, method, percent = ?percent, contrast = ?contrast, volume = ?volume, input = ?input_source, unsupported = ?unsupported,
                "亮度：显示器"
            );
            out.push(DisplayBrightness {
                id: format!("out:{index}"),
                name: output.name.clone(),
                percent,
                estimated: false,
                unsupported,
                is_external: !output.internal,
                contrast,
                volume,
                input_source,
            });
        }
        out
    }

    fn set(&mut self, id: &str, percent: u8) -> Result<()> {
        let index: usize = id
            .strip_prefix("out:")
            .and_then(|n| n.parse().ok())
            .ok_or_else(|| PlatformError::Api(format!("未知显示器 {id}")))?;
        let output = self
            .outputs
            .get(index)
            .ok_or_else(|| PlatformError::Api(format!("显示器 {id} 已不存在")))?;
        let result = if output.internal {
            internal_write(u32::from(percent.min(100)))
        } else {
            monitor_for(&output.gdi_name)
                .ok_or_else(|| "找不到显示器句柄".to_string())
                .and_then(|monitor| {
                    ddc_write_vcp(
                        monitor,
                        VCP_BRIGHTNESS,
                        vcp_from_percent(percent, output.vcp_max.unwrap_or(100)),
                    )
                })
        };
        result.map_err(PlatformError::Api)
    }

    fn set_contrast(&mut self, id: &str, percent: u8) -> Result<()> {
        let index: usize = id
            .strip_prefix("out:")
            .and_then(|n| n.parse().ok())
            .ok_or_else(|| PlatformError::Api(format!("未知显示器 {id}")))?;
        let output = self
            .outputs
            .get(index)
            .ok_or_else(|| PlatformError::Api(format!("显示器 {id} 已不存在")))?;
        if output.internal {
            return Err(PlatformError::Api("内建屏不支持对比度调节".into()));
        }
        monitor_for(&output.gdi_name)
            .ok_or_else(|| PlatformError::Api("找不到显示器句柄".into()))
            .and_then(|monitor| {
                ddc_write_vcp(
                    monitor,
                    VCP_CONTRAST,
                    vcp_from_percent(percent, output.contrast_max.unwrap_or(100)),
                )
                .map_err(PlatformError::Api)
            })
    }

    fn set_volume(&mut self, id: &str, percent: u8) -> Result<()> {
        let index: usize = id
            .strip_prefix("out:")
            .and_then(|n| n.parse().ok())
            .ok_or_else(|| PlatformError::Api(format!("未知显示器 {id}")))?;
        let output = self
            .outputs
            .get(index)
            .ok_or_else(|| PlatformError::Api(format!("显示器 {id} 已不存在")))?;
        if output.internal {
            return Err(PlatformError::Api("内建屏请使用系统音量调节".into()));
        }
        monitor_for(&output.gdi_name)
            .ok_or_else(|| PlatformError::Api("找不到显示器句柄".into()))
            .and_then(|monitor| {
                ddc_write_vcp(
                    monitor,
                    VCP_VOLUME,
                    vcp_from_percent(percent, output.volume_max.unwrap_or(100)),
                )
                .map_err(PlatformError::Api)
            })
    }

    fn set_input_source(&mut self, id: &str, code: u16) -> Result<()> {
        let index: usize = id
            .strip_prefix("out:")
            .and_then(|n| n.parse().ok())
            .ok_or_else(|| PlatformError::Api(format!("未知显示器 {id}")))?;
        let output = self
            .outputs
            .get(index)
            .ok_or_else(|| PlatformError::Api(format!("显示器 {id} 已不存在")))?;
        if output.internal {
            return Err(PlatformError::Api("内建屏不支持切换信号源".into()));
        }
        monitor_for(&output.gdi_name)
            .ok_or_else(|| PlatformError::Api("找不到显示器句柄".into()))
            .and_then(|monitor| {
                ddc_write_vcp(monitor, VCP_INPUT_SOURCE, u32::from(code))
                    .map_err(PlatformError::Api)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Devices::Display::{
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EXTERNAL, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI,
    };

    #[test]
    fn 识别内建面板接口类型含edp与lvds() {
        assert!(is_internal_output_technology(
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
        ));
        assert!(is_internal_output_technology(
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
        ));
        assert!(is_internal_output_technology(
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS
        ));
        assert!(is_internal_output_technology(
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED
        ));
        assert!(!is_internal_output_technology(
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI
        ));
        assert!(!is_internal_output_technology(
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EXTERNAL
        ));
    }
}
