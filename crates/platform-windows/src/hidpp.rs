//! 罗技接收器（Unifying / Bolt / Lightspeed）外设电量：HID++ 2.0。
//!
//! 移植自 PaneDuo（MIT，github.com/NEXT-GA/PaneDuo）`src-tauri/src/system_info/battery/logitech.rs`：
//! 协议流程、接收器 PID、电池特性优先级（0x1004 → 0x1000 → 0x1001 电压估算）、超时与「接收器
//! 还在时保留上次读数」规则照搬；只把 `windows-sys` 调用换成本项目的 `windows` crate。

use std::collections::{BTreeMap, HashSet};

use ms_platform::battery::Peripheral;

/// (接收器设备路径, 槽位) → 读数。
pub(crate) type Slots = BTreeMap<(String, u8), Peripheral>;

/// 由电压估算剩余电量（锂电池粗略放电曲线；不是设备报告的百分比）。
pub(crate) fn estimate(voltage: u16) -> u8 {
    let points = [
        (3500, 0_u8),
        (3670, 10),
        (3720, 20),
        (3810, 50),
        (3930, 70),
        (4070, 90),
        (4200, 100),
    ];
    let voltage = voltage.clamp(points[0].0, points[points.len() - 1].0);
    points
        .windows(2)
        .find_map(|segment| {
            let [(low, start), (high, end)] = segment else {
                return None;
            };
            (*low..=*high).contains(&voltage).then(|| {
                let fraction = f32::from(voltage - low) / f32::from(high - low);
                (f32::from(*start) + fraction * f32::from(end - start)).round() as u8
            })
        })
        .unwrap_or(0)
}

/// 合并本次读数与缓存：接收器还在、设备这次没回应时保留上次读数并标 stale；接收器拔掉即丢弃。
pub(crate) fn reconcile(
    cache: &mut Slots,
    present: &HashSet<String>,
    fresh: Slots,
) -> Vec<Peripheral> {
    cache.retain(|(path, _), reading| {
        present.contains(path)
            && !reading.wired
            && !fresh.values().any(|current| current.name == reading.name)
    });
    let mut readings: Vec<_> = cache
        .values()
        .cloned()
        .map(|mut reading| {
            reading.stale = true;
            reading
        })
        .collect();
    readings.extend(fresh.values().cloned());
    cache.extend(fresh);
    readings
}

#[cfg(target_os = "windows")]
pub(crate) use imp::read;

#[cfg(target_os = "windows")]
mod imp {
    use std::collections::HashSet;
    use std::ffi::OsString;
    use std::fs::{File, OpenOptions};
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::sync::{LazyLock, Mutex};
    use std::time::{Duration, Instant};

