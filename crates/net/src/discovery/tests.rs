#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;

const ID: &str = "0123456789abcdef0123456789abcdef";

fn ad() -> Advertisement {
    Advertisement {
        device_id: ID.into(),
        name: "书房的电脑".into(),
        model: "MacBook Air".into(),
        form: 1,
        os: "macOS".into(),
        port: 47000,
        busy: false,
        battery: Some((85, true)),
        peripherals: vec![level("鼠标", Some(82)), level("键盘", Some(60))],
    }
}

fn level(name: &str, percent: Option<u8>) -> PeripheralLevel {
    PeripheralLevel {
        name: name.into(),
        percent,
        estimated: false,
        wired: false,
    }
}

fn value(ad: &Advertisement, key: &str) -> Option<String> {
    txt(ad).into_iter().find(|(k, _)| *k == key).map(|(_, v)| v)
}

/// 用给定的字段拼一条收到的广播。
fn received(fields: &[(&str, &str)], addrs: &str) -> Option<PeerInfo> {
    parse(&ServiceInfo::new(SERVICE, "实例", "host.local.", addrs, 47000, fields).unwrap())
}

fn with(key: &str, value: &str) -> PeerInfo {
    received(&[("id", ID), ("ver", "2"), (key, value)], "10.0.0.1").unwrap()
}

#[test]
fn 广播字段逐项写出() {
    let mut ad = ad();
    let fields = txt(&ad);
    let expected = [
        ("ver", "2"),
        ("id", ID),
        ("name", "书房的电脑"),
        ("model", "MacBook Air"),
        ("os", "macOS"),
        ("form", "1"),
        ("busy", "0"),
        ("bat", "85c"),
        ("pbat", "鼠标=82;键盘=60"),
    ];
    assert_eq!(fields, expected.map(|(k, v)| (k, v.to_owned())));

    ad.busy = true;
    ad.battery = Some((7, false));
    ad.peripherals.clear();
    assert_eq!(value(&ad, "busy").unwrap(), "1");
    assert_eq!(value(&ad, "bat").unwrap(), "7");
    assert_eq!(value(&ad, "pbat"), None);
    ad.battery = None;
    assert_eq!(value(&ad, "bat"), None);
}

#[test]
fn 广播出去再读回来一致() {
    let ad = ad();
    let mut info = service_info(&ad).unwrap();
    assert!(info.is_addr_auto());
    assert_eq!(parse(&info), None, "没有地址的先不报");
    info = ServiceInfo::new(
        SERVICE,
        ID,
        info.get_hostname(),
        "10.0.0.1",
        47000,
        txt(&ad).as_slice(),
    )
    .unwrap();
    let peer = parse(&info).unwrap();
    let expected = PeerInfo {
        device_id: ad.device_id,
        name: ad.name,
        proto_ver: PROTO_VER,
        addrs: vec!["10.0.0.1".parse().unwrap()],
        port: ad.port,
        model: Some(ad.model),
        form: Some(ad.form),
        os: Some(ad.os),
        busy: ad.busy,
        battery: ad.battery,
        peripherals: ad.peripherals,
    };
    assert_eq!(peer, expected);
}

#[test]
fn 文字去掉控制字符并截到六十三个字() {
    let mut ad = ad();
    ad.name = "  书\u{7}房\n\t".into();
    assert_eq!(value(&ad, "name").unwrap(), "书房");
    ad.name = "汉".repeat(100);
    assert_eq!(value(&ad, "name").unwrap(), "汉".repeat(63));
    ad.name = format!("{} 尾巴", "汉".repeat(62));
    assert_eq!(
        value(&ad, "name").unwrap(),
        "汉".repeat(62),
        "截断后末尾也不留空白"
    );
}

#[test]
fn 每个字段都不超过二百五十五字节() {
    let mut ad = ad();
    let emoji = "😀".repeat(100);
    (ad.name, ad.model, ad.os) = (emoji.clone(), emoji.clone(), emoji.clone());
    ad.peripherals = vec![level(&emoji, Some(100)); 12];
    for (key, value) in txt(&ad) {
        // 键、等号和值合起来占一个 TXT 字符串，超过 255 字节会被截成乱码。
        assert!(
            key.len() + 1 + value.len() <= 255,
            "{key} 有 {} 字节",
            value.len()
        );
    }
    assert!(
        value(&ad, "name").unwrap().chars().count() >= 60,
        "能放下的都要留着"
    );
}

#[test]
fn 外设电量的写法() {
    let mut ad = ad();
    let item = |name: &str, percent, estimated, wired| PeripheralLevel {
        name: name.into(),
        percent,
        estimated,
        wired,
    };
    ad.peripherals = vec![
        item("准确", Some(82), false, false),
        item("估算", Some(82), true, false),
        item("有线", None, false, true),
        item("没有读数", None, false, false),
        item(" ;=\n", Some(1), false, false),
        item("读数不对", Some(101), false, false),
        item("a;b=c", Some(0), false, false),
    ];
    assert_eq!(value(&ad, "pbat").unwrap(), "准确=82;估算=82~;有线=w;abc=0");
}

