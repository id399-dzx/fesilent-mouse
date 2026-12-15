//! 本机设备电量后台采样与无锁缓存（用于主界面、设备列表与 mDNS 广播）。
//!
//! - macOS 走 IOKit `IOPSCopyPowerSourcesInfo`（Mac mini 等无电池台式机返回 `None`）；
//! - Windows 走 `GetSystemPowerStatus`（无电池台式机返回 `None`）；
//! - 后台线程每 25 秒更新一次原子缓存，UI 渲染线程只读原子量、零阻塞。

use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::time::Duration;

/// 未知或无电池哨兵值。
const NONE_SENTINEL: u16 = u16::MAX;

/// 压缩编码：低 8 位为百分比 `0..=100`，第 8 位为充电标志；`NONE_SENTINEL` 表示无电池。
static CACHED: AtomicU16 = AtomicU16::new(NONE_SENTINEL);

fn pack(val: Option<(u8, bool)>) -> u16 {
    match val {
        Some((pct, charging)) => ((charging as u16) << 8) | u16::from(pct.min(100)),
        None => NONE_SENTINEL,
    }
}

fn unpack(raw: u16) -> Option<(u8, bool)> {
    if raw == NONE_SENTINEL {
        return None;
    }
    let pct = (raw & 0xFF) as u8;
    if pct > 100 {
        return None;
    }
    Some((pct, (raw >> 8) != 0))
}

fn read_platform() -> Option<(u8, bool)> {
    #[cfg(target_os = "macos")]
    {
        ms_platform_macos::power_monitor::battery_status()
    }
    #[cfg(target_os = "windows")]
    {
        ms_platform_windows::system_info::battery_status()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

/// 立刻采样一次本机电量并刷新缓存（建议在后台线程调用）。
pub fn refresh_local() -> Option<(u8, bool)> {
    let latest = read_platform();
    CACHED.store(pack(latest), Ordering::Release);
    latest
}

/// 非阻塞读取最近一次采样的本机电量 `(百分比, 是否充电)`；台式机无电池返回 `None`。
pub fn local() -> Option<(u8, bool)> {
    unpack(CACHED.load(Ordering::Acquire))
}

/// 启动后台低频采样线程（每 25 秒一次，幂等，仅启动一次）。
pub fn spawn_local_monitor() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("battery-monitor".into())
        .spawn(|| {
            loop {
                let _ = refresh_local();
                std::thread::sleep(Duration::from_secs(25));
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 电池状态无锁编解码往返正确() {
        assert_eq!(unpack(pack(None)), None);
        assert_eq!(unpack(pack(Some((0, false)))), Some((0, false)));
        assert_eq!(unpack(pack(Some((78, false)))), Some((78, false)));
        assert_eq!(unpack(pack(Some((100, true)))), Some((100, true)));
        assert_eq!(unpack(pack(Some((150, true)))), Some((100, true)));
    }
}
