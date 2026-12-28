use std::collections::HashMap;
use std::net::IpAddr;
use std::time::Duration;

use mdns_sd::{Receiver, ServiceDaemon, ServiceEvent, ServiceInfo};
use ms_proto::{PROTO_VER, PeripheralLevel};

use crate::Result;

#[cfg(test)]
mod tests;

/// 旧版软件用的服务类型，保留它才能认出局域网里还没更新的电脑。
const SERVICE: &str = "_mouseshare._udp.local.";
/// 名字、机型、系统最多几个字。
const MAX_TEXT: usize = 63;
/// 外设名字最多几个字。
const MAX_PERIPHERAL_NAME: usize = 22;
/// 最多广播几个外设，以及它们合起来的字节数。
const MAX_PERIPHERALS: usize = 5;
const MAX_PERIPHERALS_BYTES: usize = 220;

/// 要广播的本机信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Advertisement {
    pub device_id: String,
    pub name: String,
    pub model: String,
    pub form: u8,
    pub os: String,
    pub port: u16,
    pub busy: bool,
    pub battery: Option<(u8, bool)>,
    pub peripherals: Vec<PeripheralLevel>,
}

/// 发现的另一台电脑；内容由对方自己填写，不能当作信任依据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerInfo {
    pub device_id: String,
    pub name: String,
    pub proto_ver: u16,
    pub addrs: Vec<IpAddr>,
    pub port: u16,
    pub model: Option<String>,
    pub form: Option<u8>,
    pub os: Option<String>,
    pub busy: bool,
    pub battery: Option<(u8, bool)>,
    pub peripherals: Vec<PeripheralLevel>,
}

/// 局域网里的电脑出现、更新或离开。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscoveryEvent {
    /// 新发现，或内容有更新。
    Found(PeerInfo),
    /// 下线或过期。
    Lost { device_id: String },
}

/// 广播自己、寻找别人；丢弃时停止广播并告诉局域网自己走了。
pub struct Discovery {
    daemon: ServiceDaemon,
    advertised: Option<String>,
}

impl Discovery {
    /// 启动组播服务。
    pub fn new() -> Result<Self> {
        Ok(Self {
            daemon: ServiceDaemon::new()?,
            advertised: None,
        })
    }

    /// 广播本机信息；再次调用即更新内容。
    pub fn advertise(&mut self, ad: &Advertisement) -> Result<()> {
        let info = service_info(ad)?;
        self.advertised = Some(info.get_fullname().to_owned());
        Ok(self.daemon.register(info)?)
    }

    /// 开始寻找别人，不会看到自己。同时只有最后一个 `Browser` 有效。
    pub fn browse(&self, own_device_id: String) -> Result<Browser> {
        let events = self.daemon.browse(SERVICE)?;
        Ok(Browser {
            events,
            own_device_id,
            seen: HashMap::new(),
        })
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        if let Some(name) = &self.advertised {
            let _ = self.daemon.unregister(name);
        }
        // 程序可能马上退出，稍等一下让告别包发出去；组播线程万一卡住也不会一直等。
        if let Ok(stopped) = self.daemon.shutdown() {
            let _ = stopped.recv_timeout(Duration::from_millis(500));
        }
    }
}

/// 发现事件的接收端。要一直读：积压太多会卡住组播线程，连自己的广播也停；不用了就丢弃。
pub struct Browser {
    events: Receiver<ServiceEvent>,
    own_device_id: String,
    /// 报过的服务名和对应的编号：下线通知里只有服务名。
    seen: HashMap<String, String>,
}

impl Browser {
    /// 等下一个事件；`Discovery` 丢弃后返回 `None`。可以随时取消。
    pub async fn next(&mut self) -> Option<DiscoveryEvent> {
        loop {
            let event = self.events.recv_async().await.ok()?;
            if let Some(event) = translate(event, &self.own_device_id, &mut self.seen) {
                return Some(event);
            }
        }
    }
}

fn translate(
    event: ServiceEvent,
    own_device_id: &str,
    seen: &mut HashMap<String, String>,
) -> Option<DiscoveryEvent> {
    match event {
        ServiceEvent::ServiceResolved(info) => {
            let peer = parse(&info).filter(|peer| peer.device_id != own_device_id)?;
            seen.insert(info.get_fullname().to_owned(), peer.device_id.clone());
            Some(DiscoveryEvent::Found(peer))
        }
        ServiceEvent::ServiceRemoved(_, name) => seen
            .remove(&name)
            .map(|device_id| DiscoveryEvent::Lost { device_id }),
        _ => None,
    }
}

fn service_info(ad: &Advertisement) -> Result<ServiceInfo> {
    let host = format!("{}.local.", ad.device_id);
    let fields = txt(ad);
    let mut info = ServiceInfo::new(
        SERVICE,
        &ad.device_id,
        &host,
        (),
        ad.port,
        fields.as_slice(),
    )?
    .enable_addr_auto();
    // 编号来自指纹，不会重名；省掉探测，更新才能立刻发出，也不会被自己的旧广播逼着改名。
    info.set_requires_probe(false);
    Ok(info)
}

