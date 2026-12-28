//! 文件走哪条连接。

use std::fs;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use tokio::net::UdpSocket;

use super::*;

/// 收下对端拨来的文件连接。
async fn accept_link(machine: &Machine) -> Conn {
    let conn = soon(machine.listener.accept()).await.unwrap().unwrap();
    assert!(conn.is_file_link());
    conn
}

/// 这条连接上来的下一个文件叫什么；顺便收完它。
async fn next_file(conn: &Conn) -> String {
    let mut stream = soon(conn.accept_msg_stream()).await.unwrap();
    let Some(Msg::FileOffer(offer)) = soon(stream.recv()).await.unwrap() else {
        panic!("不是文件");
    };
    while soon(stream.recv()).await.unwrap().is_some() {}
    offer.name
}

#[tokio::test]
async fn 文件走文件连接并且一直用着断了再重拨() {
    static READY: AtomicU32 = AtomicU32::new(0);
    let mut p = connected("走文件连接").await;
    let mut setup = p.a.setup();
    setup.link_ready = |_, conn| {
        assert!(conn.is_file_link());
        READY.fetch_add(1, Ordering::Relaxed);
    };
    p.a.start_with(setup);
    assert_eq!(READY.load(Ordering::Relaxed), 0, "没有文件要发就不拨");

    p.a.share().send(vec![p.dir.file("一.txt", b"1")]);
    let link = accept_link(&p.b).await;
    assert_eq!(next_file(&link).await, "一.txt");
    p.a.share().send(vec![p.dir.file("二.txt", b"2")]);
    assert_eq!(next_file(&link).await, "二.txt", "接着用同一条");
    p.a.settled(2).await;
    assert_eq!(READY.load(Ordering::Relaxed), 1);

    link.close();
    a_while().await;
    p.a.share().send(vec![p.dir.file("三.txt", b"3")]);
    let link = accept_link(&p.b).await;
    assert_eq!(next_file(&link).await, "三.txt");
    assert_eq!(READY.load(Ordering::Relaxed), 2);

    p.a.stop();
    soon(link.wait_closed()).await;
    assert!(!p.b.main.is_closed(), "主连接归上层管");
}

#[tokio::test]
async fn 没有文件端点就走主连接() {
    let mut p = connected("没有文件端点").await;
    let mut setup = p.a.setup();
    setup.files = None;
    p.a.start_with(setup);
    p.a.share().send(vec![p.dir.file("一.txt", b"1")]);
    assert_eq!(next_file(&p.b.main).await, "一.txt");
}

#[tokio::test]
async fn 拨不通时改走主连接而且只等一次() {
    // 对端没人接受新连接，握手完不成。
    let mut p = connected("拨不通").await;
    p.a.start();
    let paths = (0..6).map(|n| p.dir.file(&format!("{n}.txt"), b"x"));
    let start = Instant::now();
    p.a.share().send(paths.collect());
    let mut names = Vec::new();
    for _ in 0..6 {
        names.push(next_file(&p.b.main).await);
    }
    names.sort();
    assert_eq!(names, [0, 1, 2, 3, 4, 5].map(|n| format!("{n}.txt")));
    let waited = start.elapsed();
    assert!(waited >= Duration::from_secs(3), "{waited:?}");
    assert!(waited < Duration::from_secs(5), "{waited:?}");
}

/// 夹在中间的一台机器：第一个来源（主连接）的包转给 `real`，其他来源的都转给 `fake`；
/// `held` 为真时先压着不转。返回对外的地址。
async fn middleman(real: SocketAddr, fake: SocketAddr, held: Arc<AtomicBool>) -> SocketAddr {
    let front = UdpSocket::bind(loopback()).await.unwrap();
    let address = front.local_addr().unwrap();
    tokio::spawn(async move {
        let front = Arc::new(front);
        let mut routes: Vec<(SocketAddr, Arc<UdpSocket>)> = Vec::new();
        let mut buf = vec![0; 65536];
        loop {
            let (len, from) = front.recv_from(&mut buf).await.unwrap();
            let known = routes.iter().find(|(client, _)| *client == from);
            let back = match known {
                Some((_, back)) => back.clone(),
                None => {
                    let back = Arc::new(UdpSocket::bind(loopback()).await.unwrap());
                    let to = if routes.is_empty() { real } else { fake };
                    back.connect(to).await.unwrap();
                    routes.push((from, back.clone()));
                    let (front, back_in) = (front.clone(), back.clone());
                    tokio::spawn(async move {
                        let mut buf = vec![0; 65536];
                        while let Ok(len) = back_in.recv(&mut buf).await {
                            let _ = front.send_to(&buf[..len], from).await;
                        }
                    });
                    back
                }
            };
            while held.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            let _ = back.send(&buf[..len]).await;
        }
    });
    address
}

