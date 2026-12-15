//! 本机硬件型号（只读，用于界面按真实机型绘制设备外观）。
//!
//! 型号取 `HKLM\HARDWARE\DESCRIPTION\System\BIOS` 中 OEM 写入的字符串；
//! 是否笔记本以「存在系统电池」判断（`GetSystemPowerStatus`）。

/// 本机型号摘要。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SystemModel {
    pub manufacturer: String,
    pub product: String,
    pub family: String,
    /// `Some(true)` 有系统电池（笔记本/平板），`None` 为无法判断。
    pub has_battery: Option<bool>,
}

#[cfg(target_os = "windows")]
pub fn system_model() -> SystemModel {
    imp::system_model()
}

/// 读取本机电池百分比与充电/外接电源状态；台式机无电池或状态未知时返回 `None`。
#[cfg(target_os = "windows")]
pub fn battery_status() -> Option<(u8, bool)> {
    imp::battery_status()
}

/// 任务栏是否为浅色（设置→个性化→颜色→「选择默认 Windows 模式」）。读不到时按深色处理
/// （Windows 10 的默认值）。托盘图标据此选深色或白色图形（F-1066）。
#[cfg(target_os = "windows")]
pub fn taskbar_is_light() -> bool {
    imp::taskbar_is_light()
}

/// 保持屏幕常亮防休眠开关（`SetThreadExecutionState`）。
#[cfg(target_os = "windows")]
pub fn set_keep_awake(enabled: bool) -> bool {
    imp::set_keep_awake(enabled)
}

/// 立即关闭显示器进入省电态（`SC_MONITORPOWER`）。
#[cfg(target_os = "windows")]
pub fn sleep_display() {
    imp::sleep_display();
}

#[cfg(target_os = "windows")]
mod imp {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    use windows::Win32::System::Registry::{
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
    };
    use windows::core::{PCWSTR, w};

    use super::SystemModel;

    const BIOS_KEY: PCWSTR = w!("HARDWARE\\DESCRIPTION\\System\\BIOS");
    /// `BatteryFlag` 位：无系统电池。
    const NO_SYSTEM_BATTERY: u8 = 128;
    /// `BatteryFlag` 值：状态未知。
    const BATTERY_UNKNOWN: u8 = 255;

    pub(super) fn system_model() -> SystemModel {
        SystemModel {
            manufacturer: read_bios(w!("SystemManufacturer")),
            product: read_bios(w!("SystemProductName")),
            family: read_bios(w!("SystemFamily")),
            has_battery: has_battery(),
        }
    }

    fn read_bios(value: PCWSTR) -> String {
        let mut buf = [0u16; 256];
        let mut size = (buf.len() * std::mem::size_of::<u16>()) as u32;
        // SAFETY: 子键与值名为静态宽串；pvdata 指向栈上缓冲区，pcbdata 为其字节长度，
        // RRF_RT_REG_SZ 保证写入的是以 NUL 结尾的宽字符串且不超过 size。
        let r = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                BIOS_KEY,
                value,
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if r != ERROR_SUCCESS {
            return String::new();
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..len]).trim().to_owned()
    }

    pub(super) fn taskbar_is_light() -> bool {
        let mut value = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        // SAFETY: 子键与值名为静态宽串；pvdata 指向栈上 u32，pcbdata 为其字节长度，
        // RRF_RT_REG_DWORD 保证只写入 4 字节。
        let r = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
                w!("SystemUsesLightTheme"),
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut value).cast()),
                Some(&mut size),
            )
        };
        r == ERROR_SUCCESS && value != 0
    }

    fn has_battery() -> Option<bool> {
        let mut status = SYSTEM_POWER_STATUS::default();
        // SAFETY: 传入栈上结构体的可变引用，由系统填充，无其他别名。
        unsafe { GetSystemPowerStatus(&mut status) }.ok()?;
        match status.BatteryFlag {
            BATTERY_UNKNOWN => None,
            flag => Some(flag & NO_SYSTEM_BATTERY == 0),
        }
    }

    pub(super) fn battery_status() -> Option<(u8, bool)> {
        const CHARGING_FLAG: u8 = 8;
        const AC_ONLINE: u8 = 1;
        let mut status = SYSTEM_POWER_STATUS::default();
        // SAFETY: 传入栈上结构体的可变引用，由系统填充，无其他别名。
        unsafe { GetSystemPowerStatus(&mut status) }.ok()?;
        if status.BatteryFlag == BATTERY_UNKNOWN
            || (status.BatteryFlag & NO_SYSTEM_BATTERY) != 0
            || status.BatteryLifePercent > 100
        {
            return None;
        }
        let charging =
            status.ACLineStatus == AC_ONLINE || (status.BatteryFlag & CHARGING_FLAG) != 0;
        Some((status.BatteryLifePercent, charging))
    }

    pub(super) fn set_keep_awake(enabled: bool) -> bool {
        use windows::Win32::System::Power::{
            ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
        };
        let flags = if enabled {
            ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED
        } else {
            ES_CONTINUOUS
        };
        // SAFETY: 标准 Win32 电源执行状态调用，仅设置当前线程防休眠标志。
        let prev = unsafe { SetThreadExecutionState(flags) };
        enabled && prev.0 != 0
    }

    pub(super) fn sleep_display() {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            HWND_BROADCAST, PostMessageW, SC_MONITORPOWER, WM_SYSCOMMAND,
        };
        // SAFETY: 异步投递显示器省电消息，不阻塞当前线程。
        unsafe {
            let _ = PostMessageW(
                Some(HWND_BROADCAST),
                WM_SYSCOMMAND,
                WPARAM(SC_MONITORPOWER as usize),
                LPARAM(2),
            );
        }
    }
}
