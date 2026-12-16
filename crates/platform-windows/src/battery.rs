//! Windows 外设电量（F-1068 二期）。
//!
//! 移植自 PaneDuo（MIT，github.com/NEXT-GA/PaneDuo）`src-tauri/src/system_info/battery`：
//! 1. 即插即用设备树：按设备容器（ContainerId）汇总「已连接」与电量属性（蓝牙 HID 等）；
//! 2. 已连接的低功耗蓝牙设备：读标准电池服务（0x180F / 0x2A19）补上没有属性的设备；
//! 3. 罗技接收器：HID++（见 [`crate::hidpp`]）。
//!
//! 未移植：AirPods 广播解析、游戏手柄（WinRT Gaming.Input）——我们的场景是键鼠。

use std::collections::BTreeMap;

use ms_platform::battery::Peripheral;

/// 设备树里的一个节点（只取我们需要的属性）。
#[derive(Debug, Clone, Default)]
pub(crate) struct Node {
    /// 设备实例 ID（大写）。
    pub device_id: String,
    pub connected: bool,
    pub percent: Option<u8>,
    pub container: [u8; 16],
    pub name: Option<String>,
}

#[derive(Default)]
struct Container {
    connected: bool,
    name: Option<String>,
    percent: Option<u8>,
    address: Option<u64>,
}

/// 从设备实例 ID 解析蓝牙地址（`BTHENUM\DEV_xxxxxxxxxxxx` / `BTHLE\DEV_…`）。
pub(crate) fn bluetooth_address(device_id: &str) -> Option<u64> {
    device_id
        .strip_prefix("BTHENUM\\DEV_")
        .or_else(|| device_id.strip_prefix("BTHLE\\DEV_"))
        .and_then(|suffix| suffix.get(..12))
        .and_then(|address| u64::from_str_radix(address, 16).ok())
}

/// 按容器汇总节点（同 PaneDuo `read` 的前半段）：容器内任一节点已连接即算已连接；
/// 名字优先取蓝牙远端节点的友好名；返回 (读数, 蓝牙地址)。
pub(crate) fn group(nodes: &[Node]) -> Vec<(Peripheral, Option<u64>)> {
    let mut containers = BTreeMap::<[u8; 16], Container>::new();
    for node in nodes {
        if !node.connected && node.percent.is_none() {
            continue;
        }
        if node.container == [0; 16] {
            continue;
        }
        let address = bluetooth_address(&node.device_id);
        let remote = address.is_some() || node.device_id.starts_with("BTHLEDEVICE\\");
        let container = containers.entry(node.container).or_default();
        container.connected |= node.connected;
        if let Some(percent) = node.percent {
            container.percent = Some(percent);
        }
        if remote && node.connected {
            container.address = address.or(container.address);
            if let Some(name) = &node.name {
                container.name = Some(name.clone());
            }
        } else if container.name.is_none() && node.percent.is_some() {
            container.name = node.name.clone();
        }
    }
    containers
        .into_iter()
        .filter_map(|(id, container)| {
            if !container.connected {
                return None;
            }
            Some((
                Peripheral {
                    id: format!("{:032x}", u128::from_le_bytes(id)),
                    name: container.name?,
                    percent: container.percent,
                    estimated: false,
                    wired: false,
                    stale: false,
                },
                container.address,
            ))
        })
        .collect()
}

#[cfg(target_os = "windows")]
pub use imp::WinBatteries;

