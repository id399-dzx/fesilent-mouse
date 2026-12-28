#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use ms_net::{Backoff, Heartbeat, TrustStore, discovery_id};

#[test]
fn 信任文件的格式不变() {
    let mut store = TrustStore::default();
    assert!(store.is_empty());
    assert_eq!(
        serde_json::to_string(&store).unwrap(),
        r#"{"fingerprints":[]}"#
    );
    for byte in [2, 1, 0xab, 2] {
        store.trust(&[byte; 32]);
    }
    let expected = format!(
        r#"{{"fingerprints":["{}","{}","{}"]}}"#,
        "01".repeat(32),
        "02".repeat(32),
        "ab".repeat(32)
    );
    assert_eq!(
        serde_json::to_string(&store).unwrap(),
        expected,
        "按字母顺序、不重复"
    );
    let back: TrustStore = serde_json::from_str(&expected).unwrap();
    assert!(
        back.is_trusted(&[1; 32]) && back.is_trusted(&[0xab; 32]) && !back.is_trusted(&[3; 32])
    );
    assert!(!back.is_empty());
}

#[test]
fn 损坏的信任文件由解析报错() {
    for text in [
        "",
        "{",
        "[]",
        "{}",
        r#"{"fingerprints":1}"#,
        r#"{"fingerprints":[1]}"#,
    ] {
        assert!(serde_json::from_str::<TrustStore>(text).is_err(), "{text}");
    }
}

#[test]
fn 撤销信任() {
    let mut store = TrustStore::default();
    store.trust(&[1; 32]);
    assert!(!store.revoke(&[2; 32]));
    assert!(store.revoke(&[1; 32]));
    assert!(!store.revoke(&[1; 32]), "已经没有了");
    assert!(store.is_empty() && !store.is_trusted(&[1; 32]));
}

#[test]
fn 按广播编号查找要求编号完整() {
    let mut store = TrustStore::default();
    store.trust(&[0xab; 32]);
    let id = discovery_id(&[0xab; 32]);
    assert_eq!(id.len(), 32);
    assert!(store.contains_discovery_id(&id));
    assert!(!store.contains_discovery_id(&id[..31]));
    assert!(!store.contains_discovery_id(&format!("{id}a")));
    assert!(!store.contains_discovery_id(""));
    assert!(!store.contains_discovery_id(&"cd".repeat(16)));
}

#[test]
fn 重试间隔逐次加长到十秒封顶() {
    let mut backoff = Backoff::default();
    let expected = [0.5, 1.0, 2.0, 4.0, 8.0, 10.0, 10.0].map(Duration::from_secs_f64);
    assert_eq!(expected.map(|_| backoff.next_delay()), expected);
    for _ in 0..100 {
        assert_eq!(backoff.next_delay(), Duration::from_secs(10));
    }
    backoff.reset();
    assert_eq!(expected.map(|_| backoff.next_delay()), expected);
}

#[test]
fn 连续三个心跳没有回音才算断线() {
    let mut heartbeat = Heartbeat::default();
    assert_eq!(
        [(); 5].map(|()| heartbeat.tick()),
        [false, false, false, true, true]
    );
    assert_eq!(heartbeat.outstanding(), 3);
    heartbeat.alive();
    assert_eq!(heartbeat.outstanding(), 0);
    assert_eq!([(); 2].map(|()| heartbeat.tick()), [false, false]);
    assert_eq!(heartbeat.outstanding(), 2);
    heartbeat.alive();
    assert_eq!(
        [(); 4].map(|()| heartbeat.tick()),
        [false, false, false, true]
    );
}
