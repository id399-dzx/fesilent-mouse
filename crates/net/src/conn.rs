use std::future::IntoFuture;
use std::net::SocketAddr;
use std::time::Duration;

use bytes::Bytes;
use ms_proto::{MAX_MESSAGE, Msg, ProtoError};
use quinn::crypto::rustls::HandshakeData;
use quinn::{ConnectionError, VarInt};
use rustls::pki_types::CertificateDer;
use tokio::io::AsyncReadExt;

use crate::endpoint::files_alpn;
use crate::identity::fingerprint;
use crate::pairing::agree;
use crate::{NetError, Result};

/// 流里每条消息前面的长度占几个字节。
const HEADER: usize = 4;
/// 流的缓冲用完后最多留这么大，发过一次大消息不会一直占着内存。
const KEEP: usize = 64 * 1024;

/// 一条已经握手完成的加密连接；克隆只是多一个句柄。
#[derive(Debug, Clone)]
pub struct Conn {
    inner: quinn::Connection,
    peer_fingerprint: [u8; 32],
    file_link: bool,
    pairing_code: Option<String>,
}

impl Conn {
    pub(crate) async fn establish(
        connecting: impl IntoFuture<Output = std::result::Result<quinn::Connection, ConnectionError>>,
        own_fingerprint: &[u8; 32],
    ) -> Result<Self> {
        let inner = connecting.await?;
        let cert = inner
            .peer_identity()
            .and_then(|identity| identity.downcast::<Vec<CertificateDer<'static>>>().ok())
            .and_then(|chain| chain.into_iter().next())
            .ok_or(NetError::NoPeerCertificate)?;
        let file_link = inner
            .handshake_data()
            .and_then(|data| data.downcast::<HandshakeData>().ok())
            .is_some_and(|data| data.protocol == Some(files_alpn()));
        let mut conn = Self {
            inner,
            peer_fingerprint: fingerprint(&cert),
            file_link,
            pairing_code: None,
        };
        if !file_link {
            // 已经配对过的也走一遍：这一端不知道对方是不是还要显示数字。
            match agree(&conn, own_fingerprint).await {
                Ok(code) => conn.pairing_code = Some(code),
                Err(error) => {
                    conn.close();
                    return Err(error);
                }
            }
        }
        Ok(conn)
    }

    /// 对方证书的指纹。
    pub fn peer_fingerprint(&self) -> [u8; 32] {
        self.peer_fingerprint
    }

    /// 对方的地址；对方换网络时会变。
    pub fn remote_addr(&self) -> SocketAddr {
        self.inner.remote_address()
    }

    /// 是不是用 `FilesEndpoint` 拨出的文件连接。
    pub fn is_file_link(&self) -> bool {
        self.file_link
    }

    /// 6 位配对码，两端相同；有人在中间冒充时两边数字会不同。文件连接没有。
    pub fn pairing_code(&self) -> Option<&str> {
        self.pairing_code.as_deref()
    }

    /// 估计的往返时间。
    pub fn rtt(&self) -> Duration {
        self.inner.rtt()
    }

    /// 估计的往返时间，毫秒。
    pub fn rtt_ms(&self) -> u32 {
        u32::try_from(self.rtt().as_millis()).unwrap_or(u32::MAX)
    }

    /// 累计发出的包数、判定丢失的包数。
    pub fn path_counters(&self) -> (u64, u64) {
        let path = self.inner.stats().path;
        (path.sent_packets, path.lost_packets)
    }

    /// 发一条可以丢的消息；网络堵住时先丢最旧的。
    pub fn send_datagram(&self, msg: &Msg) -> Result<()> {
        let mut buf = Vec::with_capacity(64);
        msg.encode_into(&mut buf)?;
        Ok(self.inner.send_datagram(buf.into())?)
    }

    /// 收下一条数据报消息。
    pub async fn recv_datagram(&self) -> Result<Msg> {
        Ok(Msg::decode(&self.inner.read_datagram().await?)?)
    }

    /// 开一条单向消息流。对端要等这边发了第一条消息才会知道有这条流。
    pub async fn open_msg_stream(&self) -> Result<MsgSendStream> {
        Ok(MsgSendStream {
            stream: self.inner.open_uni().await?,
            buf: Vec::new(),
        })
    }

    /// 等对端开一条消息流。这是 QUIC 的规则：对端写了数据，这里才会返回，光打开不算。
    pub async fn accept_msg_stream(&self) -> Result<MsgRecvStream> {
        Ok(MsgRecvStream {
            stream: self.inner.accept_uni().await?,
            buf: Vec::new(),
        })
    }

    /// 连接是否已经断开。
    pub fn is_closed(&self) -> bool {
        self.inner.close_reason().is_some()
    }

    /// 等到连接断开。
    pub async fn wait_closed(&self) {
        self.inner.closed().await;
    }

    /// 立刻断开，还没送到的内容不再送。
    pub fn close(&self) {
        self.inner.close(VarInt::from_u32(0), b"");
    }
}

/// 消息流的发送端。直接丢弃等于正常结束；要让对端知道没发完，用 `reset`。
#[derive(Debug)]
pub struct MsgSendStream {
    stream: quinn::SendStream,
    buf: Vec<u8>,
}

impl MsgSendStream {
    /// 发一条消息。不要中途取消：可能只写出半条，之后这条流只能放弃。
    pub async fn send(&mut self, msg: &Msg) -> Result<()> {
        self.buf.clear();
        self.buf.extend([0; HEADER]);
        msg.encode_into(&mut self.buf)?;
        let len = self.buf.len() - HEADER;
        let header = u32::try_from(len)
            .map_err(|_| ProtoError::TooLarge(len))?
            .to_le_bytes();
        self.buf.splice(..HEADER, header);
        if self.buf.len() > KEEP {
            // 大消息把整块缓冲交给 quinn：省一次复制，也不会一直占着。
            let bytes = Bytes::from(std::mem::take(&mut self.buf));
            self.stream.write_chunk(bytes).await?;
        } else {
            self.stream.write_all(&self.buf).await?;
        }
        Ok(())
    }