#[cfg(target_os = "windows")]
mod imp {
    use ms_platform::battery::{Batteries, Peripheral};
    use windows::Devices::Bluetooth::GenericAttributeProfile::GattCommunicationStatus;
    use windows::Devices::Bluetooth::{
        BluetoothCacheMode, BluetoothConnectionStatus, BluetoothLEDevice,
    };
    use windows::Devices::Enumeration::DeviceInformation;
    use windows::Storage::Streams::DataReader;
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        CM_GETIDLIST_FILTER_PRESENT, CM_Get_DevNode_PropertyW, CM_Get_Device_ID_List_SizeW,
        CM_Get_Device_ID_ListW, CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW, CR_BUFFER_SMALL,
        CR_SUCCESS,
    };
    use windows::Win32::Devices::Properties::{
        DEVPKEY_Device_ContainerId, DEVPKEY_Device_FriendlyName, DEVPKEY_NAME,
        DEVPROP_TYPE_BOOLEAN, DEVPROP_TYPE_BYTE, DEVPROP_TYPE_GUID, DEVPROP_TYPE_STRING,
        DEVPROP_TYPE_UINT32, DEVPROPTYPE,
    };
    use windows::Win32::Foundation::DEVPROPKEY;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    use windows::core::{GUID, PCWSTR};

    use super::{Node, group};

    const BATTERY: DEVPROPKEY = DEVPROPKEY {
        fmtid: GUID::from_u128(0x104e_a319_6ee2_4701_bd47_8ddb_f425_bbe5),
        pid: 2,
    };
    const CONNECTED: DEVPROPKEY = DEVPROPKEY {
        fmtid: GUID::from_u128(0x83da_6326_97a6_4088_9453_a192_3f57_3b29),
        pid: 15,
    };
    const BATTERY_SERVICE: GUID = GUID::from_u128(0x0000_180f_0000_1000_8000_0080_5f9b_34fb);
    const BATTERY_LEVEL: GUID = GUID::from_u128(0x0000_2a19_0000_1000_8000_0080_5f9b_34fb);

    pub struct WinBatteries {
        com: bool,
    }

    impl WinBatteries {
        pub fn new() -> Self {
            Self { com: false }
        }
    }

    impl Default for WinBatteries {
        fn default() -> Self {
            Self::new()
        }
    }

    fn present_nodes() -> Result<Vec<u16>, String> {
        for _ in 0..3 {
            let mut length = 0u32;
            // SAFETY: 先取长度再按长度分配缓冲区；列表变长时返回 CR_BUFFER_SMALL 并重试。
            unsafe {
                let status = CM_Get_Device_ID_List_SizeW(
                    &mut length,
                    PCWSTR::null(),
                    CM_GETIDLIST_FILTER_PRESENT,
                );
                if status != CR_SUCCESS {
                    return Err(format!("数设备节点失败（{}）", status.0));
                }
                let mut ids = vec![0u16; length as usize];
                let status =
                    CM_Get_Device_ID_ListW(PCWSTR::null(), &mut ids, CM_GETIDLIST_FILTER_PRESENT);
                if status == CR_SUCCESS {
                    return Ok(ids);
                }
                if status != CR_BUFFER_SMALL {
                    return Err(format!("列设备节点失败（{}）", status.0));
                }
            }
        }
        Err("枚举时设备列表一直在变".into())
    }

    fn property<const N: usize>(
        node: u32,
        key: &DEVPROPKEY,
    ) -> Option<(DEVPROPTYPE, [u8; N], usize)> {
        let mut buffer = [0u8; N];
        let mut kind = DEVPROPTYPE(0);
        let mut length = N as u32;
        // SAFETY: 缓冲区长度如实传入；返回后检查长度不超过缓冲区。
        let status = unsafe {
            CM_Get_DevNode_PropertyW(
                node,
                key,
                &mut kind,
                Some(buffer.as_mut_ptr()),
                &mut length,
                0,
            )
        };
        (status == CR_SUCCESS && length as usize <= N).then_some((kind, buffer, length as usize))
    }

    fn friendly_name(node: u32) -> Option<String> {
        let (kind, buffer, length) = property::<1024>(node, &DEVPKEY_Device_FriendlyName)
            .or_else(|| property::<1024>(node, &DEVPKEY_NAME))?;
        if kind != DEVPROP_TYPE_STRING {
            return None;
        }
        let text: Vec<u16> = buffer[..length]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .take_while(|value| *value != 0)
            .collect();
        let name = String::from_utf16_lossy(&text);
        (!name.trim().is_empty()).then_some(name)
    }

    fn nodes() -> Result<Vec<Node>, String> {
        let ids = present_nodes()?;
        let mut nodes = Vec::new();
        for instance in ids
            .split(|unit| *unit == 0)
            .take_while(|item| !item.is_empty())
        {
            let mut wide = instance.to_vec();
            wide.push(0);
            let mut node = 0u32;
            // SAFETY: wide 以 0 结尾，调用期间有效。
            if unsafe {
                CM_Locate_DevNodeW(&mut node, PCWSTR(wide.as_ptr()), CM_LOCATE_DEVNODE_NORMAL)
            } != CR_SUCCESS
            {
                continue;
            }
            let connected = matches!(
                property::<1>(node, &CONNECTED),
                Some((DEVPROP_TYPE_BOOLEAN, [255 | 1], 1))
            );
            let percent = match property::<4>(node, &BATTERY) {
                Some((DEVPROP_TYPE_BYTE, bytes, 1)) => Some(u32::from(bytes[0])),
                Some((DEVPROP_TYPE_UINT32, bytes, 4)) => Some(u32::from_le_bytes(bytes)),
                _ => None,
            }
            .filter(|value| *value <= 100)
            .map(|value| value as u8);
            if !connected && percent.is_none() {
                continue;
            }
            let Some((DEVPROP_TYPE_GUID, container, 16)) =
                property::<16>(node, &DEVPKEY_Device_ContainerId)
            else {
                continue;
            };
            nodes.push(Node {
                device_id: String::from_utf16_lossy(instance).to_ascii_uppercase(),
                connected,
                percent,
                container,
                name: friendly_name(node),
            });
        }
        Ok(nodes)
    }

    /// 低功耗蓝牙标准电池服务；读不到返回 None。
    fn standard_battery(device: &BluetoothLEDevice) -> Option<u8> {
        let cached = BluetoothCacheMode::Cached;
        let services = device
            .GetGattServicesForUuidWithCacheModeAsync(BATTERY_SERVICE, cached)
            .ok()?
            .get()
            .ok()?;
        if services.Status().ok()? != GattCommunicationStatus::Success {
            return None;
        }
        let service = services.Services().ok()?.GetAt(0).ok()?;
        let characteristics = service
            .GetCharacteristicsForUuidWithCacheModeAsync(BATTERY_LEVEL, cached)
            .ok()?
            .get()
            .ok()?;
        if characteristics.Status().ok()? != GattCommunicationStatus::Success {
            return None;
        }
        let level = characteristics.Characteristics().ok()?.GetAt(0).ok()?;
        let result = level
            .ReadValueWithCacheModeAsync(BluetoothCacheMode::Uncached)
            .ok()?
            .get()
            .ok()?;
        if result.Status().ok()? != GattCommunicationStatus::Success {
            return None;
        }
        let value = DataReader::FromBuffer(&result.Value().ok()?)
            .ok()?
            .ReadByte()
            .ok()?;
        (value <= 100).then_some(value)
    }

    /// 已连接的低功耗蓝牙设备：给没电量的读数补上，或新增（同 PaneDuo `bluetooth::supplement`）。
    fn supplement(readings: &mut Vec<(Peripheral, Option<u64>)>) {
        let Ok(selector) = BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(
            BluetoothConnectionStatus::Connected,
        ) else {
            return;
        };
        let Ok(devices) =
            DeviceInformation::FindAllAsyncAqsFilter(&selector).and_then(|op| op.get())
        else {
            return;
        };
        for info in devices {
            let Ok(id) = info.Id() else { continue };
            let Ok(device) = BluetoothLEDevice::FromIdAsync(&id).and_then(|op| op.get()) else {
                continue;
            };
            let Ok(address) = device.BluetoothAddress() else {
                continue;
            };
            let existing = readings.iter_mut().find(|(_, a)| *a == Some(address));
            if existing.as_ref().is_some_and(|(r, _)| r.percent.is_some()) {
                continue;
            }
            let Some(percent) = standard_battery(&device) else {
                continue;
            };
            if device.ConnectionStatus().ok() != Some(BluetoothConnectionStatus::Connected) {
                continue;
            }
            if let Some((reading, _)) = existing {
                reading.percent = Some(percent);
            } else if let Ok(name) = info.Name() {
                readings.push((
                    Peripheral {
                        id: format!("ble:{address:012x}"),
                        name: name.to_string(),
                        percent: Some(percent),
                        estimated: false,
                        wired: false,
                        stale: false,
                    },
                    Some(address),
                ));
            }
        }
    }

    impl Batteries for WinBatteries {
        fn read(&mut self) -> Vec<Peripheral> {
            if !self.com {
                // SAFETY: 本线程（电量后台线程）首次使用 WinRT 前初始化 COM；重复初始化无害。
                let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                self.com = true;
            }
            let mut readings = match nodes() {
                Ok(nodes) => group(&nodes),
                Err(error) => {
                    tracing::warn!(target: "mouseshare::battery", %error, "电量：设备树读取失败");
                    Vec::new()
                }
            };
            // 罗技接收器的 HID 超时不能拖慢蓝牙读取：并行。
            let hid = std::thread::scope(|scope| {
                let receiver = scope.spawn(crate::hidpp::read);
                supplement(&mut readings);
                receiver.join().unwrap_or_default()
            });
            let mut out: Vec<Peripheral> = readings.into_iter().map(|(r, _)| r).collect();
            out.extend(hid);
            out.sort_by(|a, b| a.name.cmp(&b.name));
            tracing::debug!(target: "mouseshare::battery", count = out.len(), "电量：读取完成");
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(
        device_id: &str,
        connected: bool,
        percent: Option<u8>,
        container: u8,
        name: Option<&str>,
    ) -> Node {
        Node {
            device_id: device_id.into(),
            connected,
            percent,
            container: [container; 16],
            name: name.map(Into::into),
        }
    }

    #[test]
    fn 解析蓝牙地址() {
        assert_eq!(
            bluetooth_address("BTHENUM\\DEV_A1B2C3D4E5F6\\X"),
            Some(0xa1b2_c3d4_e5f6)
        );
        assert_eq!(
            bluetooth_address("BTHLE\\DEV_001122334455\\Y"),
            Some(0x0011_2233_4455)
        );
        assert_eq!(bluetooth_address("USB\\VID_046D&PID_C547"), None);
    }

    #[test]
    fn 按容器汇总_名字取蓝牙远端节点() {
        let nodes = [
            node("HID\\X", false, Some(70), 1, Some("HID-compliant mouse")),
            node(
                "BTHLE\\DEV_001122334455\\Y",
                true,
                None,
                1,
                Some("MX Master 3S"),
            ),
            // 未连接、无电量：跳过
            node("BTHLE\\DEV_AABBCCDDEEFF\\Z", false, None, 2, Some("旧耳机")),
            // 容器 ID 全零：跳过
            node(
                "BTHLE\\DEV_AABBCCDDEEF0\\Z",
                true,
                Some(50),
                0,
                Some("无容器"),
            ),
        ];
        let out = group(&nodes);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0.name, "MX Master 3S");
        assert_eq!(out[0].0.percent, Some(70));
        assert_eq!(out[0].1, Some(0x0011_2233_4455));
    }

    #[test]
    fn 有电量但容器未连接的不显示() {
        let out = group(&[node("HID\\X", false, Some(40), 3, Some("鼠标"))]);
        assert!(out.is_empty());
    }
}
