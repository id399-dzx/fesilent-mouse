//! Windows 显示设置（用户要求，2026-12-16）：分辨率、刷新率、方向（`EnumDisplaySettingsExW` /
//! `ChangeDisplaySettingsExW`）与 HDR（`DisplayConfigGetDeviceInfo` / `DisplayConfigSetDeviceInfo`
//! 的高级颜色状态，Windows 10 1709 起）。显示器编号与亮度相同：活动显示路径的顺序 `out:{序号}`。

use ms_platform::display_modes::Rotation;

/// DEVMODE 的方向值（DMDO_*）↔ 方向。
pub(crate) fn rotation_from_dmdo(value: u32) -> Rotation {
    match value {
        1 => Rotation::Portrait,
        2 => Rotation::LandscapeFlipped,
        3 => Rotation::PortraitFlipped,
        _ => Rotation::Landscape,
    }
}

pub(crate) fn dmdo_from_rotation(rotation: Rotation) -> u32 {
    match rotation {
        Rotation::Landscape => 0,
        Rotation::Portrait => 1,
        Rotation::LandscapeFlipped => 2,
        Rotation::PortraitFlipped => 3,
    }
}

/// 横竖方向变化时宽高要互换（Windows 要求传入旋转后的宽高）。
pub(crate) fn dims_for(width: u32, height: u32, from: Rotation, to: Rotation) -> (u32, u32) {
    let portrait = |r: Rotation| matches!(r, Rotation::Portrait | Rotation::PortraitFlipped);
    if portrait(from) == portrait(to) {
        (width, height)
    } else {
        (height, width)
    }
}

#[cfg(target_os = "windows")]
pub use imp::WinDisplayModes;

