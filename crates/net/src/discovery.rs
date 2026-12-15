//! mDNS/DNS-SD 服务发现（mdns-sd；DEVELOPMENT.md §1.1，FR-101/102）。
//!
//! 服务类型与 TXT 字段见 SPEC.md §2：`_mouseshare._udp.local.`，TXT = ver/id/name，
//! 另有可选的 model/form/os/busy（新版广播，旧版忽略未知字段、缺省按未知处理）。
//! 发现失败的手动 IP 兜底由上层直接用 `Endpoint::connect(addr)` 完成（FR-102）。

use std::collections::HashMap;
use std::net::IpAddr;

use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use tokio::sync::mpsc;

use crate::quic::NetError;

/// mDNS 服务类型（SPEC §2）。
pub const SERVICE_TYPE: &str = "_mouseshare._udp.local.";

const TXT_VER: &str = "ver";
const TXT_ID: &str = "id";
const TXT_NAME: &str = "name";
const TXT_MODEL: &str = "model";
const TXT_FORM: &str = "form";
const TXT_OS: &str = "os";
const TXT_BUSY: &str = "busy";
/// 可选电池状态：`"85"`（放电 85%）或 `"85c"`（充电/外接电源 85%）；台式机省略。
const TXT_BAT: &str = "bat";
/// 可选外设电量列表（`名称=电量;` 分隔，最多 5 台，单值 ≤220 字节）；旧版自动忽略。
const TXT_PBAT: &str = "pbat";
const TXT_PBAT_MAX_BYTES: usize = 220;

/// 局域网广播的一台外设电量摘要（跨机实时同步无线键鼠/耳机电量）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerPeripheral {
    pub name: String,
    pub percent: Option<u8>,
    pub estimated: bool,
    pub wired: bool,
}
/// 单个 TXT 文本值上限（字符），远低于 DNS 每条 255 字节的限制。
const TXT_TEXT_MAX: usize = 63;

/// 发现到的对端。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerInfo {
    pub device_id: String,
    /// 电脑名（旧版广播固定为 "Fesilent Mouse"）。
    pub name: String,
    pub proto_ver: u16,
    pub addrs: Vec<IpAddr>,
    pub port: u16,
    /// 机型名；旧版不广播。
    pub model: Option<String>,
    /// 外观编号，同 DeviceInfo.form；旧版不广播。
    pub form: Option<u8>,
    /// `macos` / `windows`；旧版不广播。
    pub os: Option<String>,
    /// 正在与其他设备会话，暂不可连接。
    pub busy: bool,
    /// 可选设备电量 `(百分比 0..=100, 是否充电/外接电源)`；台式机或旧版不广播。
    pub battery: Option<(u8, bool)>,
    /// 可选外设电量列表（由对端读到的蓝牙/HID++ 外设同步而来）。
    pub peripherals: Vec<PeerPeripheral>,
}

/// 本机广播内容。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Advertisement {
    pub device_id: String,
    pub name: String,
    pub model: String,
    pub form: u8,
    pub os: String,
    pub port: u16,
    pub busy: bool,
    /// 可选设备电量 `(百分比 0..=100, 是否充电/外接电源)`；台式机留 `None`。
    pub battery: Option<(u8, bool)>,
    /// 可选本机外设电量列表（跨机同步给对端）。
    pub peripherals: Vec<PeerPeripheral>,
}

/// 浏览事件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscoveryEvent {
    /// 新发现或广播内容更新。
    Found(PeerInfo),
    /// 对端停止广播或缓存过期。
    Lost { device_id: String },
}

fn clip(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .take(TXT_TEXT_MAX)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn format_battery(percent: u8, charging: bool) -> String {
    let pct = percent.min(100);
    if charging {
        format!("{pct}c")
    } else {
        pct.to_string()
    }
}

fn parse_battery(raw: &str) -> Option<(u8, bool)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (digits, charging) = match trimmed.strip_suffix(['c', 'C']) {
        Some(prefix) => (prefix, true),
        None => (trimmed, false),
    };
    let pct: u8 = digits.parse().ok()?;
    (pct <= 100).then_some((pct, charging))
}

