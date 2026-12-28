#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Wake, Waker};
use std::time::Duration;

use super::*;

fn loopback() -> SocketAddr {
    (Ipv4Addr::LOCALHOST, 0).into()
}

fn transmit(destination: SocketAddr, contents: &[u8]) -> Transmit<'_> {
    let ecn = Some(quinn::udp::EcnCodepoint::Ect0);
    Transmit {
        destination,
        ecn,
        contents,
        segment_size: None,
        src_ip: None,
    }
}

#[derive(Default)]
struct Counter(AtomicUsize);

impl Wake for Counter {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

fn receive(socket: &Socket, waker: &Waker) -> Poll<Vec<u8>> {
    let mut buf = [0; 1500];
    let mut meta = [RecvMeta::default()];
    let bufs = &mut [IoSliceMut::new(&mut buf)];
    let ready = socket.poll_recv(&mut Context::from_waker(waker), bufs, &mut meta);
    ready.map(|count| {
        assert_eq!((count.unwrap(), meta[0].stride), (1, meta[0].len));
        buf[..meta[0].len].to_vec()
    })
}

/// 等内核把包送到，再让运行时看到它。
async fn settle() {
    tokio::time::sleep(Duration::from_millis(30)).await;
}

#[cfg(not(windows))] // Windows 不认这样设的 TOS
#[tokio::test]
async fn 发包以后优先级标记还在() {
    for dscp in [46, 8] {
        let socket = Socket::bind(loopback(), dscp).unwrap();
        socket.io.writable().await.unwrap();
        socket
            .try_send(&transmit(socket.local_addr().unwrap(), b"x"))
            .unwrap();
        let tos = socket2::SockRef::from(&socket.io).tos().unwrap();
        assert_eq!(tos, dscp << 2);
    }
}

#[tokio::test]
async fn 发不出去的包当作丢包() {
    let socket = Socket::bind(loopback(), 46).unwrap();
    socket.io.writable().await.unwrap();
    // IPv4 套接字发往 IPv6 地址必然失败；真实场景是断网几秒，不能因此毁掉整个连接。
    let unreachable = (Ipv6Addr::LOCALHOST, 9).into();
    let error = socket.io.try_send_to(b"x", unreachable).unwrap_err();
    assert_ne!(error.kind(), io::ErrorKind::WouldBlock);
    assert!(socket.try_send(&transmit(unreachable, b"x")).is_ok());
}

#[tokio::test]
async fn 先到的包一个个取出来_取完才等唤醒() {
    let socket = Socket::bind(loopback(), 46).unwrap();
    let to = socket.local_addr().unwrap();
    let peer = std::net::UdpSocket::bind(loopback()).unwrap();
    let counter = Arc::new(Counter::default());
    let waker = Waker::from(counter.clone());

    for packet in [b"1", b"2", b"3"] {
        peer.send_to(packet, to).unwrap();
    }
    settle().await;
    for packet in [b"1", b"2", b"3"] {
        assert_eq!(receive(&socket, &waker), Poll::Ready(packet.to_vec()));
    }
    assert!(receive(&socket, &waker).is_pending());
    settle().await;
    assert_eq!(counter.0.load(Ordering::SeqCst), 0, "没有新包就不该唤醒");
    peer.send_to(b"4", to).unwrap();
    settle().await;
    assert_eq!(counter.0.load(Ordering::SeqCst), 1, "来了新包要唤醒");
    assert_eq!(receive(&socket, &waker), Poll::Ready(b"4".to_vec()));
}

#[tokio::test]
async fn 每个等着发送的任务都会被唤醒() {
    let socket = Arc::new(Socket::bind(loopback(), 46).unwrap());
    let mut pollers = [
        socket.clone().create_io_poller(),
        socket.clone().create_io_poller(),
    ];
    for poller in &mut pollers {
        let ready = std::future::poll_fn(|cx| poller.as_mut().poll_writable(cx));
        tokio::time::timeout(Duration::from_secs(5), ready)
            .await
            .unwrap()
            .unwrap();
    }
}
