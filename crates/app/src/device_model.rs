//! 本机真实机型识别：界面据此绘制笔记本、一体机、小主机等外观，并显示型号名。
//!
//! 识别在后台线程做一次（macOS `system_profiler` 约 70ms），结果缓存；
//! 识别完成前界面按系统给出通用外观，不阻塞首帧。

use std::sync::OnceLock;

/// 设备外观类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceForm {
    /// 笔记本：屏幕 + 键盘底座。
    Laptop,
    /// 一体机（iMac）：带下巴的屏幕 + 支架。
    AllInOne,
    /// 小主机（Mac mini / Mac Studio）：显示器 + 扁平主机。
    CompactDesktop,
    /// 塔式主机（Mac Pro / PC 台式机）：显示器 + 立式机箱。
    Tower,
    /// 型号未知：只画显示器。
    Display,
}

/// 机型摘要。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceModel {
    pub form: DeviceForm,
    /// 展示用型号名，如「Mac mini」「ThinkPad X1 Carbon」。
    pub name: String,
}

static LOCAL: OnceLock<DeviceModel> = OnceLock::new();

/// 启动后台识别；重复调用无副作用。
pub fn spawn_detect_local() {
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if LOCAL.get().is_some() || STARTED.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("device-model".into())
        .spawn(|| {
            local_or_detect();
        });
}

/// 本机机型；识别尚未完成时为 `None`。
pub fn local() -> Option<&'static DeviceModel> {
    LOCAL.get()
}

/// 电脑名（局域网列表里给其他设备看的名字）。macOS 取「共享」里的电脑名，
/// Windows 取 COMPUTERNAME；都取不到时用主机名，最后回落为型号名。
static COMPUTER_NAME: OnceLock<String> = OnceLock::new();

/// 预览/宣传素材用：指定电脑名，避免截图露出真实主机名（已读取则不覆盖）。
pub fn set_computer_name_for_preview(name: &str) {
    let _ = COMPUTER_NAME.set(name.to_owned());
}

pub fn computer_name() -> &'static str {
    COMPUTER_NAME.get_or_init(|| {
        #[cfg(target_os = "macos")]
        let name = std::process::Command::new("/usr/sbin/scutil")
            .args(["--get", "ComputerName"])
            .output()
            .ok()
            .filter(|out| out.status.success())
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned());
        #[cfg(target_os = "windows")]
        let name = std::env::var("COMPUTERNAME").ok();
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let name: Option<String> = None;
        name.filter(|n| !n.trim().is_empty())
            .or_else(|| {
                std::env::var("HOSTNAME")
                    .ok()
                    .filter(|n| !n.trim().is_empty())
            })
            .unwrap_or_else(|| local_or_detect().name.clone())
    })
}

/// 预览/宣传素材用：在识别前指定本机机型（已识别则不覆盖）。
pub fn set_local_for_preview(model: DeviceModel) {
    let _ = LOCAL.set(model);
}

/// 本机机型，尚未识别时就地识别（阻塞约 70ms，只在后台线程调用）。
pub fn local_or_detect() -> &'static DeviceModel {
    LOCAL.get_or_init(detect)
}

/// 线上编号（SPEC §3 DeviceInfo.form）。
impl DeviceForm {
    pub fn code(self) -> u8 {
        match self {
            Self::Display => 0,
            Self::Laptop => 1,
            Self::AllInOne => 2,
            Self::CompactDesktop => 3,
            Self::Tower => 4,
        }
    }

    /// 未知编号（更新版本新增的外观）按仅显示器处理。
    pub fn from_code(code: u8) -> Self {
        match code {
            1 => Self::Laptop,
            2 => Self::AllInOne,
            3 => Self::CompactDesktop,
            4 => Self::Tower,
            _ => Self::Display,
        }
    }
}

/// 型号名上线长度。
const MODEL_MAX_CHARS: usize = 64;

impl DeviceModel {
    pub fn to_wire(&self) -> ms_proto::DeviceInfo {
        ms_proto::DeviceInfo {
            form: self.form.code(),
            model: self.name.chars().take(MODEL_MAX_CHARS).collect(),
        }
    }

    /// 对端发来的机型：去掉控制字符并截断，空名回落为「对端设备」。
    pub fn from_wire(info: &ms_proto::DeviceInfo) -> Self {
        let name: String = info
            .model
            .chars()
            .filter(|c| !c.is_control())
            .take(MODEL_MAX_CHARS)
            .collect();
        let name = name.trim();
        Self {
            form: DeviceForm::from_code(info.form),
            name: if name.is_empty() {
                "对端设备".to_owned()
            } else {
                name.to_owned()
            },
        }
    }
}

#[cfg(target_os = "macos")]
fn detect() -> DeviceModel {
    let output = std::process::Command::new("/usr/sbin/system_profiler")
        .args(["SPHardwareDataType", "-json"])
        .output()
        .ok()
        .filter(|out| out.status.success());
    let (name, identifier) = output
        .and_then(|out| serde_json::from_slice::<serde_json::Value>(&out.stdout).ok())
        .and_then(|json| {
            let item = json.get("SPHardwareDataType")?.get(0)?.clone();
            let field = |key: &str| {
                item.get(key)
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_owned()
            };
            Some((field("machine_name"), field("machine_model")))
        })
        .unwrap_or_default();
    let model = mac_model(&name, &identifier);
    tracing::info!(target: "mouseshare::app", name = %model.name, identifier = %identifier, form = ?model.form, "本机机型");
    model
}

