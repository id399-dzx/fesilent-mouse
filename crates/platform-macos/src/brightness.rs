//! macOS 显示器亮度（F-1068）。
//!
//! - 外接显示器（Apple 芯片）：IORegistry 里 `Location = External` 的 `DCPAVServiceProxy`，经
//!   IOKit 私有的 `IOAVService` I²C 读写 DDC/CI VCP 0x10（与开源 m1ddc / MonitorControl 同法）。
//!   私有符号运行时 `dlsym` 取，取不到（如 Intel Mac）即标「暂不支持」。
//! - 内建屏：私有框架 DisplayServices 的 `DisplayServicesGet/SetBrightness`，同样运行时加载。

/// DDC/CI 校验和：目标地址 0x6E、源地址 0x51 与各字节异或。
pub fn ddc_checksum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0x6E ^ 0x51, |acc, b| acc ^ b)
}

/// 「设置指定 VCP 码」写包：长度 0x84、操作码 0x03、代码、值高低字节、校验和。
pub fn set_vcp_packet(vcp: u8, value: u16) -> [u8; 6] {
    let [hi, lo] = value.to_be_bytes();
    let body = [0x84, 0x03, vcp, hi, lo];
    [
        body[0],
        body[1],
        body[2],
        body[3],
        body[4],
        ddc_checksum(&body),
    ]
}

/// 「设置 VCP 0x10」写包。
pub fn set_brightness_packet(value: u16) -> [u8; 6] {
    set_vcp_packet(0x10, value)
}

/// 「读取指定 VCP 码」请求包。
pub fn get_vcp_request(vcp: u8) -> [u8; 4] {
    let body = [0x82, 0x01, vcp];
    [body[0], body[1], body[2], ddc_checksum(&body)]
}

/// 「读取 VCP 0x10」请求包。
pub fn get_brightness_request() -> [u8; 4] {
    get_vcp_request(0x10)
}

/// 解析指定 VCP 读回：按「0x02 结果 <vcp> 类型 最大高 最大低 当前高 当前低」定位。
pub fn parse_vcp_reply_for(buf: &[u8], vcp: u8) -> Option<(u16, u16)> {
    buf.windows(8).find_map(|w| {
        (w[0] == 0x02 && w[1] == 0x00 && w[2] == vcp).then(|| {
            let max = u16::from_be_bytes([w[4], w[5]]);
            let cur = u16::from_be_bytes([w[6], w[7]]);
            (cur, max)
        })
    })
}

/// 解析 VCP 0x10 读回。
pub fn parse_vcp_reply(buf: &[u8]) -> Option<(u16, u16)> {
    parse_vcp_reply_for(buf, 0x10)
}