#[test]
fn 外设太多或名字太长时整个略去() {
    let mut ad = ad();
    ad.peripherals = (0..12).map(|i| level(&format!("p{i}"), Some(i))).collect();
    assert_eq!(
        value(&ad, "pbat").unwrap(),
        "p0=0;p1=1;p2=2;p3=3;p4=4",
        "最多 5 个"
    );

    let long = "😀".repeat(30);
    ad.peripherals = vec![
        level(&long, Some(1)),
        level(&long, Some(2)),
        level(&long, Some(3)),
        level("短", Some(4)),
    ];
    let kept = "😀".repeat(22);
    assert_eq!(
        value(&ad, "pbat").unwrap(),
        format!("{kept}=1;{kept}=2;短=4"),
        "总长不超过 220 字节"
    );
}

#[test]
fn 缺编号或版本的广播忽略() {
    assert!(received(&[("id", ID), ("ver", "2")], "10.0.0.1").is_some());
    for fields in [
        &[("ver", "2")][..],
        &[("id", ""), ("ver", "2")],
        &[("id", ID)],
        &[("id", ID), ("ver", "")],
        &[("id", ID), ("ver", "二")],
        &[("id", ID), ("ver", "-1")],
        &[("id", ID), ("ver", "65536")],
    ] {
        assert_eq!(received(fields, "10.0.0.1"), None, "{fields:?}");
    }
}

#[test]
fn 其他字段缺失或写坏了不影响发现() {
    let bare = received(&[("id", ID), ("ver", "1")], "10.0.0.1").unwrap();
    let expected = PeerInfo {
        device_id: ID.into(),
        name: String::new(),
        proto_ver: 1,
        addrs: vec!["10.0.0.1".parse().unwrap()],
        port: 47000,
        model: None,
        form: None,
        os: None,
        busy: false,
        battery: None,
        peripherals: vec![],
    };
    assert_eq!(bare, expected);
    for (key, bad) in [
        ("model", ""),
        ("os", " \n"),
        ("form", "笔记本"),
        ("form", "256"),
        ("busy", "yes"),
        ("bat", "c"),
        ("bat", "101"),
        ("bat", "8 5"),
        ("bat", "85cc"),
        ("pbat", ""),
        ("pbat", ";;=;=5;名字;名字=;名字=101;名字=~;名字=5x"),
        ("其他", "以后加的字段"),
    ] {
        let fields = if key.is_ascii() {
            vec![(key, bad)]
        } else {
            vec![("later", bad)]
        };
        let fields = [vec![("id", ID), ("ver", "1")], fields].concat();
        assert_eq!(
            received(&fields, "10.0.0.1").unwrap(),
            expected,
            "{key}={bad}"
        );
    }
}

#[test]
fn 读取电量和外设() {
    assert_eq!(with("bat", "85").battery, Some((85, false)));
    assert_eq!(with("bat", "100c").battery, Some((100, true)));
    assert!(with("busy", "1").busy);
    let peer = with("pbat", "鼠标=82;坏的;键盘=60~;耳机=w");
    let expected = [
        level("鼠标", Some(82)),
        PeripheralLevel {
            estimated: true,
            ..level("键盘", Some(60))
        },
        PeripheralLevel {
            wired: true,
            ..level("耳机", None)
        },
    ];
    assert_eq!(peer.peripherals, expected);
}

#[test]
fn 收到的文字也要清理() {
    assert_eq!(with("name", "\u{1b}[31m红\n").name, "[31m红");
    assert_eq!(with("name", &"长".repeat(80)).name.chars().count(), 63);
}

#[test]
fn 只要连得上的地址且顺序固定() {
    let fields = [("id", ID), ("ver", "2")];
    let peer = received(&fields, "fe80::1,10.0.0.9,2001:db8::1,10.0.0.10").unwrap();
    let addrs: Vec<String> = peer.addrs.iter().map(ToString::to_string).collect();
    assert_eq!(addrs, ["10.0.0.9", "10.0.0.10"]);
    assert_eq!(received(&fields, "fe80::1"), None);
    assert_eq!(received(&fields, ""), None, "没有地址的先不报");
}

#[test]
fn 只报别人的出现和消失() {
    let peer = |instance: &str, id: &str| {
        let fields = [("id", id), ("ver", "2")];
        let info = ServiceInfo::new(SERVICE, instance, "h.local.", "10.0.0.1", 1, &fields[..]);
        ServiceEvent::ServiceResolved(info.unwrap())
    };
    let removed = |instance: &str| {
        ServiceEvent::ServiceRemoved(SERVICE.into(), format!("{instance}.{SERVICE}"))
    };
    let mut seen = HashMap::new();
    let mut handle = |event| translate(event, "self", &mut seen);
    assert_eq!(handle(ServiceEvent::SearchStarted(SERVICE.into())), None);
    assert_eq!(handle(peer("self", "self")), None);
    assert_eq!(handle(removed("self")), None);
    assert_eq!(handle(removed("没见过的")), None);
    assert!(
        matches!(handle(peer("实例名", "other")), Some(DiscoveryEvent::Found(p)) if p.device_id == "other")
    );
    let lost = Some(DiscoveryEvent::Lost {
        device_id: "other".into(),
    });
    assert_eq!(handle(removed("实例名")), lost);
    assert_eq!(handle(removed("实例名")), None, "只报一次");
}