fn format_peripherals(items: &[PeerPeripheral]) -> Option<String> {
    let mut out = String::new();
    for item in items.iter().take(5) {
        let name: String = item
            .name
            .chars()
            .filter(|c| !c.is_control() && *c != ';' && *c != '=')
            .take(22)
            .collect::<String>()
            .trim()
            .to_owned();
        if name.is_empty() {
            continue;
        }
        let val = if item.wired && item.percent.is_none() {
            "w".to_owned()
        } else if let Some(pct) = item.percent {
            let pct = pct.min(100);
            if item.estimated {
                format!("{pct}~")
            } else {
                pct.to_string()
            }
        } else {
            continue;
        };
        let piece = format!("{name}={val}");
        let needed = piece.len() + usize::from(!out.is_empty());
        if out.len() + needed > TXT_PBAT_MAX_BYTES {
            break;
        }
        if !out.is_empty() {
            out.push(';');
        }
        out.push_str(&piece);
    }
    (!out.is_empty()).then_some(out)
}

fn parse_peripherals(raw: &str) -> Vec<PeerPeripheral> {
    let mut out = Vec::new();
    for part in raw.split(';').take(8) {
        let Some((name, val)) = part.rsplit_once('=') else {
            continue;
        };
        let name = name.trim();
        let val = val.trim();
        if name.is_empty() || val.is_empty() {
            continue;
        }
        if val.eq_ignore_ascii_case("w") {
            out.push(PeerPeripheral {
                name: name.to_owned(),
                percent: None,
                estimated: false,
                wired: true,
            });
            continue;
        }
        let (digits, estimated) = match val.strip_suffix('~') {
            Some(prefix) => (prefix, true),
            None => (val, false),
        };
        if let Ok(pct) = digits.parse::<u8>()
            && pct <= 100
        {
            out.push(PeerPeripheral {
                name: name.to_owned(),
                percent: Some(pct),
                estimated,
                wired: false,
            });
        }
    }
    out
}

/// 构造广播 TXT 字段（SPEC §2）。
pub fn build_txt(ad: &Advertisement, ver: u16) -> HashMap<String, String> {
    let mut map = HashMap::from([
        (TXT_VER.to_string(), ver.to_string()),
        (TXT_ID.to_string(), ad.device_id.clone()),
        (TXT_NAME.to_string(), clip(&ad.name)),
        (TXT_MODEL.to_string(), clip(&ad.model)),
        (TXT_FORM.to_string(), ad.form.to_string()),
        (TXT_OS.to_string(), clip(&ad.os)),
        (
            TXT_BUSY.to_string(),
            if ad.busy { "1" } else { "0" }.to_string(),
        ),
    ]);
    if let Some((pct, charging)) = ad.battery {
        map.insert(TXT_BAT.to_string(), format_battery(pct, charging));
    }
    if let Some(pbat) = format_peripherals(&ad.peripherals) {
        map.insert(TXT_PBAT.to_string(), pbat);
    }
    map
}

/// 解析出的 TXT 内容（地址与端口另取）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxtFields {
    pub device_id: String,
    pub name: String,
    pub proto_ver: u16,
    pub model: Option<String>,
    pub form: Option<u8>,
    pub os: Option<String>,
    pub busy: bool,
    pub battery: Option<(u8, bool)>,
    pub peripherals: Vec<PeerPeripheral>,
}

/// 从"键→值"查询函数解析 TXT；缺 id 或版本非法返回 None，其余字段缺省容忍。
pub fn parse_txt(get: impl Fn(&str) -> Option<String>) -> Option<TxtFields> {
    let device_id = get(TXT_ID)?;
    let proto_ver = get(TXT_VER)?.parse().ok()?;
    let text = |key: &str| get(key).map(|v| clip(&v)).filter(|v| !v.is_empty());
    Some(TxtFields {
        device_id,
        name: get(TXT_NAME).map(|v| clip(&v)).unwrap_or_default(),
        proto_ver,
        model: text(TXT_MODEL),
        form: get(TXT_FORM).and_then(|v| v.parse().ok()),
        os: text(TXT_OS),
        busy: get(TXT_BUSY).as_deref() == Some("1"),
        battery: get(TXT_BAT).and_then(|v| parse_battery(&v)),
        peripherals: get(TXT_PBAT)
            .map(|v| parse_peripherals(&v))
            .unwrap_or_default(),
    })
}

