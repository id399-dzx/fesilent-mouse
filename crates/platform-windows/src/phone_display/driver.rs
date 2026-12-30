//! 装、卸手机屏的驱动。装和卸要管理员权限，由主程序以管理员身份另起一个自己来做。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ms_platform::{PlatformError, Result};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_DEVNODE_STATUS_FLAGS, CM_Get_DevNode_Status, CM_PROB, CR_SUCCESS, DICD_GENERATE_ID,
    DIF_REGISTERDEVICE, DIGCF_PRESENT, DN_STARTED, DiUninstallDevice, GUID_DEVCLASS_DISPLAY,
    HDEVINFO, INSTALLFLAG_FORCE, MAX_CLASS_NAME_LEN, SP_DEVINFO_DATA, SPDRP_HARDWAREID,
    SUOI_FORCEDELETE, SetupDiCallClassInstaller, SetupDiCreateDeviceInfoList,
    SetupDiCreateDeviceInfoW, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo,
    SetupDiGetClassDevsW, SetupDiGetDevicePropertyW, SetupDiGetDeviceRegistryPropertyW,
    SetupDiGetINFClassW, SetupDiSetDeviceRegistryPropertyW, SetupUninstallOEMInfW,
    UpdateDriverForPlugAndPlayDevicesW,
};
use windows::Win32::Devices::Properties::{DEVPKEY_Device_DriverInfPath, DEVPROPTYPE};
use windows::Win32::Foundation::{
    BOOL, CloseHandle, ERROR_CANCELLED, ERROR_SUCCESS, HWND, WAIT_OBJECT_0,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ,
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegGetValueW, RegSetValueExW,
};
use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows::Win32::UI::Shell::{
    FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS,
    SHELLEXECUTEINFOW, SHGetKnownFolderPath, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{GUID, HSTRING, PCWSTR, w};

use super::{edid, settings_xml};

/// 编进来的驱动文件（见 build.rs）；开发版里是空的。
mod bundled {
    include!(concat!(env!("OUT_DIR"), "/phone_driver.rs"));
}

const HARDWARE_ID: &str = "Root\\MttVDD";
const SETTINGS_KEY: PCWSTR = w!("SOFTWARE\\MikeTheTech\\VirtualDisplayDriver");
const SETTINGS_VALUE: PCWSTR = w!("VDDPATH");
const FOLDER: [&str; 2] = ["Fesilent Mouse", "Phone Display"];
const LOG: &str = "install.log";
/// 装好以后等设备启动。
const START: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriverState {
    Missing,
    /// 电脑上有别人装的同一个驱动，它用的不是我们的设置
    Foreign,
    /// 装了但没启动，附设备管理器里的问题代码
    Stopped(u32),
    Ready,
}

pub fn state() -> DriverState {
    let Ok(devices) = Devices::present() else {
        return DriverState::Missing;
    };
    let Some(device) = devices.ours().next() else {
        return DriverState::Missing;
    };
    if folder().ok() != settings_folder() {
        return DriverState::Foreign;
    }
    let (mut status, mut problem) = (CM_DEVNODE_STATUS_FLAGS(0), CM_PROB(0));
    // SAFETY: 两个输出都指向栈上的变量；设备编号来自刚列出的设备。
    let read = unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, device.DevInst, 0) };
    if read == CR_SUCCESS && status.0 & DN_STARTED.0 != 0 {
        DriverState::Ready
    } else {
        DriverState::Stopped(problem.0)
    }
}

/// 装驱动，已经装过就换成这一版、重新读设置。要管理员权限。Windows 会问一次信不信任发布者。
pub fn install() -> Result<()> {
    let folder = folder()?;
    std::fs::create_dir_all(&folder)?;
    let log = Log(folder.join(LOG));
    let done = install_into(&folder, &log);
    log.end("安装", &done);
    done
}

