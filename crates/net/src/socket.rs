use std::future::Future;
use std::io::{self, IoSliceMut};
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, ready};

use quinn::udp::{RecvMeta, Transmit};
use quinn::{AsyncUdpSocket, UdpPoller};
use socket2::{Domain, Protocol, Type};
use tokio::io::ReadBuf;

#[cfg(test)]
mod tests;

/// 一次收发一个包的 UDP 套接字。quinn 自带的那个每次发包都重写 TOS，会冲掉这里设的优先级。
#[derive(Debug)]
pub(crate) struct Socket {
    pub(crate) io: tokio::net::UdpSocket,
}

impl Socket {
    /// 绑定端口，并让之后发出的 IPv4 包都带上 `dscp` 标记。要在 tokio 运行时里调用。
    pub(crate) fn bind(addr: SocketAddr, dscp: u32) -> io::Result<Self> {
        let socket =
            socket2::Socket::new(Domain::for_address(addr), Type::DGRAM, Some(Protocol::UDP))?;
        socket.set_nonblocking(true)?;
        // DSCP 是 TOS 字节的高 6 位。
        if addr.is_ipv4()
            && let Err(error) = socket.set_tos(dscp << 2)
        {
            tracing::warn!("设置网络优先级失败，照常连接：{error}");
        }
        socket.bind(&addr.into())?;
        Ok(Self {
            io: tokio::net::UdpSocket::from_std(socket.into())?,
        })
    }
}

impl AsyncUdpSocket for Socket {
    fn create_io_poller(self: Arc<Self>) -> Pin<Box<dyn UdpPoller>> {
        Box::pin(WritePoller {
            socket: self,
            waiting: None,
        })
    }

    fn try_send(&self, transmit: &Transmit) -> io::Result<()> {
        match self.io.try_send_to(transmit.contents, transmit.destination) {
            Err(error) if error.kind() != io::ErrorKind::WouldBlock => {
                // 断网时的发送错误只当丢包：报给 quinn 会让整个连接立刻作废，等不到网络恢复。
                tracing::debug!("发往 {} 的包没有发出：{error}", transmit.destination);
                Ok(())
            }
            result => result.map(|_| ()),
        }
    }

    fn poll_recv(
        &self,
        cx: &mut Context,
        bufs: &mut [IoSliceMut<'_>],
        meta: &mut [RecvMeta],
    ) -> Poll<io::Result<usize>> {
        let (Some(buf), Some(meta)) = (bufs.first_mut(), meta.first_mut()) else {
            return Poll::Ready(Ok(0));
        };
        loop {
            let mut buf = ReadBuf::new(buf);
            match ready!(self.io.poll_recv_from(cx, &mut buf)) {
                Ok(addr) => {
                    let len = buf.filled().len();
                    *meta = RecvMeta {
                        addr,
                        len,
                        stride: len,
                        ecn: None,
                        dst_ip: None,
                    };
                    return Poll::Ready(Ok(1));
                }
                // Windows 会把「上次发往的端口没人听」「包比缓冲大」报成接收错误；
                // 报给 quinn 会让整个端点停掉。反复出错时 tokio 会让出，不会一直占着线程。
                Err(error) => tracing::debug!("跳过一个收不下来的包：{error}"),
            }
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.io.local_addr()
    }

    /// quinn 只在这里为假时才探测更大的包。这里没有真的禁止分片，但探测包送不到就不会变大，
    /// 最坏是路上分片，不会断；一直用 1200 字节的小包则白白多发两成。
    fn may_fragment(&self) -> bool {
        false
    }
}

/// tokio 的 `poll_send_ready` 只记得最后一个等待者，而每个连接都要各自被唤醒，所以各存一个 future。
struct WritePoller {
    socket: Arc<Socket>,
    waiting: Option<Pin<Box<dyn Future<Output = io::Result<()>> + Send + Sync>>>,
}

impl std::fmt::Debug for WritePoller {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WritePoller").finish_non_exhaustive()
    }
}

impl UdpPoller for WritePoller {
    fn poll_writable(mut self: Pin<&mut Self>, cx: &mut Context) -> Poll<io::Result<()>> {
        let this = &mut *self;
        let waiting = this.waiting.get_or_insert_with(|| {
            let socket = this.socket.clone();
            Box::pin(async move { socket.io.writable().await })
        });
        let result = ready!(waiting.as_mut().poll(cx));
        this.waiting = None;
        Poll::Ready(result)
    }
}