    /// 数值大的流先发，默认 0。
    pub fn set_priority(&self, priority: i32) -> Result<()> {
        Ok(self.stream.set_priority(priority)?)
    }

    /// 结束这条流，等对端全部收到；对端中途不收了返回 `NetError::Stopped`。
    pub async fn finish(&mut self) -> Result<()> {
        self.stream.finish()?;
        match self.stream.stopped().await {
            Ok(None) => Ok(()),
            Ok(Some(_)) => Err(NetError::Stopped),
            Err(error) => Err(NetError::Write(error.into())),
        }
    }

    /// 放弃这条流，对端的读取立刻报错。
    pub fn reset(&mut self) {
        // 出错只说明流已经结束，没有什么可放弃的。
        let _ = self.stream.reset(VarInt::from_u32(0));
    }
}

/// 消息流的接收端。丢弃就是告诉对端不收了。
#[derive(Debug)]
pub struct MsgRecvStream {
    stream: quinn::RecvStream,
    /// 正在收的这条消息已经到的部分；放在这里，`recv` 被取消也不会丢。
    buf: Vec<u8>,
}

impl MsgRecvStream {
    /// 收下一条消息，对端正常结束时返回 `None`。可以随时取消，下次接着读。
    pub async fn recv(&mut self) -> Result<Option<Msg>> {
        loop {
            let target = match self.buf.first_chunk() {
                None => HEADER,
                Some(header) => {
                    let len = u32::from_le_bytes(*header);
                    match usize::try_from(len) {
                        Ok(body) if body <= MAX_MESSAGE => HEADER + body,
                        _ => return Err(NetError::TooLong(len)),
                    }
                }
            };
            let missing = target - self.buf.len();
            if missing == 0 {
                let msg = Msg::decode(self.buf.get(HEADER..).unwrap_or_default());
                self.buf.clear();
                self.buf.shrink_to(KEEP);
                return Ok(Some(msg?));
            }
            self.buf.reserve_exact(missing);
            let mut rest = (&mut self.stream).take(missing as u64);
            if rest.read_buf(&mut self.buf).await.map_err(NetError::Read)? == 0 {
                return if self.buf.is_empty() {
                    Ok(None)
                } else {
                    Err(NetError::Truncated)
                };
            }
        }
    }
}