fn peer_from_info(info: &ServiceInfo) -> Option<PeerInfo> {
    let txt = parse_txt(|k| info.get_property_val_str(k).map(|s| s.to_string()))?;
    let mut addrs: Vec<IpAddr> = info.get_addresses().iter().copied().collect();
    if addrs.is_empty() {
        return None;
    }
    // IPv4 优先、排序稳定，界面显示与连接选址一致。
    addrs.sort_by_key(|addr| (addr.is_ipv6(), *addr));
    Some(PeerInfo {
        device_id: txt.device_id,
        name: txt.name,
        proto_ver: txt.proto_ver,
        addrs,
        port: info.get_port(),
        model: txt.model,
        form: txt.form,
        os: txt.os,
        busy: txt.busy,
        battery: txt.battery,
        peripherals: txt.peripherals,
    })
}

/// 实例全名 `<id>._mouseshare._udp.local.` 中的 device_id。
fn device_id_of(fullname: &str) -> Option<String> {
    let suffix = format!(".{SERVICE_TYPE}");
    fullname
        .to_ascii_lowercase()
        .strip_suffix(&suffix)
        .map(str::to_owned)
        .filter(|id| !id.is_empty())
}

/// mDNS 守护：广播本机服务 + 浏览对端。
pub struct Discovery {
    daemon: ServiceDaemon,
    instance: String,
}

impl Discovery {
    pub fn new() -> Result<Self, NetError> {
        let daemon = ServiceDaemon::new().map_err(|e| NetError::Discovery(e.to_string()))?;
        Ok(Self {
            daemon,
            instance: String::new(),
        })
    }

    /// 广播本机服务（FR-101）。`device_id` 同时用作实例名以保证唯一。
    /// 再次调用会以新内容替换并重新宣告（用于更新 busy 等字段）。
    pub fn advertise(&mut self, ad: &Advertisement) -> Result<(), NetError> {
        let props = build_txt(ad, ms_proto::PROTO_VER);
        // host_name 用 device_id，地址用自动检测（传空让 mdns-sd 探测本机网卡）
        let host = format!("{}.local.", ad.device_id);
        let info = ServiceInfo::new(SERVICE_TYPE, &ad.device_id, &host, "", ad.port, props)
            .map_err(|e| NetError::Discovery(e.to_string()))?
            .enable_addr_auto();
        self.instance = format!("{}.{SERVICE_TYPE}", ad.device_id);
        self.daemon
            .register(info)
            .map_err(|e| NetError::Discovery(e.to_string()))?;
        Ok(())
    }

    /// 启动浏览，返回发现/离开事件的异步通道。后台线程把 mdns-sd 的同步事件
    /// 转发到 tokio 通道；自身广播（同 device_id）会被过滤掉。
    pub fn browse(
        &self,
        own_device_id: String,
    ) -> Result<mpsc::Receiver<DiscoveryEvent>, NetError> {
        let receiver = self
            .daemon
            .browse(SERVICE_TYPE)
            .map_err(|e| NetError::Discovery(e.to_string()))?;
        let (tx, rx) = mpsc::channel(32);
        std::thread::Builder::new()
            .name("ms-mdns-browse".into())
            .spawn(move || {
                while let Ok(event) = receiver.recv() {
                    let event = match event {
                        ServiceEvent::ServiceResolved(info) => peer_from_info(&info)
                            .filter(|peer| peer.device_id != own_device_id)
                            .map(DiscoveryEvent::Found),
                        ServiceEvent::ServiceRemoved(_, fullname) => device_id_of(&fullname)
                            .filter(|id| *id != own_device_id)
                            .map(|device_id| DiscoveryEvent::Lost { device_id }),
                        _ => None,
                    };
                    if let Some(event) = event
                        && tx.blocking_send(event).is_err()
                    {
                        break; // 接收端已关闭
                    }
                }
            })
            .map_err(NetError::Io)?;
        Ok(rx)
    }

