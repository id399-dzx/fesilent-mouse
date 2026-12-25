//! macOS 显示设置（用户要求，2026-12-16）：分辨率与刷新率，CoreGraphics 公开接口
//! （`CGDisplayCopyAllDisplayModes` / `CGConfigureDisplayWithDisplayMode`）。
//! macOS 没有公开的旋转、HDR 接口，这两项返回 None，由界面引导到系统设置。

use std::ffi::c_void;

use core_foundation::base::TCFType as _;
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::string::CFString;
use ms_platform::display_modes::{
    DisplayMode, DisplayModes, DisplaySettings, Rotation, normalize_modes,
};
use ms_platform::{PlatformError, Result};

type CGDirectDisplayID = u32;
type CGDisplayModeRef = *const c_void;
type CFArrayRef = *const c_void;
type CGDisplayConfigRef = *mut c_void;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGGetActiveDisplayList(max: u32, displays: *mut CGDirectDisplayID, count: *mut u32) -> i32;
    fn CGDisplayIsBuiltin(display: CGDirectDisplayID) -> u32;
    fn CGDisplayVendorNumber(display: CGDirectDisplayID) -> u32;
    fn CGDisplayCopyDisplayMode(display: CGDirectDisplayID) -> CGDisplayModeRef;
    fn CGDisplayCopyAllDisplayModes(
        display: CGDirectDisplayID,
        options: *const c_void,
    ) -> CFArrayRef;
    fn CGDisplayModeGetWidth(mode: CGDisplayModeRef) -> usize;
    fn CGDisplayModeGetHeight(mode: CGDisplayModeRef) -> usize;
    fn CGDisplayModeGetPixelWidth(mode: CGDisplayModeRef) -> usize;
    fn CGDisplayModeGetPixelHeight(mode: CGDisplayModeRef) -> usize;
    fn CGDisplayModeGetRefreshRate(mode: CGDisplayModeRef) -> f64;
    fn CGDisplayModeIsUsableForDesktopGUI(mode: CGDisplayModeRef) -> bool;
    fn CGDisplayModeRelease(mode: CGDisplayModeRef);
    fn CGBeginDisplayConfiguration(config: *mut CGDisplayConfigRef) -> i32;
    fn CGConfigureDisplayWithDisplayMode(
        config: CGDisplayConfigRef,
        display: CGDirectDisplayID,
        mode: CGDisplayModeRef,
        options: *const c_void,
    ) -> i32;
    fn CGCompleteDisplayConfiguration(config: CGDisplayConfigRef, option: u32) -> i32;
    fn CGCancelDisplayConfiguration(config: CGDisplayConfigRef) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFArrayGetCount(array: CFArrayRef) -> isize;
    fn CFArrayGetValueAtIndex(array: CFArrayRef, index: isize) -> *const c_void;
    fn CFRelease(cf: *const c_void);
}

/// kCGConfigurePermanently：与「系统设置 › 显示器」一样，重启后仍保持。
const CONFIGURE_PERMANENTLY: u32 = 2;

/// 手机屏组件给自己的屏写的厂商号（上游 `ScreenSpec.vendorID`，'SN'）。
const PHONE_SCREEN_VENDOR: u32 = 0x534E;

#[derive(Default)]
pub struct MacDisplayModes;

impl MacDisplayModes {
    pub fn new() -> Self {
        Self
    }
}

fn mode_of(mode: CGDisplayModeRef) -> DisplayMode {
    // SAFETY: mode 为有效的 CGDisplayModeRef（调用方持有引用）。
    unsafe {
        DisplayMode {
            width: CGDisplayModeGetWidth(mode) as u32,
            height: CGDisplayModeGetHeight(mode) as u32,
            pixel_width: CGDisplayModeGetPixelWidth(mode) as u32,
            pixel_height: CGDisplayModeGetPixelHeight(mode) as u32,
            refresh_hz: CGDisplayModeGetRefreshRate(mode),
        }
    }
}

fn displays() -> Vec<CGDirectDisplayID> {
    let mut ids = [0u32; 16];
    let mut count = 0u32;
    // SAFETY: 缓冲区长度如实传入；count 回写实际数量。
    if unsafe { CGGetActiveDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut count) } != 0 {
        return Vec::new();
    }
    // SAFETY: 只读查询。
    without_phone_screens(ids[..count as usize].to_vec(), |id| unsafe {
        CGDisplayVendorNumber(id)
    })
}

/// 手机屏的分辨率跟着手机走，由组件自己管：不列出来，别的显示器也不会因为它改名（F-1096）。
fn without_phone_screens(
    ids: Vec<CGDirectDisplayID>,
    vendor: impl Fn(CGDirectDisplayID) -> u32,
) -> Vec<CGDirectDisplayID> {
    ids.into_iter()
        .filter(|&id| vendor(id) != PHONE_SCREEN_VENDOR)
        .collect()
}

