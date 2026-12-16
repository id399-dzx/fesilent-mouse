//! macOS 外设电量（F-1068 二期）：IORegistry 里带 `BatteryPercent` 的 HID 服务。
//!
//! 妙控键盘 / 鼠标 / 触控板等由系统驱动上报到 `AppleDeviceManagementHIDEventService`；
//! 部分第三方蓝牙 HID 设备也在 `IOHIDDevice` 节点带 `BatteryPercent`。按名字去重。

use ms_platform::battery::Peripheral;

/// 去重：同名只留一个（多个 HID 接口指向同一设备），优先有电量的。
pub(crate) fn dedupe(readings: Vec<Peripheral>) -> Vec<Peripheral> {
    let mut out: Vec<Peripheral> = Vec::new();
    for reading in readings {
        match out.iter_mut().find(|r| r.name == reading.name) {
            Some(existing) if existing.percent.is_none() => *existing = reading,
            Some(_) => {}
            None => out.push(reading),
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

#[cfg(target_os = "macos")]
pub use imp::MacBatteries;

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::{CStr, c_char, c_void};

    use ms_platform::battery::{Batteries, Peripheral};

    use super::dedupe;

    type CFTypeRef = *const c_void;
    type IoObject = u32;

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOServiceMatching(name: *const c_char) -> CFTypeRef;
        fn IOServiceGetMatchingServices(
            main_port: u32,
            matching: CFTypeRef,
            existing: *mut IoObject,
        ) -> i32;
        fn IOIteratorNext(iterator: IoObject) -> IoObject;
        fn IOObjectRelease(object: IoObject) -> i32;
        fn IORegistryEntryCreateCFProperty(
            entry: IoObject,
            key: CFTypeRef,
            allocator: CFTypeRef,
            options: u32,
        ) -> CFTypeRef;
        fn IORegistryEntryGetRegistryEntryID(entry: IoObject, id: *mut u64) -> i32;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: CFTypeRef);
        fn CFStringCreateWithCString(
            alloc: CFTypeRef,
            s: *const c_char,
            encoding: u32,
        ) -> CFTypeRef;
        fn CFStringGetCString(s: CFTypeRef, buf: *mut c_char, size: isize, encoding: u32) -> bool;
        fn CFGetTypeID(cf: CFTypeRef) -> usize;
        fn CFStringGetTypeID() -> usize;
        fn CFNumberGetTypeID() -> usize;
        fn CFNumberGetValue(number: CFTypeRef, kind: i32, value: *mut c_void) -> bool;
    }

    const UTF8: u32 = 0x0800_0100;
    /// kCFNumberSInt64Type。
    const SINT64: i32 = 4;

    #[derive(Default)]
    pub struct MacBatteries;

    impl MacBatteries {
        pub fn new() -> Self {
            Self
        }
    }

    /// 读一个属性：字符串或数字；不存在 / 类型不符返回 None。
    enum Value {
        Text(String),
        Number(i64),
    }

    fn property(service: IoObject, name: &CStr) -> Option<Value> {
        // SAFETY: key 与属性均为本函数创建的 CF 对象，用完 CFRelease；缓冲区长度如实传入。
        unsafe {
            let key = CFStringCreateWithCString(std::ptr::null(), name.as_ptr(), UTF8);
            if key.is_null() {
                return None;
            }
            let value = IORegistryEntryCreateCFProperty(service, key, std::ptr::null(), 0);
            CFRelease(key);
            if value.is_null() {
                return None;
            }
            let kind = CFGetTypeID(value);
            let out = if kind == CFStringGetTypeID() {
                let mut buf = [0 as c_char; 256];
                CFStringGetCString(value, buf.as_mut_ptr(), buf.len() as isize, UTF8).then(|| {
                    Value::Text(CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned())
                })
            } else if kind == CFNumberGetTypeID() {
                let mut number = 0i64;
                CFNumberGetValue(value, SINT64, (&raw mut number).cast())
                    .then_some(Value::Number(number))
            } else {
                None
            };
            CFRelease(value);
            out
        }
    }

    fn scan(class: &CStr, out: &mut Vec<Peripheral>) {
        // SAFETY: 标准 IOKit 枚举；matching 字典被 IOServiceGetMatchingServices 消费；
        // 迭代器与每个 service 用完释放。
        unsafe {
            let matching = IOServiceMatching(class.as_ptr());
            if matching.is_null() {
                return;
            }
            let mut iter: IoObject = 0;
            if IOServiceGetMatchingServices(0, matching, &mut iter) != 0 {
                return;
            }
            loop {
                let service = IOIteratorNext(iter);
                if service == 0 {
                    break;
                }
                let percent = match property(service, c"BatteryPercent") {
                    Some(Value::Number(n)) if (0..=100).contains(&n) => Some(n as u8),
                    _ => None,
                };
                let name = match property(service, c"Product") {
                    Some(Value::Text(name)) if !name.trim().is_empty() => Some(name),
                    _ => None,
                };
                if let (Some(percent), Some(name)) = (percent, name) {
                    let mut id = 0u64;
                    IORegistryEntryGetRegistryEntryID(service, &mut id);
                    out.push(Peripheral {
                        id: format!("ioreg:{id:x}"),
                        name,
                        percent: Some(percent),
                        estimated: false,
                        wired: false,
                        stale: false,
                    });
                }
                IOObjectRelease(service);
            }
            IOObjectRelease(iter);
        }
    }

    impl Batteries for MacBatteries {
        fn read(&mut self) -> Vec<Peripheral> {
            let mut out = Vec::new();
            scan(c"AppleDeviceManagementHIDEventService", &mut out);
            scan(c"IOHIDDevice", &mut out);
            let out = dedupe(out);
            tracing::debug!(target: "mouseshare::battery", count = out.len(), "电量：读取完成");
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(name: &str, percent: Option<u8>) -> Peripheral {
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
    fn 同名去重_保留有电量的() {
        let out = dedupe(vec![
            p("Magic Mouse", None),
            p("Magic Keyboard", Some(80)),
            p("Magic Mouse", Some(55)),
        ]);
        assert_eq!(out.len(), 2);
        assert_eq!(out[1].name, "Magic Mouse");
        assert_eq!(out[1].percent, Some(55));
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "真机只读：打印本机外设电量"]
    fn 真机只读枚举() {
        use ms_platform::battery::Batteries as _;
        for r in MacBatteries::new().read() {
            eprintln!("{} {:?}%", r.name, r.percent);
        }
    }
}
