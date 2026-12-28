#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use ms_net::{Endpoint, FilesEndpoint, Identity, NetError, discovery_id};
use ms_proto::{ClipboardData, DeviceName, MouseMove, Msg, Ping};
use sha2::{Digest, Sha256};
use tokio::net::UdpSocket;

#[test]
fn 身份能存盘再读回() {
    let id = Identity::generate().unwrap();
    let back = Identity::from_der(id.cert_der().to_vec(), id.key_der().to_vec());
    assert_eq!(back.fingerprint(), id.fingerprint());
    assert_eq!(
        id.fingerprint().as_slice(),
        Sha256::digest(id.cert_der()).as_slice()
    );
    assert_ne!(
        Identity::generate().unwrap().fingerprint(),
        id.fingerprint()
    );
}

#[test]
fn 广播编号是指纹前半段的小写十六进制() {
    let mut fingerprint = [0xff; 32];
    fingerprint[..4].copy_from_slice(&[0, 1, 0xab, 0x10]);
    assert_eq!(
        discovery_id(&fingerprint),
        "0001ab10ffffffffffffffffffffffff"
    );
}

#[tokio::test]
async fn 坏的或不配套的身份在建立端点时报错() {
    let (a, b) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    for bad in [
        Identity::from_der(vec![1, 2, 3], a.key_der().to_vec()),
        Identity::from_der(a.cert_der().to_vec(), vec![1, 2, 3]),
        Identity::from_der(a.cert_der().to_vec(), b.key_der().to_vec()),
        Identity::from_der(vec![], vec![]),
    ] {
        assert!(matches!(
            Endpoint::new(loopback(), &bad),
            Err(NetError::Identity(_))
        ));
        assert!(matches!(
            FilesEndpoint::new(loopback(), &bad),
            Err(NetError::Identity(_))
        ));
    }
}

#[tokio::test]
async fn 双方看到的对方指纹和地址正确() {
    let p = pair().await;
    assert_eq!(p.accepted.peer_fingerprint(), p.dialer_id.fingerprint());
    assert_eq!(p.dialed.peer_fingerprint(), p.listener_id.fingerprint());
    assert_eq!(p.dialed.remote_addr(), p.listener.local_addr().unwrap());
    assert!(p.accepted.remote_addr().ip().is_loopback());
}

#[tokio::test]
async fn 两端配对码相同而且每次连接都变() {
    let mut codes = Vec::new();
    for _ in 0..3 {
        let p = pair().await;
        let code = p
            .accepted
            .pairing_code(&p.listener_id.fingerprint())
            .unwrap();
        assert_eq!(
            p.dialed.pairing_code(&p.dialer_id.fingerprint()).unwrap(),
            code
        );
        assert!(
            code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()),
            "{code}"
        );
        // 有人冒充时，两边算进去的指纹不同，数字也就不同。
        assert_ne!(p.dialed.pairing_code(&[0; 32]).unwrap(), code);
        codes.push(code);
    }
    codes.dedup();
    assert!(codes.len() > 1, "三次连接的配对码不该全一样");
}

#[tokio::test]
async fn 文件连接和键鼠连接两端都分得清() {
    let p = pair().await;
    assert!(!p.accepted.is_file_link() && !p.dialed.is_file_link());
    let (_listener, accepted, dialed) = file_link().await;
    assert!(accepted.is_file_link() && dialed.is_file_link());
}

#[tokio::test]
async fn 文件连接不收数据报() {
    let (_listener, accepted, dialed) = file_link().await;
    let msg = Ping { seq: 1, t0: 1 }.into();
    assert!(accepted.send_datagram(&msg).is_err());
    assert!(dialed.send_datagram(&msg).is_err());
}

#[tokio::test]
async fn 数据报双向收发() {
    let p = pair().await;
    for (from, to) in [(&p.accepted, &p.dialed), (&p.dialed, &p.accepted)] {
        let msg = Msg::from(MouseMove {
            seq: 7,
            x: 1.5,
            y: -2.5,
            sent_us: 9,
        });
        from.send_datagram(&msg).unwrap();
        assert_eq!(soon(to.recv_datagram()).await.unwrap(), msg);
    }
}

