#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use ms_net::{Advertisement, Browser, Discovery, DiscoveryEvent, PeerInfo};
use tokio::time::timeout;

async fn next(browser: &mut Browser) -> DiscoveryEvent {
    timeout(Duration::from_secs(15), browser.next())
        .await
        .expect("十五秒内没有收到组播")
        .unwrap()
}

/// 局域网里可能真有别的电脑，只看 `id` 这一台。
async fn found(browser: &mut Browser, id: &str, ready: impl Fn(&PeerInfo) -> bool) -> PeerInfo {
    loop {
        match next(browser).await {
            DiscoveryEvent::Found(peer) if peer.device_id == id && ready(&peer) => return peer,
            _ => {}
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "需要真实的局域网组播，本机手动跑"]
async fn 两台电脑互相发现_更新_离开() {
    let unique = std::process::id();
    let ids = [
        format!("{unique:032x}"),
        format!("{:032x}", u64::from(unique) + (1 << 40)),
    ];
    let ad = |id: &String, name: &str| Advertisement {
        device_id: id.clone(),
        name: name.into(),
        model: "测试机".into(),
        form: 1,
        os: "macOS".into(),
        port: 47000,
        busy: false,
        battery: Some((85, true)),
        peripherals: vec![],
    };
    let (mut a, mut b) = (Discovery::new().unwrap(), Discovery::new().unwrap());
    let mut seen_by_a = a.browse(ids[0].clone()).unwrap();
    let mut seen_by_b = b.browse(ids[1].clone()).unwrap();
    a.advertise(&ad(&ids[0], "甲")).unwrap();
    b.advertise(&ad(&ids[1], "乙")).unwrap();

    let peer = found(&mut seen_by_a, &ids[1], |_| true).await;
    println!("甲看到：{peer:?}");
    assert_eq!(
        (peer.name.as_str(), peer.port, peer.busy),
        ("乙", 47000, false)
    );
    assert_eq!((peer.battery, peer.form), (Some((85, true)), Some(1)));
    // 每块网卡各报一次，第一条里往往只有连不了的 fe80 地址，IPv4 紧接着才到。
    let peer = found(&mut seen_by_a, &ids[1], |peer| peer.addrs[0].is_ipv4()).await;
    println!("地址到齐后：{:?}", peer.addrs);
    let peer = found(&mut seen_by_b, &ids[0], |_| true).await;
    assert_eq!(peer.name, "甲");
    // 和上层一样一直读：事件积压超过十条，乙的组播线程就会卡住，后面的更新发不出去。
    tokio::spawn(async move { while seen_by_b.next().await.is_some() {} });

    // 等缓存里的旧记录满一秒，更新才会按组播规则替换它。
    let drain = async { while seen_by_a.next().await.is_some() {} };
    let _ = timeout(Duration::from_millis(1500), drain).await;
    b.advertise(&Advertisement {
        busy: true,
        ..ad(&ids[1], "乙")
    })
    .unwrap();
    found(&mut seen_by_a, &ids[1], |peer| peer.busy).await;

    let start = std::time::Instant::now();
    drop(b);
    println!("丢弃用时 {:?}", start.elapsed());
    loop {
        match next(&mut seen_by_a).await {
            DiscoveryEvent::Lost { device_id } if device_id == ids[1] => break,
            DiscoveryEvent::Found(peer) => assert_ne!(peer.device_id, ids[0], "不该看到自己"),
            _ => {}
        }
    }
    println!("离开后 {:?} 收到通知", start.elapsed());
}