fn install_into(folder: &Path, log: &Log) -> Result<()> {
    if bundled::FILES.is_empty() {
        return Err(PlatformError::Api("这个版本没有带手机屏的驱动".into()));
    }
    if state() == DriverState::Foreign {
        return Err(PlatformError::Api(
            "这台电脑上已经装了 Virtual Display Driver，请先卸载它".into(),
        ));
    }
    for (name, bytes) in bundled::FILES {
        std::fs::write(folder.join(name), bytes)?;
    }
    std::fs::write(folder.join("vdd_settings.xml"), settings_xml())?;
    std::fs::write(folder.join("user_edid.bin"), edid())?;
    std::fs::write(
        folder.join("LICENSE.txt"),
        include_str!("LICENSE-VirtualDisplayDriver.txt"),
    )?;
    log.line("文件已写好");
    point_driver_at(folder)?;
    log.line("驱动的设置位置已登记");
    let inf = HSTRING::from(folder.join("MttVDD.inf").as_path());
    let added = if Devices::present()?.ours().next().is_none() {
        add_device(&inf)?;
        log.line("设备已建好");
        true
    } else {
        false
    };
    let mut reboot = BOOL(0);
    // SAFETY: 两个字符串都以 0 结尾，在调用期间有效；reboot 指向栈上的变量。
    let updated = unsafe {
        UpdateDriverForPlugAndPlayDevicesW(
            None,
            &HSTRING::from(HARDWARE_ID),
            &inf,
            INSTALLFLAG_FORCE,
            Some(&mut reboot),
        )
    };
    if let Err(error) = updated {
        // 不留下一个没有驱动的设备
        if added {
            let _ = remove_devices(log);
        }
        return Err(api("Windows 没有装上驱动", &error));
    }
    log.line(&format!("驱动已装上，要重启：{}", reboot.as_bool()));
    let deadline = Instant::now() + START;
    loop {
        match state() {
            DriverState::Ready => return Ok(()),
            now if Instant::now() >= deadline => {
                return Err(PlatformError::Api(format!(
                    "驱动装上了，但没有启动（{now:?}）"
                )));
            }
            _ => std::thread::sleep(Duration::from_millis(200)),
        }
    }
}

/// 卸掉驱动和它的文件。别人装的不动。要管理员权限。
pub fn uninstall() -> Result<()> {
    if state() == DriverState::Foreign {
        return Err(PlatformError::Api("这个驱动不是本软件装的".into()));
    }
    let folder = folder()?;
    let log = Log(folder.join(LOG));
    let packages = remove_devices(&log)?;
    for package in packages {
        // SAFETY: 名字以 0 结尾；第三个参数按文档必须为空。
        let ok = unsafe { SetupUninstallOEMInfW(&HSTRING::from(&package), SUOI_FORCEDELETE, None) };
        if !ok.as_bool() {
            let error = windows::core::Error::from_win32();
            tracing::warn!(target: "mouseshare::phone", %error, package, "驱动包没删掉");
        }
    }
    // SAFETY: 键名以 0 结尾；上面已确认这个键指着我们自己的文件夹。
    let _ = unsafe { RegDeleteTreeW(HKEY_LOCAL_MACHINE, SETTINGS_KEY) };
    if folder.is_dir() {
        std::fs::remove_dir_all(&folder)?;
    }
    // 里面还有别的东西就删不掉，正好
    if let Some(parent) = folder.parent() {
        let _ = std::fs::remove_dir(parent);
    }
    Ok(())
}

/// 上一次安装留下的记录，给没有管理员权限的主程序写进自己的日志。
pub fn install_log() -> Option<String> {
    std::fs::read_to_string(folder().ok()?.join(LOG)).ok()
}