/// 遍历某块屏所有可用于桌面的模式（含 HiDPI 缩放档）；`visit` 返回 true 时停止并保留该模式的引用计数给调用方使用。
fn with_modes(display: CGDirectDisplayID, mut visit: impl FnMut(CGDisplayModeRef) -> bool) {
    let key = CFString::from_static_string("kCGDisplayShowDuplicateLowResolutionModes");
    let options =
        CFDictionary::from_CFType_pairs(&[(key.as_CFType(), CFBoolean::true_value().as_CFType())]);
    // SAFETY: options 在调用期间有效；返回的数组由我们 CFRelease；数组元素在数组释放前有效。
    unsafe {
        let array = CGDisplayCopyAllDisplayModes(display, options.as_concrete_TypeRef().cast());
        if array.is_null() {
            return;
        }
        for i in 0..CFArrayGetCount(array) {
            let mode = CFArrayGetValueAtIndex(array, i);
            if !mode.is_null() && CGDisplayModeIsUsableForDesktopGUI(mode) && visit(mode) {
                break;
            }
        }
        CFRelease(array);
    }
}

fn parse_id(id: &str) -> Result<CGDirectDisplayID> {
    id.strip_prefix("cg:")
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| PlatformError::Api(format!("找不到显示器 {id}")))
}

impl DisplayModes for MacDisplayModes {
    fn list(&mut self) -> Vec<DisplaySettings> {
        let ids = displays();
        let externals = ids
            .iter()
            // SAFETY: 只读查询。
            .filter(|&&d| unsafe { CGDisplayIsBuiltin(d) } == 0)
            .count();
        let mut external_no = 0;
        let mut out = Vec::new();
        for display in ids {
            // SAFETY: 只读查询；拿到的当前模式用完释放。
            let current = unsafe {
                let mode = CGDisplayCopyDisplayMode(display);
                if mode.is_null() {
                    continue;
                }
                let m = mode_of(mode);
                CGDisplayModeRelease(mode);
                m
            };
            let mut modes = Vec::new();
            with_modes(display, |mode| {
                modes.push(mode_of(mode));
                false
            });
            // SAFETY: 只读查询。
            let name = if unsafe { CGDisplayIsBuiltin(display) } != 0 {
                "内建显示器".to_string()
            } else {
                external_no += 1;
                if externals > 1 {
                    format!("外接显示器 {external_no}")
                } else {
                    "外接显示器".to_string()
                }
            };
            out.push(DisplaySettings {
                id: format!("cg:{display}"),
                name,
                current,
                modes: normalize_modes(modes),
                rotation: None,
                hdr: None,
            });
        }
        tracing::info!(target: "mouseshare::display", count = out.len(), "显示设置：读取完成");
        out
    }

    fn set_mode(&mut self, id: &str, mode: &DisplayMode) -> Result<()> {
        let display = parse_id(id)?;
        let mut result: Option<Result<()>> = None;
        with_modes(display, |candidate| {
            let m = mode_of(candidate);
            if !(m.same_size(mode) && (m.refresh_hz - mode.refresh_hz).abs() < 0.05) {
                return false;
            }
            // SAFETY: candidate 在 with_modes 的数组释放前有效；配置对象开始后要么完成要么取消。
            result = Some(unsafe {
                let mut config: CGDisplayConfigRef = std::ptr::null_mut();
                if CGBeginDisplayConfiguration(&mut config) != 0 {
                    Err(PlatformError::Api("无法开始显示配置".into()))
                } else if CGConfigureDisplayWithDisplayMode(
                    config,
                    display,
                    candidate,
                    std::ptr::null(),
                ) != 0
                {
                    CGCancelDisplayConfiguration(config);
                    Err(PlatformError::Api("显示器不接受这个分辨率".into()))
                } else {
                    match CGCompleteDisplayConfiguration(config, CONFIGURE_PERMANENTLY) {
                        0 => Ok(()),
                        code => Err(PlatformError::Api(format!("切换分辨率失败（{code}）"))),
                    }
                }
            });
            true
        });
        let result = result.unwrap_or_else(|| Err(PlatformError::Api("这块屏没有这个模式".into())));
        match &result {
            Ok(()) => {
                tracing::info!(target: "mouseshare::display", id, mode = %mode.size_label(), hz = mode.refresh_hz, "显示设置：已切换")
            }
            Err(error) => {
                tracing::warn!(target: "mouseshare::display", id, %error, "显示设置：切换失败")
            }
        }
        result
    }

    fn set_rotation(&mut self, _id: &str, _rotation: Rotation) -> Result<()> {
        Err(PlatformError::Unimplemented("macOS 没有公开的屏幕旋转接口"))
    }

    fn set_hdr(&mut self, _id: &str, _on: bool) -> Result<()> {
        Err(PlatformError::Unimplemented(
            "macOS 没有公开的 HDR 开关接口",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 手机屏不当成显示器列出来() {
        // 1 是普通显示器，2 是手机屏，3 查不到厂商
        let vendor = |id: CGDirectDisplayID| match id {
            1 => 0x10AC,
            2 => 0x534E,
            _ => u32::MAX,
        };
        assert_eq!(without_phone_screens(vec![1, 2, 3], vendor), [1, 3]);
    }

    #[test]
    #[ignore = "真机只读：打印本机各显示器的当前模式与可选模式数"]
    fn 真机只读枚举() {
        for d in MacDisplayModes::new().list() {
            eprintln!(
                "{} {} {} {} 共 {} 个模式",
                d.id,
                d.name,
                d.current.size_label(),
                d.current.refresh_label(),
                d.modes.len()
            );
            for m in d.modes.iter().take(8) {
                eprintln!("    {} {}", m.size_label(), m.refresh_label());
            }
        }
    }
}
