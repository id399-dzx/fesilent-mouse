//! 只合并已经到达的连续绝对移动，避免接收端重放过时位置；不等待凑帧。
//! 任何按键、点击、控制消息、异常和EOF都是边界，保持原可靠流顺序。

use std::future::{Future, poll_fn};
use std::task::Poll;

use ms_net::quic::{MsgRecvStream, NetError};
use ms_proto::{MouseMove, Msg};

/// 包括首帧；持续移动也须定期回到会话循环处理停止、权限和心跳。
const MAX_BATCH: usize = 64;
/// 已拆出发送时刻的一条消息（v10 带时间戳的移动还原为普通移动）。
type Stamped = (Msg, Option<u32>);
type ReadResult = Result<Option<Stamped>, NetError>;

pub struct ReceivedInput {
    pub message: Msg,
    pub coalesced: u64,
    /// 最终交给引擎的那一帧移动的发送时刻（对端时钟，v10+），用于单程延迟统计。
    pub sent_us: Option<u32>,
}

pub struct InputReceiver {
    stream: MsgRecvStream,
    pending: Option<ReadResult>,
    buttons: u8,
}

/// v10 带时间戳的移动还原成普通移动，其余消息原样返回。所有收移动的入口
/// （可靠流、数据报）都必须先经过这里：引擎只认识 [`Msg::MouseMove`]。
pub fn split_stamp(message: Msg) -> Stamped {
    match message {
        Msg::MouseMoveStamped(stamped) => (Msg::MouseMove(stamped.plain()), Some(stamped.sent_us)),
        other => (other, None),
    }
}

/// Pending只表示当前没有完整帧，不能在排空阶段等待网络。
/// MsgRecvStream将半帧状态保存在自身，丢弃本次recv future不会丢掉已读字节。
async fn poll_once<F: Future>(future: F) -> Poll<F::Output> {
    let mut future = std::pin::pin!(future);
    poll_fn(|cx| Poll::Ready(future.as_mut().poll(cx))).await
}

fn finite(motion: &MouseMove) -> bool {
    motion.x.is_finite() && motion.y.is_finite()
}

impl InputReceiver {
    pub fn new(stream: MsgRecvStream) -> Self {
        Self {
            stream,
            pending: None,
            buttons: 0,
        }
    }