#[cfg(target_os = "macos")]
pub use imp::MacBrightness;

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::{CStr, c_char, c_int, c_void};
    use std::time::Duration;

    use ms_platform::brightness::{
        Brightness, DisplayBrightness, VCP_BRIGHTNESS, VCP_CONTRAST, VCP_INPUT_SOURCE, VCP_VOLUME,
        percent_from_vcp, vcp_from_percent,
    };
    use ms_platform::{PlatformError, Result};

    use super::{get_vcp_request, parse_vcp_reply_for, set_vcp_packet};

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
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGMainDisplayID() -> u32;
        fn CGDisplayIsBuiltin(display: u32) -> u32;
    }

    unsafe extern "C" {
        fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    const UTF8: u32 = 0x0800_0100;
    const RTLD_LAZY: c_int = 1;
    /// macOS 的 RTLD_DEFAULT（在已加载的所有映像里找符号）。
    const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;
    const DDC_ADDRESS: u32 = 0x37;
    const DDC_REGISTER: u32 = 0x51;

    type CreateWithService = unsafe extern "C" fn(CFTypeRef, IoObject) -> CFTypeRef;
    type I2c = unsafe extern "C" fn(CFTypeRef, u32, u32, *mut u8, u32) -> i32;
    type GetBrightness = unsafe extern "C" fn(u32, *mut f32) -> i32;
    type SetBrightness = unsafe extern "C" fn(u32, f32) -> i32;

    struct AvApi {
        create: CreateWithService,
        read: I2c,
        write: I2c,
    }

    struct DsApi {
        get: GetBrightness,
        set: SetBrightness,
    }

    /// 运行时取符号；取不到返回 None。
    fn symbol(handle: *mut c_void, name: &CStr) -> Option<*mut c_void> {
        // SAFETY: handle 为 dlopen 结果或 RTLD_DEFAULT；name 为以 NUL 结尾的常量。
        let p = unsafe { dlsym(handle, name.as_ptr()) };
        (!p.is_null()).then_some(p)
    }

    fn av_api() -> Option<AvApi> {
        // SAFETY: 三个符号的签名与 m1ddc 等开源实现一致（IOKit 私有 IOAVService）。
        unsafe {
            Some(AvApi {
                create: std::mem::transmute::<*mut c_void, CreateWithService>(symbol(
                    RTLD_DEFAULT,
                    c"IOAVServiceCreateWithService",
                )?),
                read: std::mem::transmute::<*mut c_void, I2c>(symbol(
                    RTLD_DEFAULT,
                    c"IOAVServiceReadI2C",
                )?),
                write: std::mem::transmute::<*mut c_void, I2c>(symbol(
                    RTLD_DEFAULT,
                    c"IOAVServiceWriteI2C",
                )?),
            })
        }
    }

    fn ds_api() -> Option<DsApi> {
        // SAFETY: 系统私有框架的固定路径；签名与公开资料一致。dlopen 失败返回空指针。
        unsafe {
            let handle = dlopen(
                c"/System/Library/PrivateFrameworks/DisplayServices.framework/DisplayServices"
                    .as_ptr(),
                RTLD_LAZY,
            );
            if handle.is_null() {
                return None;
            }
            Some(DsApi {
                get: std::mem::transmute::<*mut c_void, GetBrightness>(symbol(
                    handle,
                    c"DisplayServicesGetBrightness",
                )?),
                set: std::mem::transmute::<*mut c_void, SetBrightness>(symbol(
                    handle,
                    c"DisplayServicesSetBrightness",
                )?),
            })
        }
    }

    /// 一块外接显示器的 AV 服务（持有 CF 对象，Drop 时释放）。
    struct External {
        service: CFTypeRef,
        /// 最近一次读到 / 写入的亮度 (当前, 最大)。
        last: Option<(u16, u16)>,
        contrast_max: u16,
        volume_max: u16,
    }

    impl Drop for External {
        fn drop(&mut self) {
            // SAFETY: service 由 IOAVServiceCreateWithService 创建（+1），只释放一次。
            unsafe { CFRelease(self.service) };
        }
    }

    // SAFETY: AV 服务对象只在持有它的 MacBrightness 里使用，不跨线程共享（亮度在单一后台线程读写）。
    unsafe impl Send for External {}

    pub struct MacBrightness {
        av: Option<AvApi>,
        ds: Option<DsApi>,
        externals: Vec<External>,
    }

    impl MacBrightness {
        pub fn new() -> Self {
            let av = av_api();
            let ds = ds_api();
            tracing::info!(target: "mouseshare::mac", ddc = av.is_some(), builtin = ds.is_some(), "亮度接口加载");
            Self {
                av,
                ds,
                externals: Vec::new(),
            }
        }

        /// 重新枚举外接显示器的 AV 服务。
        fn enumerate(&mut self) {
            self.externals.clear();
            let Some(av) = &self.av else { return };
            // SAFETY: 标准 IOKit 枚举；matching 字典被 IOServiceGetMatchingServices 消费；
            // 迭代器与每个 service 用完释放；CF 属性用完 CFRelease。
            unsafe {
                let matching = IOServiceMatching(c"DCPAVServiceProxy".as_ptr());
                if matching.is_null() {
                    return;
                }
                let mut iter: IoObject = 0;
                if IOServiceGetMatchingServices(0, matching, &mut iter) != 0 {
                    return;
                }
                let key = CFStringCreateWithCString(std::ptr::null(), c"Location".as_ptr(), UTF8);
                loop {
                    let service = IOIteratorNext(iter);
                    if service == 0 {
                        break;
                    }
                    let location =
                        IORegistryEntryCreateCFProperty(service, key, std::ptr::null(), 0);
                    let external = !location.is_null()
                        && CFGetTypeID(location) == CFStringGetTypeID()
                        && cf_string(location).as_deref() == Some("External");
                    if !location.is_null() {
                        CFRelease(location);
                    }
                    if external {
                        let created = (av.create)(std::ptr::null(), service);
                        if !created.is_null() {
                            self.externals.push(External {
                                service: created,
                                last: None,
                                contrast_max: 100,
                                volume_max: 100,
                            });
                        }
                    }
                    IOObjectRelease(service);
                }
                if !key.is_null() {
                    CFRelease(key);
                }
                IOObjectRelease(iter);
            }
        }

        fn read_vcp(&self, service: CFTypeRef, vcp: u8) -> Option<(u16, u16)> {
            let av = self.av.as_ref()?;
            let mut request = get_vcp_request(vcp);
            let mut reply = [0u8; 12];
            // SAFETY: service 为有效 AV 服务；缓冲区长度如实传入。
            unsafe {
                if (av.write)(
                    service,
                    DDC_ADDRESS,
                    DDC_REGISTER,
                    request.as_mut_ptr(),
                    request.len() as u32,
                ) != 0
                {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(40));
                if (av.read)(
                    service,
                    DDC_ADDRESS,
                    DDC_REGISTER,
                    reply.as_mut_ptr(),
                    reply.len() as u32,
                ) != 0
                {
                    return None;
                }
            }
            parse_vcp_reply_for(&reply, vcp)
        }

        fn write_vcp(&self, service: CFTypeRef, vcp: u8, value: u16) -> Result<()> {
            let av = self
                .av
                .as_ref()
                .ok_or_else(|| PlatformError::Api("IOAVService 不可用".into()))?;
            let mut packet = set_vcp_packet(vcp, value);
            // 同 m1ddc：写两次，间隔 10 ms，部分显示器第一次会丢。
            let mut status = 0;
            for _ in 0..2 {
                std::thread::sleep(Duration::from_millis(10));
                // SAFETY: service 有效；缓冲区长度如实传入。
                status = unsafe {
                    (av.write)(
                        service,
                        DDC_ADDRESS,
                        DDC_REGISTER,
                        packet.as_mut_ptr(),
                        packet.len() as u32,
                    )
                };
            }
            if status == 0 {
                Ok(())
            } else {
                Err(PlatformError::Api(format!("DDC 写入失败：{status:#x}")))
            }
        }
    }

    impl Default for MacBrightness {
        fn default() -> Self {
            Self::new()
        }
    }

    fn cf_string(s: CFTypeRef) -> Option<String> {
        let mut buf = [0 as c_char; 64];
        // SAFETY: s 为 CFString；缓冲区长度如实传入；成功时以 NUL 结尾，CStr 只在缓冲区内读。
        unsafe {
            CFStringGetCString(s, buf.as_mut_ptr(), buf.len() as isize, UTF8)
                .then(|| CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned())
        }
    }

    impl Brightness for MacBrightness {
        fn list(&mut self) -> Vec<DisplayBrightness> {
            let mut out = Vec::new();
            // SAFETY: 只读查询主显示器及其是否为内建屏。
            let (main, builtin) = unsafe {
                let main = CGMainDisplayID();
                (main, CGDisplayIsBuiltin(main) != 0)
            };
            if builtin {
                let entry = match &self.ds {
                    Some(ds) => {
                        let mut value = 0f32;
                        // SAFETY: 输出参数为栈上 f32。
                        let ok = unsafe { (ds.get)(main, &mut value) } == 0;
                        DisplayBrightness {
                            id: "builtin".into(),
                            name: "内建显示器".into(),
                            percent: ok.then(|| (value.clamp(0.0, 1.0) * 100.0).round() as u8),
                            estimated: false,
                            unsupported: (!ok).then(|| "系统未提供内建屏亮度".to_string()),
                            is_external: false,
                            contrast: None,
                            volume: None,
                            input_source: None,
                        }
                    }
                    None => DisplayBrightness {
                        id: "builtin".into(),
                        name: "内建显示器".into(),
                        percent: None,
                        estimated: false,
                        unsupported: Some("系统未提供内建屏亮度接口".into()),
                        is_external: false,
                        contrast: None,
                        volume: None,
                        input_source: None,
                    },
                };
                tracing::info!(target: "mouseshare::mac", name = %entry.name, percent = ?entry.percent, unsupported = ?entry.unsupported, "亮度：内建屏");
                out.push(entry);
            }
            if self.av.is_none() {
                tracing::info!(target: "mouseshare::mac", "亮度：没有 IOAVService（Intel Mac 或系统不提供），外接显示器暂不支持");
                return out;
            }
            self.enumerate();
            let count = self.externals.len();
            let mut reads = Vec::with_capacity(count);
            for ext in &self.externals {
                let bri = self
                    .read_vcp(ext.service, VCP_BRIGHTNESS)
                    .filter(|(_, m)| *m > 0);
                let con = self
                    .read_vcp(ext.service, VCP_CONTRAST)
                    .filter(|(_, m)| *m > 0);
                let vol = self
                    .read_vcp(ext.service, VCP_VOLUME)
                    .filter(|(_, m)| *m > 0);
                let inp = self
                    .read_vcp(ext.service, VCP_INPUT_SOURCE)
                    .map(|(cur, _)| cur & 0x00FF)
                    .filter(|c| *c != 0);
                reads.push((bri, con, vol, inp));
            }
            for (index, (ext, (bri, con, vol, inp))) in
                self.externals.iter_mut().zip(reads).enumerate()
            {
                let name = if count > 1 {
                    format!("外接显示器 {}", index + 1)
                } else {
                    "外接显示器".to_string()
                };
                if bri.is_some() {
                    ext.last = bri;
                }
                if let Some((_, max)) = con {
                    ext.contrast_max = max;
                }
                if let Some((_, max)) = vol {
                    ext.volume_max = max;
                }
                let entry = DisplayBrightness {
                    id: format!("ext:{index}"),
                    name,
                    percent: ext
                        .last
                        .map(|(cur, max)| percent_from_vcp(cur.into(), max.into())),
                    estimated: bri.is_none() && ext.last.is_some(),
                    unsupported: None,
                    is_external: true,
                    contrast: con.map(|(cur, max)| percent_from_vcp(cur.into(), max.into())),
                    volume: vol.map(|(cur, max)| percent_from_vcp(cur.into(), max.into())),
                    input_source: inp,
                };
                tracing::info!(target: "mouseshare::mac", name = %entry.name, percent = ?entry.percent, contrast = ?entry.contrast, volume = ?entry.volume, input = ?entry.input_source, read_ok = bri.is_some(), "亮度：外接显示器（DDC）");
                out.push(entry);
            }
            out
        }

        fn set(&mut self, id: &str, percent: u8) -> Result<()> {
            if id == "builtin" {
                let ds = self
                    .ds
                    .as_ref()
                    .ok_or_else(|| PlatformError::Api("内建屏亮度接口不可用".into()))?;
                // SAFETY: 主显示器 ID 与 0–1 的浮点亮度。
                let status =
                    unsafe { (ds.set)(CGMainDisplayID(), f32::from(percent.min(100)) / 100.0) };
                return if status == 0 {
                    Ok(())
                } else {
                    Err(PlatformError::Api(format!("设置内建屏亮度失败：{status}")))
                };
            }
            let index: usize = id
                .strip_prefix("ext:")
                .and_then(|n| n.parse().ok())
                .ok_or_else(|| PlatformError::Api(format!("未知显示器 {id}")))?;
            let (service, max) = {
                let ext = self
                    .externals
                    .get(index)
                    .ok_or_else(|| PlatformError::Api(format!("显示器 {id} 已不存在")))?;
                (ext.service, ext.last.map_or(100, |(_, max)| max))
            };
            let value = vcp_from_percent(percent, max.into()) as u16;
            self.write_vcp(service, VCP_BRIGHTNESS, value)?;
            if let Some(ext) = self.externals.get_mut(index) {
                ext.last = Some((value, max));
            }
            Ok(())
        }

        fn set_contrast(&mut self, id: &str, percent: u8) -> Result<()> {
            let index: usize = id
                .strip_prefix("ext:")
                .and_then(|n| n.parse().ok())
                .ok_or_else(|| PlatformError::Api("内建屏不支持对比度调节".into()))?;
            let (service, max) = {
                let ext = self
                    .externals
                    .get(index)
                    .ok_or_else(|| PlatformError::Api(format!("显示器 {id} 已不存在")))?;
                (ext.service, ext.contrast_max)
            };
            let value = vcp_from_percent(percent, max.into()) as u16;
            self.write_vcp(service, VCP_CONTRAST, value)
        }

        fn set_volume(&mut self, id: &str, percent: u8) -> Result<()> {
            let index: usize = id
                .strip_prefix("ext:")
                .and_then(|n| n.parse().ok())
                .ok_or_else(|| PlatformError::Api("内建屏请使用系统音量调节".into()))?;
            let (service, max) = {
                let ext = self
                    .externals
                    .get(index)
                    .ok_or_else(|| PlatformError::Api(format!("显示器 {id} 已不存在")))?;
                (ext.service, ext.volume_max)
            };
            let value = vcp_from_percent(percent, max.into()) as u16;
            self.write_vcp(service, VCP_VOLUME, value)
        }

        fn set_input_source(&mut self, id: &str, code: u16) -> Result<()> {
            let index: usize = id
                .strip_prefix("ext:")
                .and_then(|n| n.parse().ok())
                .ok_or_else(|| PlatformError::Api("内建屏不支持切换输入源".into()))?;
            let service = self
                .externals
                .get(index)
                .ok_or_else(|| PlatformError::Api(format!("显示器 {id} 已不存在")))?
                .service;
            self.write_vcp(service, VCP_INPUT_SOURCE, code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 真机只读枚举（不写亮度）：`cargo test -p ms-platform-macos 真机只读枚举 -- --ignored --nocapture`。
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn 真机只读枚举() {
        use ms_platform::brightness::Brightness as _;
        let mut b = MacBrightness::new();
        for d in b.list() {
            println!("{d:?}");
        }
    }

    #[test]
    fn ddc写包与校验和() {
        // 0x6E^0x51^0x84^0x03^0x10^0x00^0x32
        let packet = set_brightness_packet(50);
        assert_eq!(&packet[..5], &[0x84, 0x03, 0x10, 0x00, 0x32]);
        assert_eq!(packet[5], ddc_checksum(&[0x84, 0x03, 0x10, 0x00, 0x32]));
        assert_eq!(packet[5], 0x9A, "手算：6E^51^84^03^10^32");
        let request = get_brightness_request();
        assert_eq!(
            request,
            [0x82, 0x01, 0x10, 0x6E ^ 0x51 ^ 0x82 ^ 0x01 ^ 0x10]
        );
    }

    #[test]
    fn vcp读回按模式解析() {
        // 标准回复：6E 88 02 00 10 00 00 64 00 32 chk
        let reply = [
            0x6E, 0x88, 0x02, 0x00, 0x10, 0x00, 0x00, 0x64, 0x00, 0x32, 0x00, 0x00,
        ];
        assert_eq!(parse_vcp_reply(&reply), Some((0x32, 0x64)));
        // 前导字节不同（适配器去掉了地址字节）
        let shifted = [
            0x88, 0x02, 0x00, 0x10, 0x00, 0x00, 0x64, 0x00, 0x46, 0x00, 0x00, 0x00,
        ];
        assert_eq!(parse_vcp_reply(&shifted), Some((0x46, 0x64)));
        // 结果码非 0（不支持该 VCP）、截断、全零
        let unsupported = [
            0x6E, 0x88, 0x02, 0x01, 0x10, 0x00, 0x00, 0x64, 0x00, 0x32, 0x00, 0x00,
        ];
        assert_eq!(parse_vcp_reply(&unsupported), None);
        assert_eq!(parse_vcp_reply(&reply[..6]), None);
        assert_eq!(parse_vcp_reply(&[0u8; 12]), None);
    }
}
