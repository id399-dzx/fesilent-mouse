//! ms-platform-macos —— CoreGraphics/AppKit 平台实现（DEVELOPMENT.md §3.2）。
//! 在非 macOS 目标上编译为空 crate，保证 workspace 跨平台可构建。
//!
//! T-004 骨架阶段：Platform 工厂返回通用 stub；
//! 真实实现自 T-103（捕获）/T-105（注入）起逐能力替换。

// 去重逻辑在任意平台跑单测；IOKit 实现只在 macOS 编译。
#[cfg(any(target_os = "macos", test))]
pub mod battery;
pub mod breaker;
pub mod brightness;
#[cfg(target_os = "macos")]
pub mod display_modes;
pub mod event_decode;
pub mod inject_state;
pub mod keymap;
#[cfg(unix)]
pub mod mapped_file;

#[cfg(target_os = "macos")]
pub mod autostart;

#[cfg(target_os = "macos")]
pub mod capture;

#[cfg(target_os = "macos")]
pub mod clipboard;

#[cfg(target_os = "macos")]
pub mod drag;

#[cfg(target_os = "macos")]
pub mod inject;

#[cfg(target_os = "macos")]
pub mod gui_reopen;

#[cfg(target_os = "macos")]
pub mod input_source;

#[cfg(target_os = "macos")]
pub mod permission;

#[cfg(target_os = "macos")]
pub mod pool;

#[cfg(target_os = "macos")]
pub mod power_monitor;

#[cfg(target_os = "macos")]
pub mod screen;

#[cfg(target_os = "macos")]
pub mod secure_store;

#[cfg(target_os = "macos")]
pub mod watchdog;

#[cfg(target_os = "macos")]
pub mod window;

#[cfg(target_os = "macos")]
mod imp {
    use ms_platform::{
        Autostart, ClipboardAccess, DragBridge, InputCapture, InputInject, Platform, Result,
        ScreenInfo, SecureStore,
    };

    use crate::autostart::MacAutostart;
    use crate::capture::MacCapture;
    use crate::clipboard::MacClipboard;
    use crate::inject::MacInject;
    use crate::screen::MacScreenInfo;
    use crate::secure_store::MacSecureStore;

    #[derive(Debug, Clone, Copy)]
    pub struct MacPlatform;

    impl MacPlatform {
        pub fn new() -> Self {
            Self
        }
    }

    impl Default for MacPlatform {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Platform for MacPlatform {
        fn name(&self) -> &'static str {
            "macos"
        }
        fn input_capture(&self) -> Result<Box<dyn InputCapture>> {
            Ok(Box::new(MacCapture::new()))
        }
        fn input_inject(&self) -> Result<Box<dyn InputInject>> {
            Ok(Box::new(MacInject::new()?))
        }
        fn clipboard(&self) -> Result<Box<dyn ClipboardAccess>> {
            Ok(Box::new(MacClipboard::new()))
        }
        fn screen_info(&self) -> Result<Box<dyn ScreenInfo>> {
            Ok(Box::new(MacScreenInfo::new()))
        }
        fn autostart(&self) -> Result<Box<dyn Autostart>> {
            Ok(Box::new(MacAutostart::new()?))
        }
        fn secure_store(&self) -> Result<Box<dyn SecureStore>> {
            Ok(Box::new(MacSecureStore::new()))
        }
        fn drag(&self) -> Box<dyn DragBridge> {
            Box::new(crate::drag::MacDrag)
        }
        fn brightness(&self) -> Option<Box<dyn ms_platform::brightness::Brightness>> {
            Some(Box::new(crate::brightness::MacBrightness::new()))
        }
        fn display_modes(&self) -> Option<Box<dyn ms_platform::display_modes::DisplayModes>> {
            Some(Box::new(crate::display_modes::MacDisplayModes::new()))
        }
        fn batteries(&self) -> Option<Box<dyn ms_platform::battery::Batteries>> {
            Some(Box::new(crate::battery::MacBatteries::new()))
        }
        fn has_input_permission(&self) -> bool {
            crate::permission::is_trusted()
        }
        fn open_input_permission_settings(&self) {
            crate::permission::prompt_and_open_settings();
        }
    }
}

#[cfg(target_os = "macos")]
pub use imp::MacPlatform;

/// 系统的大版本号，如 macOS 26.6.2 是 26。
#[cfg(target_os = "macos")]
pub fn os_major_version() -> u32 {
    let version = objc2_foundation::NSProcessInfo::processInfo().operatingSystemVersion();
    u32::try_from(version.majorVersion).unwrap_or(0)
}