#[tokio::test]
async fn 太大的数据报报错() {
    let p = pair().await;
    let msg = ClipboardData {
        mime: String::new(),
        total: 0,
        chunk: vec![0; 4000],
    };
    assert!(matches!(
        p.dialed.send_datagram(&msg.into()),
        Err(NetError::Datagram(_))
    ));
}

#[tokio::test]
async fn 网络过得去时包会自动变大() {
    let p = pair().await;
    // 一开始按 1200 字节发，装不下这条；探测到更大的包也能到以后就装得下。
    let msg = Msg::from(ClipboardData {
        mime: String::new(),
        total: 0,
        chunk: vec![0; 1300],
    });
    assert!(p.dialed.send_datagram(&msg).is_err());
    soon(async {
        while p.dialed.send_datagram(&msg).is_err() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert_eq!(soon(p.accepted.recv_datagram()).await.unwrap(), msg);
}

#[tokio::test]
async fn 网络堵住时丢掉最旧的光标位置() {
    let p = pair().await;
    // 单线程运行时里不让出，包就全堵在发送缓冲里。
    for seq in 0..5000 {
        p.dialed
            .send_datagram(
                &MouseMove {
                    seq,
                    x: 0.0,
                    y: 0.0,
                    sent_us: 0,
                }
                .into(),
            )
            .unwrap();
    }
    let mut received = Vec::new();
    while received.last() != Some(&4999) {
        match soon(p.accepted.recv_datagram()).await.unwrap() {
            Msg::MouseMove(m) => received.push(m.seq),
            other => panic!("{other:?}"),
        }
    }
    assert!(received.len() < 400, "4 KiB 放不下 {} 个", received.len());
}

#[tokio::test]
async fn 往返时间和收发包数有读数() {
    let p = pair().await;
    p.dialed
        .send_datagram(&Ping { seq: 1, t0: 1 }.into())
        .unwrap();
    soon(p.accepted.recv_datagram()).await.unwrap();
    assert!(p.dialed.rtt() > Duration::ZERO);
    assert_eq!(u128::from(p.dialed.rtt_ms()), p.dialed.rtt().as_millis());
    let (sent, lost) = p.dialed.path_counters();
    assert!(sent > 0 && lost <= sent);
}

#[tokio::test]
async fn 一端关闭后另一端得知() {
    let p = pair().await;
    assert!(!p.accepted.is_closed() && !p.dialed.is_closed());
    p.dialed.clone().close();
    assert!(p.dialed.is_closed(), "克隆的是同一个连接");
    soon(p.dialed.wait_closed()).await;
    soon(p.accepted.wait_closed()).await;
    assert!(p.accepted.is_closed());
    assert!(p.accepted.recv_datagram().await.is_err());
    assert!(p.accepted.accept_msg_stream().await.is_err());
    assert!(p.accepted.open_msg_stream().await.is_err());
}

#[tokio::test]
async fn 端点关闭后不再接受连接() {
    let p = pair().await;
    let accepting = tokio::spawn({
        let listener = p.listener.clone();
        async move { listener.accept().await.is_none() }
    });
    tokio::task::yield_now().await;
    soon(p.listener.close()).await;
    assert!(
        soon(accepting).await.unwrap(),
        "正在等的 accept 也要返回 None"
    );
    assert!(soon(p.listener.accept()).await.is_none());
    soon(p.dialed.wait_closed()).await;
}

#[tokio::test]
async fn 协议版本不同时两端都知道() {
    let ours = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let files = FilesEndpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let id = Identity::generate().unwrap();

    // 对方拨进来，协议标识我们不认识。
    let old = raw_client("fesilent-mouse/1", Some(credentials(&id, &id)));
    let dialing = old.connect(ours.local_addr().unwrap(), "test").unwrap();
    let (accepted, _) = soon(async { tokio::join!(ours.accept(), dialing) }).await;
    let error = accepted.unwrap().unwrap_err();
    assert!(matches!(error, NetError::VersionMismatch), "{error:?}");
    assert_eq!(
        error.to_string(),
        "两台电脑上的软件版本不同，请都更新到最新版"
    );

    // 我们拨出去，对方不认识。
    let old = raw_server("fesilent-mouse/1", credentials(&id, &id));
    let addr = old.local_addr().unwrap();
    let answering = tokio::spawn(async move {
        while let Some(incoming) = old.accept().await {
            let _ = incoming.await;
        }
    });
    assert!(matches!(
        soon(ours.connect(addr)).await,
        Err(NetError::VersionMismatch)
    ));
    assert!(matches!(
        soon(files.connect(addr)).await,
        Err(NetError::VersionMismatch)
    ));
    answering.abort();
}

#[tokio::test]
async fn 拿别人的证书配自己的私钥连不上() {
    let ours = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let (victim, thief) = (Identity::generate().unwrap(), Identity::generate().unwrap());

    let client = raw_client(INPUT, Some(credentials(&victim, &thief)));
    let dialing = client.connect(ours.local_addr().unwrap(), "test").unwrap();
    let (accepted, _) = soon(async { tokio::join!(ours.accept(), dialing) }).await;
    assert!(matches!(accepted, Some(Err(NetError::Connection(_)))));

    let server = raw_server(INPUT, credentials(&victim, &thief));
    let addr = server.local_addr().unwrap();
    let answering = tokio::spawn(async move { server.accept().await.unwrap().await.is_ok() });
    assert!(matches!(
        soon(ours.connect(addr)).await,
        Err(NetError::Connection(_))
    ));
    answering.abort();
}

#[tokio::test]
async fn 不带证书的客户端连不上() {
    let ours = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    for alpn in [INPUT, FILES] {
        let client = raw_client(alpn, None);
        let dialing = client.connect(ours.local_addr().unwrap(), "test").unwrap();
        let (accepted, _) = soon(async { tokio::join!(ours.accept(), dialing) }).await;
        assert!(matches!(accepted, Some(Err(NetError::Connection(_)))));
    }
}

/// 在两端之间转发 UDP 包并记下全部内容；`blocked` 为真时把包丢掉。
struct Relay {
    addr: SocketAddr,
    seen: Arc<Mutex<Vec<u8>>>,
    blocked: Arc<AtomicBool>,
}

async fn relay(target: SocketAddr, forward_limit: usize) -> Relay {
    let socket = UdpSocket::bind(loopback()).await.unwrap();
    let relay = Relay {
        addr: socket.local_addr().unwrap(),
        seen: Arc::default(),
        blocked: Arc::default(),
    };
    let (seen, blocked) = (relay.seen.clone(), relay.blocked.clone());
    tokio::spawn(async move {
        let mut buf = vec![0; 65536];
        let mut dialer = None;
        for _ in 0..forward_limit {
            let Ok((len, from)) = socket.recv_from(&mut buf).await else {
                return;
            };
            seen.lock().unwrap().extend(&buf[..len]);
            if blocked.load(Ordering::SeqCst) {
                continue;
            }
            let to = if from == target {
                dialer.unwrap()
            } else {
                target
            };
            if from != target {
                dialer = Some(from);
            }
            socket.send_to(&buf[..len], to).await.unwrap();
        }
        std::future::pending::<()>().await;
    });
    relay
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[tokio::test]
async fn 网络上看不到消息原文() {
    let listener = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let dialer = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let relay = relay(listener.local_addr().unwrap(), usize::MAX).await;
    let (accepted, dialed) =
        soon(async { tokio::join!(listener.accept(), dialer.connect(relay.addr)) }).await;
    let (accepted, dialed) = (accepted.unwrap().unwrap(), dialed.unwrap());

    let secret = "PLAINTEXT-MARKER-这段文字不该出现在网络上";
    let msg = Msg::from(DeviceName {
        name: secret.into(),
        yours: false,
    });
    dialed.send_datagram(&msg).unwrap();
    assert_eq!(soon(accepted.recv_datagram()).await.unwrap(), msg);
    stream(&dialed, &accepted, &msg).await;
    stream(&accepted, &dialed, &msg).await;

    let seen = relay.seen.lock().unwrap();
    assert!(seen.len() > 3 * secret.len(), "确实经过了转发");
    assert!(!contains(&seen, b"PLAINTEXT-MARKER"));
    assert!(!contains(&seen, "这段文字".as_bytes()));
}

#[tokio::test]
async fn 对方消失八秒后断开() {
    let listener = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let dialer = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let relay = relay(listener.local_addr().unwrap(), usize::MAX).await;
    let (accepted, dialed) =
        soon(async { tokio::join!(listener.accept(), dialer.connect(relay.addr)) }).await;
    let (accepted, dialed) = (accepted.unwrap().unwrap(), dialed.unwrap());
    relay.blocked.store(true, Ordering::SeqCst);

    // 之后不再有任何往来，时间可以快进。
    tokio::time::pause();
    let start = tokio::time::Instant::now();
    dialed.wait_closed().await;
    accepted.wait_closed().await;
    let waited = start.elapsed().as_secs_f32();
    assert!((7.0..12.0).contains(&waited), "{waited} 秒");
}

#[tokio::test]
async fn 空闲时靠保活维持连接() {
    let p = pair().await;
    tokio::time::pause();
    for _ in 0..30 {
        tokio::time::advance(Duration::from_secs(1)).await;
        for _ in 0..5 {
            // 时间是假的，包是真的：留一点真实时间让它们到达。
            std::thread::sleep(Duration::from_millis(1));
            tokio::task::yield_now().await;
        }
    }
    assert!(!p.accepted.is_closed() && !p.dialed.is_closed());
}

#[tokio::test]
async fn 垃圾数据包不影响端点() {
    let listener = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let addr = listener.local_addr().unwrap();
    let noise = UdpSocket::bind(loopback()).await.unwrap();
    for len in [0, 1, 20, 1200, 1472, 1473, 5000, 9000] {
        for fill in [0x00, 0x40, 0xc0, 0xff] {
            noise.send_to(&vec![fill; len], addr).await.unwrap();
        }
    }
    let dialer = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let (accepted, dialed) =
        soon(async { tokio::join!(listener.accept(), dialer.connect(addr)) }).await;
    assert!(accepted.unwrap().is_ok() && dialed.is_ok());
}

#[tokio::test]
async fn 握手到一半的人不耽误别人连接() {
    let listener = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let addr = listener.local_addr().unwrap();
    let dialer = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let stuck = relay(addr, 1).await;
    let _stuck = tokio::spawn({
        let dialer = dialer.clone();
        async move { dialer.connect(stuck.addr).await.is_ok() }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let connected = async { tokio::join!(listener.accept(), dialer.connect(addr)) };
    let (accepted, dialed) = tokio::time::timeout(Duration::from_secs(4), connected)
        .await
        .expect("被卡住的握手挡住了");
    assert!(accepted.unwrap().is_ok() && dialed.is_ok());
}

#[tokio::test]
async fn 接受连接可以随时取消() {
    let listener = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let addr = listener.local_addr().unwrap();
    let dialer = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let dialing = tokio::spawn(async move { dialer.connect(addr).await });
    let accepted = soon(async {
        loop {
            tokio::select! {
                biased;
                accepted = listener.accept() => break accepted,
                () = tokio::task::yield_now() => {}
            }
        }
    })
    .await;
    assert!(accepted.unwrap().is_ok());
    assert!(soon(dialing).await.unwrap().is_ok());
}

#[tokio::test]
async fn 连不通的地址最终报错() {
    let dialer = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let silent = UdpSocket::bind(loopback()).await.unwrap();
    tokio::time::pause();
    let result = dialer.connect(silent.local_addr().unwrap()).await;
    assert!(matches!(result, Err(NetError::Connection(_))));
    assert!(matches!(
        dialer.connect(([127, 0, 0, 1], 0).into()).await,
        Err(NetError::Connect(_))
    ));
}

#[test]
fn 错误能跨线程传递() {
    fn sendable<T: Send + Sync + 'static>() {}
    sendable::<NetError>();
    sendable::<ms_net::Conn>();
    sendable::<ms_net::Browser>();
}