    use ms_platform::battery::Peripheral;
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_Get_Device_Interface_List_SizeW,
        CM_Get_Device_Interface_ListW, CR_SUCCESS,
    };
    use windows::Win32::Devices::HumanInterfaceDevice::{
        HIDP_CAPS, HIDP_STATUS_SUCCESS, HidD_FreePreparsedData, HidD_GetPreparsedData,
        HidP_GetCaps, PHIDP_PREPARSED_DATA,
    };
    use windows::Win32::Foundation::{ERROR_IO_PENDING, GetLastError, HANDLE};
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_OVERLAPPED, ReadFile, WriteFile};
    use windows::Win32::System::IO::{
        CancelIoEx, GetOverlappedResult, GetOverlappedResultEx, OVERLAPPED,
    };
    use windows::Win32::System::Threading::CreateEventW;
    use windows::core::{GUID, PCWSTR};

    use super::{Slots, estimate, reconcile};

    const HID_INTERFACE: GUID = GUID::from_u128(0x4d1e_55b2_f16f_11cf_88cb_0011_1100_0030);
    const TIMEOUT: Duration = Duration::from_millis(450);
    static BATTERY_CACHE: LazyLock<Mutex<Slots>> = LazyLock::new(|| Mutex::new(Slots::new()));

    struct Port {
        file: File,
        sequence: u8,
    }

    impl Port {
        fn open(path: &OsString) -> Option<Self> {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(FILE_FLAG_OVERLAPPED.0)
                .open(path)
                .ok()?;
            let handle = HANDLE(file.as_raw_handle());
            let mut data = PHIDP_PREPARSED_DATA::default();
            // SAFETY: handle 为刚打开的 HID 设备；预解析数据用完即释放。
            let caps = unsafe {
                if !HidD_GetPreparsedData(handle, &mut data) {
                    return None;
                }
                let mut caps = HIDP_CAPS::default();
                let status = HidP_GetCaps(data, &mut caps);
                let _ = HidD_FreePreparsedData(data);
                (status == HIDP_STATUS_SUCCESS).then_some(caps)?
            };
            let supported = matches!((caps.UsagePage, caps.Usage), (0xff00, 2) | (0xff43, 0x0602));
            if !supported || caps.InputReportByteLength != 20 || caps.OutputReportByteLength != 20 {
                return None;
            }
            Some(Self { file, sequence: 10 })
        }

        fn transfer(&self, buffer: &mut [u8], write: bool, deadline: Instant) -> Option<usize> {
            if Instant::now() >= deadline {
                return None;
            }
            let handle = HANDLE(self.file.as_raw_handle());
            // SAFETY: 事件句柄交给 OwnedHandle 管理；重叠结构与缓冲区在系统确认完成或取消前一直有效。
            unsafe {
                let event = CreateEventW(None, true, false, None).ok()?;
                let event = OwnedHandle::from_raw_handle(event.0);
                let mut operation = OVERLAPPED {
                    hEvent: HANDLE(event.as_raw_handle()),
                    ..Default::default()
                };
                let mut bytes = 0u32;
                let result = if write {
                    WriteFile(handle, Some(buffer), Some(&mut bytes), Some(&mut operation))
                } else {
                    ReadFile(handle, Some(buffer), Some(&mut bytes), Some(&mut operation))
                };
                if result.is_ok() {
                    return Some(bytes as usize);
                }
                if GetLastError() != ERROR_IO_PENDING {
                    return None;
                }
                let timeout = deadline
                    .saturating_duration_since(Instant::now())
                    .as_millis() as u32;
                if GetOverlappedResultEx(handle, &operation, &mut bytes, timeout, false).is_err() {
                    // 取消后等系统确认，避免缓冲区在 I/O 仍挂着时被释放。
                    let _ = CancelIoEx(handle, Some(&operation));
                    let _ = GetOverlappedResult(handle, &operation, &mut bytes, true);
                    return None;
                }
                Some(bytes as usize)
            }
        }

        fn request(
            &mut self,
            slot: u8,
            index: u8,
            function: u8,
            params: [u8; 3],
        ) -> Option<Vec<u8>> {
            self.sequence = self.sequence % 15 + 1;
            let tag = (function << 4) | self.sequence;
            let mut send = [0u8; 20];
            send[..7].copy_from_slice(&[0x11, slot, index, tag, params[0], params[1], params[2]]);
            let deadline = Instant::now() + TIMEOUT;
            if self.transfer(&mut send, true, deadline)? != send.len() {
                return None;
            }
            let mut response = [0u8; 20];
            loop {
                let length = self.transfer(&mut response, false, deadline)?;
                if length < 7 || !matches!(response[0], 0x10 | 0x11) || response[1] != slot {
                    continue;
                }
                if response[2] == index && response[3] == tag {
                    return Some(response[4..length].to_vec());
                }
                if matches!(response[2], 0xff | 0x8f) && response[3] == index && response[4] == tag
                {
                    return None;
                }
            }
        }

        fn feature(&mut self, slot: u8, feature: u16) -> Option<u8> {
            let [high, low] = feature.to_be_bytes();
            let reply = self.request(slot, 0, 0, [high, low, 0])?;
            (reply[0] != 0).then_some(reply[0])
        }

        fn name(&mut self, slot: u8) -> Option<String> {
            let index = self.feature(slot, 0x0005)?;
            let length = usize::from(self.request(slot, index, 0, [0; 3])?[0]).min(96);
            let mut name = Vec::new();
            while name.len() < length {
                let bytes = self.request(slot, index, 1, [name.len() as u8, 0, 0])?;
                name.extend(bytes.into_iter().take(length - name.len()));
            }
            let name = String::from_utf8_lossy(&name)
                .trim_matches('\0')
                .trim()
                .to_owned();
            (!name.is_empty()).then_some(name)
        }

        fn battery(&mut self, slot: u8) -> Option<(u8, bool)> {
            for (feature, function) in [(0x1004, 1), (0x1000, 0), (0x1001, 0)] {
                let Some(index) = self.feature(slot, feature) else {
                    continue;
                };
                let Some(reply) = self.request(slot, index, function, [0; 3]) else {
                    continue;
                };
                if feature == 0x1001 {
                    let millivolts = u16::from_be_bytes([reply[0], reply[1]]);
                    if (3000..=4500).contains(&millivolts) {
                        return Some((estimate(millivolts), true));
                    }
                } else if reply[0] <= 100 && (reply[0] != 0 || reply[1] == 0) {
                    return Some((reply[0], false));
                }
            }
            None
        }
    }

    /// 枚举罗技接收器并逐个槽位询问名字与电量。
    pub(crate) fn read() -> Vec<Peripheral> {
        // 串行扫描，避免两次请求同时问同一个 HID 集合。
        let mut cache = BATTERY_CACHE
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let cached = |cache: &Slots| {
            cache
                .values()
                .cloned()
                .map(|mut reading| {
                    reading.stale = true;
                    reading
                })
                .collect::<Vec<_>>()
        };
        let mut length = 0u32;
        // SAFETY: 先取长度再按长度分配并取列表；缓冲区长度如实传入。
        let buffer = unsafe {
            if CM_Get_Device_Interface_List_SizeW(
                &mut length,
                &HID_INTERFACE,
                PCWSTR::null(),
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            ) != CR_SUCCESS
            {
                return cached(&cache);
            }
            let mut buffer = vec![0u16; length as usize];
            if CM_Get_Device_Interface_ListW(
                &HID_INTERFACE,
                PCWSTR::null(),
                &mut buffer,
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            ) != CR_SUCCESS
            {
                return cached(&cache);
            }
            buffer
        };
        let mut present = HashSet::new();
        let mut fresh = Slots::new();
        for path in buffer
            .split(|unit| *unit == 0)
            .take_while(|item| !item.is_empty())
        {
            let path_text = String::from_utf16_lossy(path).to_ascii_lowercase();
            let Some(pid) = ["c539", "c547", "c361"]
                .into_iter()
                .find(|pid| path_text.contains(&format!("vid_046d&pid_{pid}")))
            else {
                continue;
            };
            present.insert(path_text.clone());
            let Some(mut port) = Port::open(&OsString::from_wide(path)) else {
                continue;
            };
            let slots: &[u8] = if pid == "c361" {
                &[0xff]
            } else {
                &[1, 2, 3, 4, 5, 6, 0xff]
            };
            for &slot in slots {
                let key = (path_text.clone(), slot);
                let ping = port.request(slot, 0, 1, [0, 0, 0x59]);
                let answered = ping.is_some_and(|reply| reply[0] >= 2 && reply[2] == 0x59);
                // 接收器在别的程序轮询时可能丢掉 ping。
                if !answered && !(pid == "c547" && slot == 1 || cache.contains_key(&key)) {
                    continue;
                }
                let wired = pid == "c361";
                let (percent, estimated) = if wired {
                    (None, false)
                } else {
                    let Some((percent, estimated)) = port.battery(slot) else {
                        continue;
                    };
                    (Some(percent), estimated)
                };
                let Some(name) = port
                    .name(slot)
                    .or_else(|| cache.get(&key).map(|reading| reading.name.clone()))
                else {
                    continue;
                };
                if fresh.values().any(|reading| reading.name == name) {
                    continue;
                }
                fresh.insert(
                    key,
                    Peripheral {
                        id: format!("hidpp:{path_text}:{slot}"),
                        name,
                        percent,
                        estimated,
                        wired,
                        stale: false,
                    },
                );
            }
        }
        reconcile(&mut cache, &present, fresh)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(name: &str, percent: Option<u8>) -> Peripheral {
        Peripheral {
            id: name.into(),
            name: name.into(),
            percent,
            estimated: false,
            wired: false,
            stale: false,
        }
    }

    #[test]
    fn 接收器还在时保留上次读数_拔掉即丢弃() {
        // 移植自 PaneDuo：keeps_the_last_wireless_reading_only_as_long_as_the_receiver_is_present
        let key = ("receiver".to_owned(), 1);
        let mut cache = Slots::new();
        let present = HashSet::from([key.0.clone()]);
        let first = reconcile(
            &mut cache,
            &present,
            Slots::from([(key, reading("G913 TKL", Some(36)))]),
        );
        assert!(!first[0].stale);
        let previous = reconcile(&mut cache, &present, Slots::new());
        assert_eq!(previous[0].percent, Some(36));
        assert!(previous[0].stale);
        assert!(reconcile(&mut cache, &HashSet::new(), Slots::new()).is_empty());
    }

    #[test]
    fn 电压估算按放电曲线() {
        assert_eq!(estimate(3400), 0);
        assert_eq!(estimate(3500), 0);
        assert_eq!(estimate(3720), 20);
        assert_eq!(estimate(3765), 35);
        assert_eq!(estimate(4200), 100);
        assert_eq!(estimate(4500), 100);
    }
}