/// 以管理员身份再启动一次自己，等它做完。用户在授权框里点了「否」返回 `Ok(None)`，否则是退出码。
pub fn run_as_admin(arguments: &str) -> Result<Option<u32>> {
    let program = HSTRING::from(std::env::current_exe()?.as_path());
    let arguments = HSTRING::from(arguments);
    let mut request = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(program.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: request 的大小已填，其中的字符串在调用期间有效；拿到的进程句柄用完就关。
    unsafe {
        if let Err(error) = ShellExecuteExW(&mut request) {
            if error.code() == ERROR_CANCELLED.to_hresult() {
                return Ok(None);
            }
            return Err(api("没能请求管理员权限", &error));
        }
        let mut code = 1;
        let waited = WaitForSingleObject(request.hProcess, INFINITE);
        let read = GetExitCodeProcess(request.hProcess, &mut code);
        let _ = CloseHandle(request.hProcess);
        if waited != WAIT_OBJECT_0 {
            return Err(PlatformError::Api("等安装程序时出错".into()));
        }
        read.map_err(|error| api("读不到安装程序的结果", &error))?;
        Ok(Some(code))
    }
}

fn api(what: &str, error: &windows::core::Error) -> PlatformError {
    PlatformError::Api(format!(
        "{what}：{}（0x{:08X}）",
        error.message(),
        error.code().0
    ))
}

/// 一步一行，记在只有管理员能写的文件夹里。
struct Log(PathBuf);

impl Log {
    fn line(&self, text: &str) {
        use std::io::Write;
        tracing::info!(target: "mouseshare::phone", "手机屏驱动：{text}");
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.0);
        if let Ok(mut file) = file {
            let _ = writeln!(file, "{text}");
        }
    }

    fn end(&self, what: &str, result: &Result<()>) {
        match result {
            Ok(()) => self.line(&format!("{what}完成")),
            Err(error) => self.line(&format!("{what}失败：{error}")),
        }
    }
}

/// `%ProgramFiles%\Fesilent Mouse\Phone Display`：只有管理员能写，驱动宿主读得到。
pub(super) fn folder() -> Result<PathBuf> {
    // SAFETY: 传入已知文件夹 GUID 常量；成功返回的字符串用 CoTaskMemFree 释放。
    let root = unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None)
            .map_err(|error| api("找不到 Program Files", &error))?;
        let text = path.to_string();
        CoTaskMemFree(Some(path.0 as *const _));
        text.map_err(|error| PlatformError::Api(error.to_string()))?
    };
    Ok(FOLDER
        .iter()
        .fold(PathBuf::from(root), |at, name| at.join(name)))
}

/// 驱动现在从哪个文件夹读设置；没登记过就是它自己的默认位置，这里算没有。
fn settings_folder() -> Option<PathBuf> {
    let mut path = [0u16; 260];
    let mut size = std::mem::size_of_val(&path) as u32;
    // SAFETY: 缓冲区大小如实传入；系统保证写回的字符串以 0 结尾。
    let read = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            SETTINGS_KEY,
            SETTINGS_VALUE,
            RRF_RT_REG_SZ,
            None,
            Some(path.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let end = path.iter().position(|c| *c == 0)?;
    (read == ERROR_SUCCESS).then(|| PathBuf::from(String::from_utf16_lossy(&path[..end])))
}

fn point_driver_at(folder: &Path) -> Result<()> {
    let value: Vec<u8> = folder
        .to_string_lossy()
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut key = HKEY::default();
    // SAFETY: 键名、值名以 0 结尾；值是带结尾 0 的 UTF-16 字节；打开的键在末尾关掉。
    let written = unsafe {
        let opened = RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            SETTINGS_KEY,
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        );
        if opened != ERROR_SUCCESS {
            return Err(api("登记驱动的设置位置失败", &opened.to_hresult().into()));
        }
        let written = RegSetValueExW(key, SETTINGS_VALUE, None, REG_SZ, Some(&value));
        let _ = RegCloseKey(key);
        written
    };
    if written != ERROR_SUCCESS {
        return Err(api("登记驱动的设置位置失败", &written.to_hresult().into()));
    }
    Ok(())
}

/// 系统的一份设备名单，用完自动放掉。
struct Devices(HDEVINFO);

impl Drop for Devices {
    fn drop(&mut self) {
        // SAFETY: 句柄由本类型独占，只在这里释放一次。
        let _ = unsafe { SetupDiDestroyDeviceInfoList(self.0) };
    }
}

impl Devices {
    /// 此刻在的显示适配器。
    fn present() -> Result<Self> {
        // SAFETY: 类别 GUID 是常量，其余参数按文档可空。
        let set = unsafe {
            SetupDiGetClassDevsW(
                Some(&GUID_DEVCLASS_DISPLAY),
                PCWSTR::null(),
                None,
                DIGCF_PRESENT,
            )
        };
        set.map(Self)
            .map_err(|error| api("列不出显示适配器", &error))
    }