    /// 基准必须来自当前Engine序号门。出现缺口/倒序/非有限值即停止合并，让Engine
    /// 逐条按原规则判定；避免跨u32半区折叠后改变原有序号接受语义。
    pub async fn recv(
        &mut self,
        last_sequence: Option<u32>,
        controlled: bool,
    ) -> Result<Option<ReceivedInput>, NetError> {
        let first = match self.pending.take() {
            Some(result) => result?,
            None => self.stream.recv().await?.map(split_stamp),
        };
        let Some((message, mut sent_us)) = first else {
            return Ok(None);
        };
        let Msg::MouseMove(mut latest) = message else {
            match &message {
                Msg::MouseButton(button) if controlled => {
                    let bit = 1 << if button.btn <= 4 { button.btn } else { 0 };
                    if button.down {
                        self.buttons |= bit;
                    } else {
                        self.buttons &= !bit;
                    }
                }
                Msg::ReleaseAll(_) | Msg::LeaveScreen(_) | Msg::Suspend(_) => self.buttons = 0,
                Msg::EnterScreen(_) if !controlled => self.buttons = 0,
                _ => {}
            }
            return Ok(Some(ReceivedInput {
                message,
                coalesced: 0,
                sent_us: None,
            }));
        };
        let mut coalesced = 0;
        if controlled
            && self.buttons == 0
            && finite(&latest)
            && last_sequence.is_none_or(|last| latest.seq == last.wrapping_add(1))
        {
            // 首帧取得之后，所有await都立即Ready；被select取消时不会遗失局部首帧。
            for _ in 1..MAX_BATCH {
                let polled = poll_once(self.stream.recv())
                    .await
                    .map(|result| result.map(|message| message.map(split_stamp)));
                match polled {
                    Poll::Pending => break,
                    Poll::Ready(Ok(Some((Msg::MouseMove(next), stamp))))
                        if finite(&next) && next.seq == latest.seq.wrapping_add(1) =>
                    {
                        latest = next;
                        sent_us = stamp;
                        coalesced += 1;
                    }
                    Poll::Ready(boundary) => {
                        self.pending = Some(boundary);
                        break;
                    }
                }
            }
        }
        Ok(Some(ReceivedInput {
            message: Msg::MouseMove(latest),
            coalesced,
            sent_us,
        }))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use ms_net::{Endpoint, Identity};
    use ms_proto::{EnterScreen, KeyEvent, LeaveScreen, MouseButton, Ping, ReleaseAll};
    use std::time::Duration;

    fn motion(seq: u32) -> Msg {
        Msg::MouseMove(MouseMove {
            seq,
            x: seq as f32,
            y: 20.0,
        })
    }

    async fn buffered(messages: &[Msg]) -> (Endpoint, Endpoint, InputReceiver) {
        let a = Endpoint::new(
            "127.0.0.1:0".parse().unwrap(),
            &Identity::generate().unwrap(),
        )
        .unwrap();
        let b = Endpoint::new(
            "127.0.0.1:0".parse().unwrap(),
            &Identity::generate().unwrap(),
        )
        .unwrap();
        let (send, recv) = tokio::join!(a.connect(b.local_addr().unwrap()), b.accept());
        let send = send.unwrap();
        let recv = recv.unwrap().unwrap();
        let sending = async {
            let mut stream = send.open_msg_stream().await.unwrap();
            for message in messages {
                stream.send(message).await.unwrap();
            }
            stream.finish().await.unwrap();
        };
        let (_, stream) = tokio::time::timeout(Duration::from_secs(3), async {
            tokio::join!(sending, recv.accept_msg_stream())
        })
        .await
        .unwrap();
        (a, b, InputReceiver::new(stream.unwrap()))
    }

    fn stamped(seq: u32, sent_us: u32) -> Msg {
        Msg::MouseMoveStamped(ms_proto::MouseMoveStamped {
            seq,
            x: seq as f32,
            y: 20.0,
            sent_us,
        })
    }

    #[test]
    fn 带时间戳的移动还原为普通移动_其他消息不变() {
        assert_eq!(split_stamp(stamped(3, 99)), (motion(3), Some(99)));
        assert_eq!(split_stamp(motion(3)), (motion(3), None));
        let ping = Msg::from(Ping { seq: 1, t0: 0 });
        assert_eq!(split_stamp(ping.clone()), (ping, None));
    }

    #[tokio::test]
    async fn 带时间戳的移动同样合并并报告尾帧发送时刻() {
        let (_a, _b, mut receiver) =
            buffered(&[stamped(1, 100), stamped(2, 200), stamped(3, 300)]).await;
        let received = receiver.recv(Some(0), true).await.unwrap().unwrap();
        assert_eq!(received.message, motion(3));
        assert_eq!(received.coalesced, 2);
        assert_eq!(received.sent_us, Some(300));
    }

    #[tokio::test]
    async fn 已到达移动输出尾帧且没有凑帧等待() {
        let (_a, _b, mut reader) = buffered(&[motion(1), motion(2), motion(3)]).await;
        let result = poll_once(reader.recv(None, true)).await;
        let Poll::Ready(Ok(Some(result))) = result else {
            panic!("完整缓冲必须在本次poll交付");
        };
        assert_eq!(result.message, motion(3));
        assert_eq!(result.coalesced, 2);
        assert!(
            reader.recv(Some(3), true).await.unwrap().is_none(),
            "EOF不得丢失"
        );
    }

    #[tokio::test]
    async fn 点击按键释放心跳及切屏都是不可越过的边界() {
        for boundary in [
            Msg::KeyEvent(KeyEvent {
                hid: 4,
                down: true,
                shadow: (2.0, 20.0),
            }),
            Msg::MouseButton(MouseButton {
                btn: 0,
                down: true,
                shadow: (2.0, 20.0),
            }),
            Msg::ReleaseAll(ReleaseAll {}),
            Msg::LeaveScreen(LeaveScreen {}),
            Msg::EnterScreen(EnterScreen {
                entry_edge: ms_proto::Edge::Left,
                ratio: 0.5,
            }),
            Msg::Ping(Ping { seq: 7, t0: 0 }),
            Msg::Scroll(ms_proto::Scroll {
                dx: 0.0,
                dy: 1.0,
                precise: false,
            }),
        ] {
            let (_a, _b, mut reader) =
                buffered(&[motion(1), motion(2), boundary.clone(), motion(3)]).await;
            assert_eq!(
                reader.recv(None, true).await.unwrap().unwrap().message,
                motion(2)
            );
            assert_eq!(
                reader.recv(Some(2), true).await.unwrap().unwrap().message,
                boundary
            );
            assert_eq!(
                reader.recv(Some(2), true).await.unwrap().unwrap().message,
                motion(3)
            );
        }
    }

    #[tokio::test]
    async fn 缺口重复倒序半区跳跃交给原引擎逐条处理() {
        for (base, first, next) in [
            (100, 101, 101),
            (100, 101, 99),
            (100, 101, 104),
            (100, 101, 0x8000_0064),
            (100, 0x8000_0063, 0x8000_0064),
        ] {
            let (_a, _b, mut reader) = buffered(&[motion(first), motion(next)]).await;
            assert_eq!(
                reader
                    .recv(Some(base), true)
                    .await
                    .unwrap()
                    .unwrap()
                    .message,
                motion(first)
            );
            assert_eq!(
                reader
                    .recv(Some(first), true)
                    .await
                    .unwrap()
                    .unwrap()
                    .message,
                motion(next)
            );
        }
    }

    #[tokio::test]
    async fn 回绕连续序号可合并但非有限坐标不能隐藏() {
        let (_a, _b, mut reader) = buffered(&[motion(u32::MAX), motion(0), motion(1)]).await;
        assert_eq!(
            reader
                .recv(Some(u32::MAX - 1), true)
                .await
                .unwrap()
                .unwrap()
                .message,
            motion(1)
        );
        let invalid = Msg::MouseMove(MouseMove {
            seq: 2,
            x: f32::NAN,
            y: 0.0,
        });
        let (_a, _b, mut reader) = buffered(&[motion(1), invalid, motion(3)]).await;
        assert_eq!(
            reader.recv(None, true).await.unwrap().unwrap().message,
            motion(1)
        );
        let Msg::MouseMove(invalid) = reader.recv(Some(1), true).await.unwrap().unwrap().message
        else {
            panic!()
        };
        assert!(invalid.x.is_nan());
        assert_eq!(
            reader.recv(Some(2), true).await.unwrap().unwrap().message,
            motion(3)
        );
    }

    #[tokio::test]
    async fn 洪流每批有界且未被控时不改变逐帧语义() {
        let messages = (1..=130).map(motion).collect::<Vec<_>>();
        let (_a, _b, mut reader) = buffered(&messages).await;
        let mut last = None;
        let mut total = 0;
        let mut batches = 0;
        while let Some(result) = reader.recv(last, true).await.unwrap() {
            batches += 1;
            assert!(result.coalesced < MAX_BATCH as u64);
            total += result.coalesced + 1;
            let Msg::MouseMove(mv) = result.message else {
                panic!()
            };
            last = Some(mv.seq);
        }
        assert_eq!(last, Some(130));
        assert_eq!(total, 130);
        assert!(batches < 130, "缓冲洪流必须实际减少交付次数");
        eprintln!("缓冲130帧，合并后交付{batches}批；末位置130，覆盖帧数{total}，每批至多64帧。");
        let (_a, _b, mut reader) = buffered(&[motion(1), motion(2)]).await;
        assert_eq!(
            reader.recv(None, false).await.unwrap().unwrap().message,
            motion(1)
        );
        assert_eq!(
            reader.recv(None, false).await.unwrap().unwrap().message,
            motion(2)
        );
    }

    #[tokio::test]
    async fn 按住鼠标期间不丢轨迹抬起后再恢复合并() {
        let down = Msg::MouseButton(MouseButton {
            btn: 0,
            down: true,
            shadow: (0.0, 0.0),
        });
        let up = Msg::MouseButton(MouseButton {
            btn: 0,
            down: false,
            shadow: (2.0, 20.0),
        });
        let (_a, _b, mut reader) = buffered(&[
            down.clone(),
            motion(1),
            motion(2),
            up.clone(),
            motion(3),
            motion(4),
        ])
        .await;
        assert_eq!(
            reader.recv(None, true).await.unwrap().unwrap().message,
            down
        );
        assert_eq!(
            reader.recv(None, true).await.unwrap().unwrap().message,
            motion(1)
        );
        assert_eq!(
            reader.recv(Some(1), true).await.unwrap().unwrap().message,
            motion(2)
        );
        assert_eq!(
            reader.recv(Some(2), true).await.unwrap().unwrap().message,
            up
        );
        assert_eq!(
            reader.recv(Some(2), true).await.unwrap().unwrap().message,
            motion(4)
        );
    }

    #[tokio::test]
    async fn 多按钮独立且释放全部和重新入屏不残留拖动状态() {
        let button = |btn, down| {
            Msg::MouseButton(MouseButton {
                btn,
                down,
                shadow: (0.0, 0.0),
            })
        };
        let (_a, _b, mut reader) = buffered(&[
            button(0, true),
            button(1, true),
            button(0, false),
            motion(1),
            motion(2),
            button(1, false),
            motion(3),
            motion(4),
        ])
        .await;
        for _ in 0..3 {
            reader.recv(None, true).await.unwrap().unwrap();
        }
        assert_eq!(
            reader.recv(None, true).await.unwrap().unwrap().message,
            motion(1)
        );
        assert_eq!(
            reader.recv(Some(1), true).await.unwrap().unwrap().message,
            motion(2)
        );
        reader.recv(Some(2), true).await.unwrap().unwrap();
        assert_eq!(
            reader.recv(Some(2), true).await.unwrap().unwrap().message,
            motion(4)
        );

        let enter = Msg::EnterScreen(EnterScreen {
            entry_edge: ms_proto::Edge::Left,
            ratio: 0.5,
        });
        let (_a, _b, mut reader) = buffered(&[
            button(0, true),
            enter.clone(),
            motion(1),
            motion(2),
            Msg::LeaveScreen(LeaveScreen {}),
            enter,
            motion(1),
            motion(2),
        ])
        .await;
        reader.recv(None, true).await.unwrap().unwrap();
        reader.recv(None, true).await.unwrap().unwrap(); // 已被控时重复Enter不能解除仍按住的按钮。
        assert_eq!(
            reader.recv(None, true).await.unwrap().unwrap().message,
            motion(1)
        );
        assert_eq!(
            reader.recv(Some(1), true).await.unwrap().unwrap().message,
            motion(2)
        );
        reader.recv(Some(2), true).await.unwrap().unwrap(); // Leave释放。
        reader.recv(None, false).await.unwrap().unwrap(); // 新Enter重置。
        assert_eq!(
            reader.recv(None, true).await.unwrap().unwrap().message,
            motion(2)
        );

        let (_a, _b, mut reader) = buffered(&[
            button(0, true),
            Msg::ReleaseAll(ReleaseAll {}),
            motion(1),
            motion(2),
        ])
        .await;
        reader.recv(None, true).await.unwrap().unwrap();
        reader.recv(None, true).await.unwrap().unwrap();
        assert_eq!(
            reader.recv(None, true).await.unwrap().unwrap().message,
            motion(2)
        );
    }
}
