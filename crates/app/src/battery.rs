//! 本机设备电量后台采样与无锁缓存（用于主界面、设备列表与 mDNS 广播）。
//!
//! - macOS 走 IOKit `IOPSCopyPowerSourcesInfo`（Mac mini 等无电池台式机返回 `None`）；
//! - Windows 走 `GetSystemPowerStatus`（无电池台式机返回 `None`）；
//! - 本机电池每 25 秒随广播更新；外设电量扫描较重，5 分钟内复用缓存；UI 只读缓存、零阻塞。

use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// 未知或无电池哨兵值。
const NONE_SENTINEL: u16 = u16::MAX;

/// 压缩编码：低 8 位为百分比 `0..=100`，第 8 位为充电标志；`NONE_SENTINEL` 表示无电池。
static CACHED: AtomicU16 = AtomicU16::new(NONE_SENTINEL);
static LOCAL_PERIPHERALS: OnceLock<Mutex<Vec<ms_net::PeerPeripheral>>> = OnceLock::new();

fn peripherals_store() -> &'static Mutex<Vec<ms_net::PeerPeripheral>> {
    LOCAL_PERIPHERALS.get_or_init(|| Mutex::new(Vec::new()))
}

fn read_platform_peripherals() -> Vec<ms_net::PeerPeripheral> {
    use ms_platform::battery::Batteries as _;
    #[cfg(target_os = "macos")]
    let raw = ms_platform_macos::battery::MacBatteries::new().read();
    #[cfg(target_os = "windows")]
    let raw = ms_platform_windows::battery::WinBatteries::new().read();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let raw: Vec<ms_platform::battery::Peripheral> = Vec::new();
    raw.into_iter()
        .map(|p| ms_net::PeerPeripheral {
            name: p.name,
            percent: p.percent,
            estimated: p.estimated,
            wired: p.wired,
        })
        .collect()
}

/// 将外部（如 `BrightnessService`）已采样的外设电量同步进全局缓存，避免重复扫描硬件。
pub fn update_local_peripherals(items: &[ms_platform::battery::Peripheral]) {
    *LAST_PERIPHERAL_SCAN
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(std::time::Instant::now());
    let mapped: Vec<ms_net::PeerPeripheral> = items
        .iter()
        .map(|p| ms_net::PeerPeripheral {
            name: p.name.clone(),
            percent: p.percent,
            estimated: p.estimated,
            wired: p.wired,
        })
        .collect();
    *peripherals_store()
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = mapped;
}

/// 采样一次本机无线外设电量并刷新缓存（建议在后台线程调用）。
pub fn refresh_local_peripherals() -> Vec<ms_net::PeerPeripheral> {
    let latest = read_platform_peripherals();
    *peripherals_store()
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = latest.clone();
    latest
}

/// 外设电量变化很慢，而一次扫描要询问蓝牙与罗技接收器（每个槽位最多等 450 ms）：
/// 广播用的读数 5 分钟内复用缓存（F-1072，原先每 25 秒扫一遍，一天三千多次）。
const PERIPHERAL_RESCAN: Duration = Duration::from_secs(300);
static LAST_PERIPHERAL_SCAN: Mutex<Option<std::time::Instant>> = Mutex::new(None);

fn needs_rescan(last: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= PERIPHERAL_RESCAN)
}

/// 广播用：缓存不超过 5 分钟就直接用，否则重新扫描（界面手动刷新仍会立即扫描）。
pub fn peripherals_for_broadcast() -> Vec<ms_net::PeerPeripheral> {
    let now = std::time::Instant::now();
    let mut last = LAST_PERIPHERAL_SCAN
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if needs_rescan(*last, now) {
        *last = Some(now);
        drop(last);
        return refresh_local_peripherals();
    }
    drop(last);
    local_peripherals()
}

/// 经连接发给对端的电量报告（ALPN v13）：只读缓存，不触发扫描；名字截到 40 字符、最多 12 个。
pub fn wire_report() -> ms_proto::PeripheralBattery {
    ms_proto::PeripheralBattery {
        own: local().map(|(percent, charging)| ms_proto::BatteryLevel { percent, charging }),
        items: local_peripherals()
            .into_iter()
            .take(ms_proto::MAX_PERIPHERALS)
            .map(|p| ms_proto::PeripheralLevel {
                name: p.name.chars().take(40).collect(),
                percent: p.percent.map(|v| v.min(100)),
                estimated: p.estimated,
                wired: p.wired,
            })
            .collect(),
    }
}

/// 把对端报来的电量换成界面使用的结构（百分比夹到 100，外设最多 12 个）。
pub fn from_wire(
    msg: &ms_proto::PeripheralBattery,
) -> (Option<(u8, bool)>, Vec<ms_net::PeerPeripheral>) {
    (
        msg.own.map(|b| (b.percent.min(100), b.charging)),
        msg.items
            .iter()
            .take(ms_proto::MAX_PERIPHERALS)
            .filter(|p| !p.name.trim().is_empty())
            .map(|p| ms_net::PeerPeripheral {
                name: p.name.chars().take(40).collect(),
                percent: p.percent.map(|v| v.min(100)),
                estimated: p.estimated,
                wired: p.wired,
            })
            .collect(),
    )
}

/// 读取最近缓存的本机无线外设电量。
pub fn local_peripherals() -> Vec<ms_net::PeerPeripheral> {
    peripherals_store()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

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
mod scan_tests {
    use super::*;

    #[test]
    fn 外设电量广播用缓存_超过5分钟才重新扫描() {
        let now = std::time::Instant::now();
        assert!(needs_rescan(None, now), "从未扫过：扫");
        assert!(
            !needs_rescan(Some(now - Duration::from_secs(25)), now),
            "25 秒前扫过：不扫"
        );
        assert!(!needs_rescan(Some(now - Duration::from_secs(299)), now));
        assert!(
            needs_rescan(Some(now - Duration::from_secs(300)), now),
            "满 5 分钟：扫"
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn 对端电量报告_夹到100_截断名字_丢掉空名() {
        let msg = ms_proto::PeripheralBattery {
            own: Some(ms_proto::BatteryLevel {
                percent: 250,
                charging: false,
            }),
            items: vec![
                ms_proto::PeripheralLevel {
                    name: "键".repeat(60),
                    percent: Some(140),
                    estimated: true,
                    wired: false,
                },
                ms_proto::PeripheralLevel {
                    name: "  ".into(),
                    percent: Some(10),
                    estimated: false,
                    wired: false,
                },
            ],
        };
        let (own, items) = from_wire(&msg);
        assert_eq!(own, Some((100, false)));
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name.chars().count(), 40);
        assert_eq!(items[0].percent, Some(100));
        assert!(items[0].estimated);
    }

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