    /// 其中用这个驱动的。
    fn ours(&self) -> impl Iterator<Item = SP_DEVINFO_DATA> + '_ {
        (0..)
            .map_while(|index| {
                let mut device = blank_device();
                // SAFETY: 名单有效；device 的 cbSize 已填。
                unsafe { SetupDiEnumDeviceInfo(self.0, index, &mut device) }
                    .ok()
                    .map(|()| device)
            })
            .filter(|device| {
                self.hardware_ids(device)
                    .iter()
                    .any(|id| id.eq_ignore_ascii_case(HARDWARE_ID))
            })
    }

    fn hardware_ids(&self, device: &SP_DEVINFO_DATA) -> Vec<String> {
        let mut bytes = [0u8; 1024];
        // SAFETY: 名单与设备有效；缓冲区大小随切片传入。
        let read = unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                self.0,
                device,
                SPDRP_HARDWAREID,
                None,
                Some(&mut bytes),
                None,
            )
        };
        if read.is_err() {
            return Vec::new();
        }
        strings(&bytes)
    }

    /// 它的驱动包在系统里叫什么（`oem12.inf`）。
    fn package(&self, device: &SP_DEVINFO_DATA) -> Option<String> {
        let mut bytes = [0u8; 520];
        let mut kind = DEVPROPTYPE(0);
        // SAFETY: 名单与设备有效；缓冲区大小随切片传入；kind 指向栈上的变量。
        unsafe {
            SetupDiGetDevicePropertyW(
                self.0,
                device,
                &DEVPKEY_Device_DriverInfPath,
                &mut kind,
                Some(&mut bytes),
                None,
                0,
            )
        }
        .ok()?;
        strings(&bytes).into_iter().next()
    }
}

/// 一串以 0 隔开的 UTF-16 字符串，空串表示结束。
fn strings(bytes: &[u8]) -> Vec<String> {
    let (pairs, _) = bytes.as_chunks::<2>();
    let wide: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    wide.split(|c| *c == 0)
        .take_while(|part| !part.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

fn blank_device() -> SP_DEVINFO_DATA {
    SP_DEVINFO_DATA {
        cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
        ..Default::default()
    }
}

/// 建一个没有硬件的设备，驱动装在它上面。
fn add_device(inf: &HSTRING) -> Result<()> {
    let mut class = GUID::zeroed();
    let mut name = [0u16; MAX_CLASS_NAME_LEN as usize];
    let ids: Vec<u8> = HARDWARE_ID
        .encode_utf16()
        .chain([0, 0])
        .flat_map(u16::to_le_bytes)
        .collect();
    // SAFETY: 字符串都以 0 结尾；输出都指向栈上的变量，cbSize 已填；名单由 Devices 在返回时释放。
    let added = unsafe {
        SetupDiGetINFClassW(inf, &mut class, &mut name, None)
            .and_then(|()| SetupDiCreateDeviceInfoList(Some(&class), None))
            .and_then(|set| {
                let set = Devices(set);
                let mut device = blank_device();
                SetupDiCreateDeviceInfoW(
                    set.0,
                    PCWSTR(name.as_ptr()),
                    &class,
                    PCWSTR::null(),
                    None,
                    DICD_GENERATE_ID,
                    Some(&mut device),
                )?;
                SetupDiSetDeviceRegistryPropertyW(
                    set.0,
                    &mut device,
                    SPDRP_HARDWAREID,
                    Some(&ids),
                )?;
                SetupDiCallClassInstaller(DIF_REGISTERDEVICE, set.0, Some(&device))
            })
    };
    added.map_err(|error| api("建不了手机屏的设备", &error))
}

/// 删掉用这个驱动的设备，返回它们的驱动包。
fn remove_devices(log: &Log) -> Result<Vec<String>> {
    let devices = Devices::present()?;
    let mut packages = Vec::new();
    for device in devices.ours() {
        if let Some(package) = devices.package(&device)
            && !packages.contains(&package)
        {
            packages.push(package);
        }
        // SAFETY: 名单与设备有效；不需要父窗口。
        unsafe { DiUninstallDevice(HWND::default(), devices.0, &device, 0, None) }
            .map_err(|error| api("设备没删掉", &error))?;
    }
    log.line(&format!("设备已删除，驱动包 {packages:?}"));
    Ok(packages)
}