#[cfg(target_os = "windows")]
fn detect() -> DeviceModel {
    let info = ms_platform_windows::system_info::system_model();
    let model = windows_model(
        &info.manufacturer,
        &info.product,
        &info.family,
        info.has_battery,
    );
    tracing::info!(target: "mouseshare::app", name = %model.name, form = ?model.form, "本机机型");
    model
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn detect() -> DeviceModel {
    DeviceModel {
        form: DeviceForm::Display,
        name: "本机".into(),
    }
}

/// 由 macOS 型号名（优先）或型号标识推断外观。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn mac_model(name: &str, identifier: &str) -> DeviceModel {
    let name = name.trim();
    let key = if name.is_empty() { identifier } else { name };
    let lower = key.to_ascii_lowercase().replace(' ', "");
    let form = if lower.starts_with("macbook") {
        DeviceForm::Laptop
    } else if lower.starts_with("imac") {
        DeviceForm::AllInOne
    } else if lower.starts_with("macmini") || lower.starts_with("macstudio") {
        DeviceForm::CompactDesktop
    } else if lower.starts_with("macpro") {
        DeviceForm::Tower
    } else {
        DeviceForm::Display
    };
    let name = if !name.is_empty() {
        name.to_owned()
    } else {
        match form {
            DeviceForm::Laptop => "MacBook",
            DeviceForm::AllInOne => "iMac",
            DeviceForm::CompactDesktop => "Mac mini",
            DeviceForm::Tower => "Mac Pro",
            DeviceForm::Display => "Mac",
        }
        .to_owned()
    };
    DeviceModel { form, name }
}

/// OEM 未填写型号时常见的占位串。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn is_placeholder(value: &str) -> bool {
    let lower = value.trim().to_ascii_lowercase();
    lower.is_empty()
        || lower.contains("to be filled")
        || lower.contains("system product name")
        || lower.contains("default string")
        || lower.contains("not applicable")
        || lower == "none"
        || lower == "o.e.m."
}

/// 由 BIOS 字符串与电池推断 Windows 机型。联想把可读型号写在 SystemFamily，
/// 其余厂商写在 SystemProductName。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn windows_model(
    manufacturer: &str,
    product: &str,
    family: &str,
    has_battery: Option<bool>,
) -> DeviceModel {
    let form = match has_battery {
        Some(true) => DeviceForm::Laptop,
        Some(false) => DeviceForm::Tower,
        None => DeviceForm::Display,
    };
    let lenovo = manufacturer.trim().eq_ignore_ascii_case("lenovo");
    let candidates = if lenovo {
        [family, product]
    } else {
        [product, family]
    };
    let name = candidates
        .into_iter()
        .map(str::trim)
        .find(|value| !is_placeholder(value))
        .map(str::to_owned)
        .unwrap_or_else(|| {
            match form {
                DeviceForm::Laptop => "Windows 笔记本",
                DeviceForm::Tower => "Windows 台式机",
                _ => "Windows",
            }
            .to_owned()
        });
    DeviceModel { form, name }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_型号名决定外观() {
        assert_eq!(
            mac_model("Mac mini", "Mac16,10").form,
            DeviceForm::CompactDesktop
        );
        assert_eq!(mac_model("MacBook Pro", "Mac15,6").form, DeviceForm::Laptop);
        assert_eq!(mac_model("iMac", "Mac15,4").form, DeviceForm::AllInOne);
        assert_eq!(
            mac_model("Mac Studio", "Mac14,13").form,
            DeviceForm::CompactDesktop
        );
        assert_eq!(mac_model("Mac Pro", "Mac14,8").form, DeviceForm::Tower);
    }

    #[test]
    fn mac_型号名缺失时用旧标识回退() {
        let model = mac_model("", "MacBookAir10,1");
        assert_eq!(model.form, DeviceForm::Laptop);
        assert_eq!(model.name, "MacBook");
        assert_eq!(mac_model("", "Mac16,10").form, DeviceForm::Display);
    }

    #[test]
    fn windows_电池判断笔记本并跳过占位型号() {
        let laptop = windows_model("Dell Inc.", "XPS 13 9310", "XPS", Some(true));
        assert_eq!(laptop.form, DeviceForm::Laptop);
        assert_eq!(laptop.name, "XPS 13 9310");
        let desktop = windows_model(
            "System manufacturer",
            "System Product Name",
            "To be filled by O.E.M.",
            Some(false),
        );
        assert_eq!(desktop.form, DeviceForm::Tower);
        assert_eq!(desktop.name, "Windows 台式机");
    }

    #[test]
    fn 线上编号往返且未知编号按显示器处理() {
        for form in [
            DeviceForm::Display,
            DeviceForm::Laptop,
            DeviceForm::AllInOne,
            DeviceForm::CompactDesktop,
            DeviceForm::Tower,
        ] {
            assert_eq!(DeviceForm::from_code(form.code()), form);
        }
        assert_eq!(DeviceForm::from_code(200), DeviceForm::Display);
        let model = DeviceModel::from_wire(&ms_proto::DeviceInfo {
            form: 1,
            model: format!("  Mac\u{7}Book {}  ", "x".repeat(100)),
        });
        assert_eq!(model.form, DeviceForm::Laptop);
        assert!(model.name.starts_with("MacBook"));
        assert!(model.name.chars().count() <= MODEL_MAX_CHARS);
        let empty = DeviceModel::from_wire(&ms_proto::DeviceInfo {
            form: 9,
            model: " ".into(),
        });
        assert_eq!(empty.name, "对端设备");
        assert_eq!(empty.form, DeviceForm::Display);
    }

    #[test]
    fn windows_联想优先使用系列名() {
        let model = windows_model(
            "LENOVO",
            "20XW0026CD",
            "ThinkPad X1 Carbon Gen 9",
            Some(true),
        );
        assert_eq!(model.name, "ThinkPad X1 Carbon Gen 9");
    }
}