fn txt(ad: &Advertisement) -> Vec<(&'static str, String)> {
    let mut fields = vec![
        ("ver", PROTO_VER.to_string()),
        ("id", ad.device_id.clone()),
        ("name", clean(&ad.name, MAX_TEXT)),
        ("model", clean(&ad.model, MAX_TEXT)),
        ("os", clean(&ad.os, MAX_TEXT)),
        ("form", ad.form.to_string()),
        ("busy", u8::from(ad.busy).to_string()),
    ];
    if let Some((percent, charging)) = ad.battery {
        fields.push((
            "bat",
            format!("{percent}{}", if charging { "c" } else { "" }),
        ));
    }
    let mut peripherals = String::new();
    for item in ad
        .peripherals
        .iter()
        .filter_map(peripheral_text)
        .take(MAX_PERIPHERALS)
    {
        let separator = if peripherals.is_empty() { "" } else { ";" };
        if peripherals.len() + separator.len() + item.len() <= MAX_PERIPHERALS_BYTES {
            peripherals.push_str(separator);
            peripherals.push_str(&item);
        }
    }
    if !peripherals.is_empty() {
        fields.push(("pbat", peripherals));
    }
    fields
}

/// 一个外设写成 `名字=值`；没有名字或没有读数的不广播。
fn peripheral_text(level: &PeripheralLevel) -> Option<String> {
    let name = clean(&level.name.replace([';', '='], ""), MAX_PERIPHERAL_NAME);
    let value = match level.percent.filter(|percent| *percent <= 100) {
        _ if name.is_empty() => return None,
        _ if level.wired => "w".to_owned(),
        Some(percent) if level.estimated => format!("{percent}~"),
        Some(percent) => percent.to_string(),
        None => return None,
    };
    Some(format!("{name}={value}"))
}

/// 去掉控制字符和首尾空白，再按字符截断。
fn clean(text: &str, max_chars: usize) -> String {
    // 键、等号和值合起来不能超过 255 字节，最长的键是 `model`；63 个表情符号就会超。
    const MAX_BYTES: usize = 255 - "model=".len();
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    let mut kept = String::new();
    for c in text.trim().chars().take(max_chars) {
        if kept.len() + c.len_utf8() > MAX_BYTES {
            break;
        }
        kept.push(c);
    }
    kept.truncate(kept.trim_end().len());
    kept
}

/// 读一条收到的广播；缺编号、版本或 IPv4 地址的不算。
fn parse(info: &ServiceInfo) -> Option<PeerInfo> {
    let field = |key| {
        info.get_property_val_str(key)
            .filter(|value| !value.is_empty())
    };
    let text = |key| {
        field(key)
            .map(|value| clean(value, MAX_TEXT))
            .filter(|text| !text.is_empty())
    };
    // 端点只绑 IPv4，别的地址拨不通；刚发现时常常先只来一个 fe80。
    let v4 = info.get_addresses().iter().copied().filter(IpAddr::is_ipv4);
    let mut addrs: Vec<IpAddr> = v4.collect();
    addrs.sort();
    if addrs.is_empty() {
        return None;
    }
    Some(PeerInfo {
        device_id: field("id")?.to_owned(),
        name: text("name").unwrap_or_default(),
        proto_ver: field("ver")?.parse().ok()?,
        addrs,
        port: info.get_port(),
        model: text("model"),
        form: field("form").and_then(|value| value.parse().ok()),
        os: text("os"),
        busy: field("busy") == Some("1"),
        battery: field("bat").and_then(|value| marked_percent(value, 'c')),
        peripherals: field("pbat")
            .map(|list| list.split(';').filter_map(parse_peripheral).collect())
            .unwrap_or_default(),
    })
}

fn parse_peripheral(item: &str) -> Option<PeripheralLevel> {
    let (name, value) = item.split_once('=')?;
    let name = clean(name, MAX_PERIPHERAL_NAME);
    if name.is_empty() {
        return None;
    }
    if value == "w" {
        return Some(PeripheralLevel {
            name,
            percent: None,
            estimated: false,
            wired: true,
        });
    }
    let (percent, estimated) = marked_percent(value, '~')?;
    Some(PeripheralLevel {
        name,
        percent: Some(percent),
        estimated,
        wired: false,
    })
}

/// 读 `85` 或带记号的 `85c`：电量，以及有没有记号。
fn marked_percent(value: &str, mark: char) -> Option<(u8, bool)> {
    let digits = value.strip_suffix(mark);
    let percent = digits
        .unwrap_or(value)
        .parse()
        .ok()
        .filter(|percent| *percent <= 100)?;
    Some((percent, digits.is_some()))
}