/// 主连接换成经过中间那台机器的。
async fn reconnect_through_middleman(p: &mut Pair, fake: SocketAddr, held: Arc<AtomicBool>) {
    let address = middleman(p.b.listener.local_addr().unwrap(), fake, held).await;
    let (accepted, dialed) = tokio::join!(p.b.listener.accept(), p.a.listener.connect(address));
    p.b.main = accepted.unwrap().unwrap();
    p.a.main = dialed.unwrap();
}

#[tokio::test]
async fn 走主连接的文件给剪贴板让路() {
    let mut p = connected("给剪贴板让路").await;
    let held = Arc::new(AtomicBool::new(false));
    reconnect_through_middleman(&mut p, loopback(), held.clone()).await;
    let mut setup = p.a.setup();
    setup.files = None;
    p.a.start_with(setup);

    // 网络停住的时候，文件先排进发送队列，剪贴板后排。
    held.store(true, Ordering::Relaxed);
    let path = p.dir.file("先排.bin", &pattern(MIB / 2, 0));
    p.a.share().send(vec![path]);
    until("文件排好", || p.a.only().transferred > 0).await;
    let content = ClipboardContent::Png(pattern(MIB, 3));
    p.a.clipboard.copy(content);
    p.a.share().cursor_left();
    a_while().await;
    held.store(false, Ordering::Relaxed);

    let order = Arc::new(Mutex::new(Vec::new()));
    let mut reading = Vec::new();
    for _ in 0..2 {
        let mut stream = soon(p.b.main.accept_msg_stream()).await.unwrap();
        let order = order.clone();
        reading.push(tokio::spawn(async move {
            let head = stream.recv().await.unwrap().unwrap();
            while stream.recv().await.unwrap().is_some() {}
            let is_file = matches!(head, Msg::FileOffer(_));
            order
                .lock()
                .unwrap()
                .push(if is_file { "文件" } else { "剪贴板" });
        }));
    }
    for task in reading {
        soon(task).await.unwrap();
    }
    assert_eq!(*order.lock().unwrap(), ["剪贴板", "文件"]);
}

#[tokio::test]
async fn 指纹和主连接不一样就改走主连接() {
    static READY: AtomicU32 = AtomicU32::new(0);
    let mut p = connected("指纹不对").await;
    let imposter = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let fake = imposter.local_addr().unwrap();
    reconnect_through_middleman(&mut p, fake, Arc::default()).await;
    let mut setup = p.a.setup();
    setup.link_ready = |_, _| {
        READY.fetch_add(1, Ordering::Relaxed);
    };
    p.a.start_with(setup);

    p.a.share().send(vec![p.dir.file("机密.txt", b"secret")]);
    let wrong = soon(imposter.accept()).await.unwrap().unwrap();
    assert_eq!(next_file(&p.b.main).await, "机密.txt");
    soon(wrong.wait_closed()).await;
    assert_eq!(READY.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn 会话期间别人的连接会被关掉() {
    let mut p = connected("别人的连接").await;
    p.b.start();
    let address = p.b.listener.local_addr().unwrap();
    let stranger = Identity::generate().unwrap();
    let stranger = FilesEndpoint::new(loopback(), &stranger).unwrap();
    let stranger = soon(stranger.connect(address)).await.unwrap();
    soon(stranger.wait_closed()).await;
    // 是对方本人，但不是文件连接。
    let second_main = soon(p.a.listener.connect(address)).await.unwrap();
    soon(second_main.wait_closed()).await;

    let link = soon(p.a.files.connect(address)).await.unwrap();
    let msgs = [file_offer(1, "一.txt", 1).into(), chunk(b"1")];
    finish(stream(&link, &msgs).await).await;
    p.b.settled(1).await;
    assert_eq!(fs::read(p.b.inbox.join("一.txt")).unwrap(), b"1");
    assert!(!link.is_closed() && !p.b.main.is_closed());
}

#[tokio::test]
async fn 对端拨来的文件连接数量有上限() {
    let mut p = connected("连接数量").await;
    p.b.start();
    let address = p.b.listener.local_addr().unwrap();
    let mut links = Vec::new();
    for _ in 0..9 {
        links.push(soon(p.a.files.connect(address)).await.unwrap());
    }
    let last = links.pop().unwrap();
    soon(last.wait_closed()).await;
    assert!(links.iter().all(|link| !link.is_closed()));
    // 断掉的不占名额。
    links.pop().unwrap().close();
    a_while().await;
    let link = soon(p.a.files.connect(address)).await.unwrap();
    a_while().await;
    assert!(!link.is_closed());
}