    /// 停止广播与浏览。
    pub fn shutdown(&self) {
        if !self.instance.is_empty() {
            let _ = self.daemon.unregister(&self.instance);
        }
        let _ = self.daemon.shutdown();
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn ad() -> Advertisement {
        Advertisement {
            device_id: "dev-123".into(),
            name: "我的 Mac".into(),
            model: "MacBook Pro".into(),
            form: 1,
            os: "macos".into(),
            port: 53728,
            busy: true,
            battery: Some((86, true)),
            peripherals: vec![
                PeerPeripheral {
                    name: "MX Master 3S".into(),
                    percent: Some(82),
                    estimated: true,
                    wired: false,
                },
                PeerPeripheral {
                    name: "G316".into(),
                    percent: None,
                    estimated: false,
                    wired: true,
                },
            ],
        }
    }

    #[test]
    fn txt_构造与解析往返() {
        let txt = build_txt(&ad(), 1);
        let parsed = parse_txt(|k| txt.get(k).cloned()).unwrap();
        assert_eq!(parsed.device_id, "dev-123");
        assert_eq!(parsed.name, "我的 Mac");
        assert_eq!(parsed.proto_ver, 1);
        assert_eq!(parsed.model.as_deref(), Some("MacBook Pro"));
        assert_eq!(parsed.form, Some(1));
        assert_eq!(parsed.os.as_deref(), Some("macos"));
        assert!(parsed.busy);
        assert_eq!(parsed.battery, Some((86, true)));
        assert_eq!(parsed.peripherals.len(), 2);
        assert_eq!(parsed.peripherals[0].name, "MX Master 3S");
        assert_eq!(parsed.peripherals[0].percent, Some(82));
        assert!(parsed.peripherals[0].estimated);
        assert!(parsed.peripherals[1].wired);
    }

    #[test]
    fn 电池txt字段兼容往返与非法值容错() {
        assert_eq!(parse_battery("85"), Some((85, false)));
        assert_eq!(parse_battery("100c"), Some((100, true)));
        assert_eq!(parse_battery("0C"), Some((0, true)));
        assert_eq!(parse_battery("101"), None);
        assert_eq!(parse_battery("abc"), None);
        assert_eq!(parse_battery(""), None);
        let mut desktop = ad();
        desktop.battery = None;
        let txt = build_txt(&desktop, 1);
        assert!(!txt.contains_key(TXT_BAT));
        let parsed = parse_txt(|k| txt.get(k).cloned()).unwrap();
        assert_eq!(parsed.battery, None);
    }

    #[test]
    fn 缺id或版本非法返回none() {
        // 缺 id
        let t1 = HashMap::from([(TXT_VER.to_string(), "1".to_string())]);
        assert!(parse_txt(|k| t1.get(k).cloned()).is_none());
        // 版本非数字
        let t2 = HashMap::from([
            (TXT_ID.to_string(), "x".to_string()),
            (TXT_VER.to_string(), "abc".to_string()),
        ]);
        assert!(parse_txt(|k| t2.get(k).cloned()).is_none());
    }

    #[test]
    fn 旧版广播只有三个字段时其余按未知() {
        let t = HashMap::from([
            (TXT_ID.to_string(), "x".to_string()),
            (TXT_VER.to_string(), "2".to_string()),
        ]);
        let parsed = parse_txt(|k| t.get(k).cloned()).unwrap();
        assert_eq!(
            (
                parsed.device_id.as_str(),
                parsed.name.as_str(),
                parsed.proto_ver
            ),
            ("x", "", 2)
        );
        assert_eq!(
            (parsed.model, parsed.form, parsed.os, parsed.busy),
            (None, None, None, false)
        );
    }

    #[test]
    fn 过长或含控制字符的文本被截断清洗() {
        let mut long = ad();
        long.name = format!("A\u{0}B{}", "x".repeat(200));
        let txt = build_txt(&long, 1);
        let name = &txt[TXT_NAME];
        assert!(name.starts_with("AB"));
        assert_eq!(name.chars().count(), TXT_TEXT_MAX - 1 + 1);
    }

    #[test]
    fn 实例全名取出设备号() {
        assert_eq!(
            device_id_of("abcd1234._mouseshare._udp.local.").as_deref(),
            Some("abcd1234")
        );
        assert_eq!(device_id_of("other._http._tcp.local."), None);
    }

    #[test]
    fn 服务类型符合spec() {
        assert_eq!(SERVICE_TYPE, "_mouseshare._udp.local.");
    }
}