#[cfg(target_os = "windows")]
mod imp {
    use ms_platform::display_modes::{
        DisplayMode, DisplayModes, DisplaySettings, Rotation, normalize_modes,
    };
    use ms_platform::{PlatformError, Result};
    use windows::Win32::Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
        DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE, DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO,
        DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL, DISPLAYCONFIG_PATH_INFO,
        DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
        DISPLAYCONFIG_TARGET_DEVICE_NAME, DisplayConfigGetDeviceInfo, DisplayConfigSetDeviceInfo,
        GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
    };
    use windows::Win32::Foundation::LUID;
    use windows::Win32::Graphics::Gdi::{
        CDS_TEST, CDS_UPDATEREGISTRY, ChangeDisplaySettingsExW, DEVMODE_DISPLAY_ORIENTATION,
        DEVMODEW, DISP_CHANGE_SUCCESSFUL, DM_DISPLAYFREQUENCY, DM_DISPLAYORIENTATION,
        DM_PELSHEIGHT, DM_PELSWIDTH, ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_FLAGS,
        ENUM_DISPLAY_SETTINGS_MODE, EnumDisplaySettingsExW,
    };
    use windows::core::PCWSTR;

    use super::{dims_for, dmdo_from_rotation, rotation_from_dmdo};

    struct Output {
        gdi_name: Vec<u16>,
        name: String,
        adapter: LUID,
        target: u32,
    }

    #[derive(Default)]
    pub struct WinDisplayModes {
        outputs: Vec<Output>,
    }

    impl WinDisplayModes {
        pub fn new() -> Self {
            Self::default()
        }

        fn output(&self, id: &str) -> Result<&Output> {
            id.strip_prefix("out:")
                .and_then(|i| i.parse::<usize>().ok())
                .and_then(|i| self.outputs.get(i))
                .ok_or_else(|| PlatformError::Api(format!("找不到显示器 {id}")))
        }
    }

    fn wide(w: &[u16]) -> String {
        let len = w.iter().position(|&c| c == 0).unwrap_or(w.len());
        String::from_utf16_lossy(&w[..len])
    }

    fn outputs() -> Vec<Output> {
        let (mut paths_len, mut modes_len) = (0u32, 0u32);
        // SAFETY: 先查大小再按大小分配并查询，长度如实回写；结构体头部的 size 与类型如实填写。
        unsafe {
            if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths_len, &mut modes_len)
                .is_err()
            {
                return Vec::new();
            }
            let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); paths_len as usize];
            let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); modes_len as usize];
            if QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut paths_len,
                paths.as_mut_ptr(),
                &mut modes_len,
                modes.as_mut_ptr(),
                None,
            )
            .is_err()
            {
                return Vec::new();
            }
            paths.truncate(paths_len as usize);
            // 手机屏的大小跟着手机走，由组件自己管：不列出来（F-1125，Mac 上也这样）
            let phone = crate::phone_display::screen().map(|screen| screen.device);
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
                if Some(source.viewGdiDeviceName) == phone {
                    continue;
                }
                let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
                target.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
                target.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
                target.header.adapterId = path.targetInfo.adapterId;
                target.header.id = path.targetInfo.id;
                let friendly = if DisplayConfigGetDeviceInfo(&mut target.header) == 0 {
                    wide(&target.monitorFriendlyDeviceName)
                } else {
                    String::new()
                };
                let internal =
                    path.targetInfo.outputTechnology == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL;
                let name = if internal {
                    "笔记本屏幕".to_string()
                } else if friendly.is_empty() {
                    "外接显示器".to_string()
                } else {
                    friendly
                };
                let mut gdi_name = source.viewGdiDeviceName.to_vec();
                if !gdi_name.contains(&0) {
                    gdi_name.push(0);
                }
                out.push(Output {
                    gdi_name,
                    name,
                    adapter: path.targetInfo.adapterId,
                    target: path.targetInfo.id,
                });
            }
            out
        }
    }

    fn devmode() -> DEVMODEW {
        DEVMODEW {
            dmSize: std::mem::size_of::<DEVMODEW>() as u16,
            ..Default::default()
        }
    }

    fn current(output: &Output) -> Option<DEVMODEW> {
        let mut dm = devmode();
        // SAFETY: gdi_name 以 0 结尾；dm 的 dmSize 已填。
        let ok = unsafe {
            EnumDisplaySettingsExW(
                PCWSTR(output.gdi_name.as_ptr()),
                ENUM_CURRENT_SETTINGS,
                &mut dm,
                ENUM_DISPLAY_SETTINGS_FLAGS(0),
            )
        };
        ok.as_bool().then_some(dm)
    }

    fn orientation(dm: &DEVMODEW) -> Rotation {
        // SAFETY: 显示器的 DEVMODE 用的是联合体里的显示器字段（Anonymous2）。
        rotation_from_dmdo(unsafe { dm.Anonymous1.Anonymous2.dmDisplayOrientation.0 })
    }

    fn mode_of(dm: &DEVMODEW) -> DisplayMode {
        DisplayMode {
            width: dm.dmPelsWidth,
            height: dm.dmPelsHeight,
            pixel_width: dm.dmPelsWidth,
            pixel_height: dm.dmPelsHeight,
            refresh_hz: if dm.dmDisplayFrequency > 1 {
                f64::from(dm.dmDisplayFrequency)
            } else {
                0.0
            },
        }
    }

    fn hdr_state(output: &Output) -> Option<bool> {
        let mut info = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO::default();
        info.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO;
        info.header.size = std::mem::size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>() as u32;
        info.header.adapterId = output.adapter;
        info.header.id = output.target;
        // SAFETY: 头部类型与大小如实填写；只读查询。
        let value = unsafe {
            if DisplayConfigGetDeviceInfo(&mut info.header) != 0 {
                return None;
            }
            info.Anonymous.value
        };
        let supported = value & 1 != 0;
        let enabled = value & 2 != 0;
        supported.then_some(enabled)
    }

    /// 先用 CDS_TEST 试一次，再写入注册表正式生效；失败返回驱动给的错误码。
    fn apply(output: &Output, dm: &DEVMODEW, what: &str) -> Result<()> {
        // SAFETY: gdi_name 以 0 结尾；dm 为完整 DEVMODEW，dmFields 只标了要改的字段。
        unsafe {
            let name = PCWSTR(output.gdi_name.as_ptr());
            let test = ChangeDisplaySettingsExW(name, Some(dm), None, CDS_TEST, None);
            if test != DISP_CHANGE_SUCCESSFUL {
                return Err(PlatformError::Api(format!(
                    "显示器不接受这个{what}（{}）",
                    test.0
                )));
            }
            let done = ChangeDisplaySettingsExW(name, Some(dm), None, CDS_UPDATEREGISTRY, None);
            if done != DISP_CHANGE_SUCCESSFUL {
                return Err(PlatformError::Api(format!("切换{what}失败（{}）", done.0)));
            }
        }
        tracing::info!(target: "mouseshare::display", display = %output.name, what, "显示设置：已切换");
        Ok(())
    }

    impl DisplayModes for WinDisplayModes {
        fn list(&mut self) -> Vec<DisplaySettings> {
            self.outputs = outputs();
            let mut out = Vec::new();
            for (index, output) in self.outputs.iter().enumerate() {
                let Some(cur) = current(output) else { continue };
                let rotation = orientation(&cur);
                let mut modes = Vec::new();
                for i in 0.. {
                    let mut dm = devmode();
                    // SAFETY: 同上；按序号枚举直到返回失败。
                    let ok = unsafe {
                        EnumDisplaySettingsExW(
                            PCWSTR(output.gdi_name.as_ptr()),
                            ENUM_DISPLAY_SETTINGS_MODE(i),
                            &mut dm,
                            ENUM_DISPLAY_SETTINGS_FLAGS(0),
                        )
                    };
                    if !ok.as_bool() {
                        break;
                    }
                    if dm.dmBitsPerPel != 0 && dm.dmBitsPerPel < 24 {
                        continue;
                    }
                    // 枚举出的模式按默认方向给宽高；换成当前方向，与 current 一致。
                    let mut mode = mode_of(&dm);
                    let (w, h) = dims_for(mode.width, mode.height, orientation(&dm), rotation);
                    mode.width = w;
                    mode.height = h;
                    mode.pixel_width = w;
                    mode.pixel_height = h;
                    modes.push(mode);
                }
                out.push(DisplaySettings {
                    id: format!("out:{index}"),
                    name: output.name.clone(),
                    current: mode_of(&cur),
                    modes: normalize_modes(modes),
                    rotation: Some(rotation),
                    hdr: hdr_state(output),
                });
            }
            tracing::info!(target: "mouseshare::display", count = out.len(), "显示设置：读取完成");
            out
        }

        fn set_mode(&mut self, id: &str, mode: &DisplayMode) -> Result<()> {
            let output = self.output(id)?;
            let mut dm =
                current(output).ok_or_else(|| PlatformError::Api("读不到当前显示设置".into()))?;
            dm.dmPelsWidth = mode.width;
            dm.dmPelsHeight = mode.height;
            dm.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT;
            if mode.refresh_hz > 0.0 {
                dm.dmDisplayFrequency = mode.refresh_hz.round() as u32;
                dm.dmFields |= DM_DISPLAYFREQUENCY;
            }
            apply(output, &dm, "分辨率")
        }

        fn set_rotation(&mut self, id: &str, rotation: Rotation) -> Result<()> {
            let output = self.output(id)?;
            let mut dm =
                current(output).ok_or_else(|| PlatformError::Api("读不到当前显示设置".into()))?;
            let (w, h) = dims_for(dm.dmPelsWidth, dm.dmPelsHeight, orientation(&dm), rotation);
            dm.dmPelsWidth = w;
            dm.dmPelsHeight = h;
            // 写联合体字段是安全的（Copy 类型）；显示器 DEVMODE 用的是其中的显示器字段。
            dm.Anonymous1.Anonymous2.dmDisplayOrientation =
                DEVMODE_DISPLAY_ORIENTATION(dmdo_from_rotation(rotation));
            dm.dmFields = DM_DISPLAYORIENTATION | DM_PELSWIDTH | DM_PELSHEIGHT;
            apply(output, &dm, "方向")
        }

        fn set_hdr(&mut self, id: &str, on: bool) -> Result<()> {
            let output = self.output(id)?;
            let mut state = DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE::default();
            state.header.r#type = DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE;
            state.header.size =
                std::mem::size_of::<DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE>() as u32;
            state.header.adapterId = output.adapter;
            state.header.id = output.target;
            state.Anonymous.value = u32::from(on);
            // SAFETY: 头部类型与大小如实填写。
            let code = unsafe { DisplayConfigSetDeviceInfo(&state.header) };
            if code != 0 {
                return Err(PlatformError::Api(format!("切换 HDR 失败（{code}）")));
            }
            tracing::info!(target: "mouseshare::display", display = %output.name, on, "显示设置：HDR 已切换");
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 方向值互转_横竖切换时宽高互换() {
        for r in Rotation::ALL {
            assert_eq!(rotation_from_dmdo(dmdo_from_rotation(r)), r);
        }
        assert_eq!(
            dims_for(1920, 1080, Rotation::Landscape, Rotation::Portrait),
            (1080, 1920)
        );
        assert_eq!(
            dims_for(1920, 1080, Rotation::Landscape, Rotation::LandscapeFlipped),
            (1920, 1080)
        );
        assert_eq!(
            dims_for(1080, 1920, Rotation::PortraitFlipped, Rotation::Landscape),
            (1920, 1080)
        );
    }
}
