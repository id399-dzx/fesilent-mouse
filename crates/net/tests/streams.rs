#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use ms_net::NetError;
use ms_proto::{Chunk, DeviceName, MAX_MESSAGE, Msg, Ping};

fn ping(seq: u32) -> Msg {
    Ping { seq, t0: 42 }.into()
}

fn chunk(len: usize) -> Msg {
    Chunk { data: vec![7; len] }.into()
}

#[tokio::test]
async fn 消息流双向按顺序收发直到结束() {
    let p = pair().await;
    for (from, to) in [(&p.accepted, &p.dialed), (&p.dialed, &p.accepted)] {
        let (mut tx, mut rx) = stream(from, to, &ping(0)).await;
        let sending = async {
            for seq in 1..200 {
                tx.send(&ping(seq)).await.unwrap();
            }
            tx.finish().await.unwrap();
        };
        let receiving = async {
            for seq in 1..200 {
                assert_eq!(rx.recv().await.unwrap(), Some(ping(seq)));
            }
            assert_eq!(rx.recv().await.unwrap(), None);
            assert_eq!(rx.recv().await.unwrap(), None, "结束以后再读还是 None");
        };
        soon(async { tokio::join!(sending, receiving) }).await;
    }
}

#[tokio::test]
async fn 大小消息交替也不乱() {
    let (_listener, accepted, dialed) = file_link().await;
    let overhead = frame(&chunk(1 << 20)).len() - 4 - (1 << 20);
    let msgs = [
        chunk(1 << 20),
        ping(1),
        chunk(MAX_MESSAGE - overhead),
        ping(2),
        chunk(0),
        chunk(70_000),
    ];
    let mut tx = dialed.open_msg_stream().await.unwrap();
    let sending = async {
        for msg in &msgs {
            tx.send(msg).await.unwrap();
        }
        tx.finish().await.unwrap();
    };
    let receiving = async {
        let mut rx = accepted.accept_msg_stream().await.unwrap();
        for msg in &msgs {
            assert!(rx.recv().await.unwrap().as_ref() == Some(msg));
        }
        assert!(rx.recv().await.unwrap().is_none());
    };
    soon(async { tokio::join!(sending, receiving) }).await;
}

#[tokio::test]
async fn 流里的格式是小端长度加内容() {
    let (_listener, ours, raw) = raw_peer().await;
    let mut tx = ours.open_msg_stream().await.unwrap();
    tx.send(&ping(5)).await.unwrap();
    tx.send(&chunk(100_000)).await.unwrap();
    let finishing = tokio::spawn(async move { tx.finish().await });
    let mut rx = soon(raw.accept_uni()).await.unwrap();
    let bytes = soon(rx.read_to_end(1 << 20)).await.unwrap();
    assert!(bytes == [frame(&ping(5)), frame(&chunk(100_000))].concat());
    assert!(soon(finishing).await.unwrap().is_ok());
}

#[tokio::test]
async fn 太大的消息发不出去但流还能用() {
    let p = pair().await;
    let (mut tx, mut rx) = stream(&p.dialed, &p.accepted, &ping(0)).await;
    assert!(matches!(
        tx.send(&chunk(MAX_MESSAGE)).await,
        Err(NetError::Proto(_))
    ));
    tx.send(&ping(1)).await.unwrap();
    assert_eq!(soon(rx.recv()).await.unwrap(), Some(ping(1)));
}

#[tokio::test]
async fn 读取在任何位置被打断都不丢内容() {
    let (_listener, ours, raw) = raw_peer().await;
    let msg = Msg::from(DeviceName {
        name: "书房".into(),
        yours: false,
    });
    let mut tx = raw.open_uni().await.unwrap();
    // 先送一个字节，对端才看得到这条流。
    let bytes = [frame(&msg), frame(&ping(1))].concat();
    tx.write_all(&bytes[..1]).await.unwrap();
    let mut rx = soon(ours.accept_msg_stream()).await.unwrap();
    let mut received = Vec::new();
    for byte in &bytes[1..] {
        // 每来一个字节就打断一次，长度中间和内容中间都会被打断。
        if let Ok(msg) = tokio::time::timeout(Duration::from_millis(5), rx.recv()).await {
            received.extend(msg.unwrap());
        }
        tx.write_all(&[*byte]).await.unwrap();
    }
    while received.len() < 2 {
        received.extend(soon(rx.recv()).await.unwrap());
    }
    assert_eq!(received, [msg, ping(1)]);
}

#[tokio::test]
async fn 消息中间断掉要报错() {
    let (_listener, ours, raw) = raw_peer().await;
    let bytes = frame(&ping(1));
    for len in [1, 3, 4, bytes.len() - 1] {
        let mut tx = raw.open_uni().await.unwrap();
        tx.write_all(&bytes[..len]).await.unwrap();
        tx.finish().unwrap();
        let mut rx = soon(ours.accept_msg_stream()).await.unwrap();
        let result = soon(rx.recv()).await;
        assert!(
            matches!(result, Err(NetError::Truncated)),
            "{len} 字节：{result:?}"
        );
    }
}

#[tokio::test]
async fn 声称的长度超过上限直接报错() {
    let (_listener, ours, raw) = raw_peer().await;
    for claimed in [u32::try_from(MAX_MESSAGE).unwrap() + 1, u32::MAX] {
        let mut tx = raw.open_uni().await.unwrap();
        tx.write_all(&claimed.to_le_bytes()).await.unwrap();
        let mut rx = soon(ours.accept_msg_stream()).await.unwrap();
        // 对方没有再发内容，也要马上报错。
        assert!(matches!(soon(rx.recv()).await, Err(NetError::TooLong(len)) if len == claimed));
        assert!(soon(rx.recv()).await.is_err(), "这条流已经不可信");
    }
}

#[tokio::test]
async fn 内容无法识别时报错() {
    let (_listener, ours, raw) = raw_peer().await;
    let mut tx = raw.open_uni().await.unwrap();
    tx.write_all(&[2, 0, 0, 0, 200, 1]).await.unwrap();
    let mut rx = soon(ours.accept_msg_stream()).await.unwrap();
    assert!(matches!(soon(rx.recv()).await, Err(NetError::Proto(_))));
    raw.send_datagram(vec![200, 1].into()).unwrap();
    assert!(matches!(
        soon(ours.recv_datagram()).await,
        Err(NetError::Proto(_))
    ));
}

#[tokio::test]
async fn 对端全部收到才算发完() {
    let p = pair().await;
    let (mut tx, mut rx) = stream(&p.dialed, &p.accepted, &ping(0)).await;
    let mut finishing = tokio::spawn(async move {
        for _ in 0..4 {
            tx.send(&chunk(1 << 20)).await?;
        }
        tx.finish().await
    });
    // 4 MiB 超过了接收窗口，对端不读就发不完。
    assert!(
        tokio::time::timeout(Duration::from_millis(100), &mut finishing)
            .await
            .is_err()
    );
    for _ in 0..4 {
        soon(rx.recv()).await.unwrap().unwrap();
    }
    assert!(soon(finishing).await.unwrap().is_ok());
}

#[tokio::test]
async fn 对端中途不收了发送方要知道() {
    let p = pair().await;
    let (mut tx, rx) = stream(&p.dialed, &p.accepted, &ping(0)).await;
    drop(rx);
    let result = soon(async {
        for _ in 0..4 {
            tx.send(&chunk(1 << 20)).await?;
        }
        tx.finish().await
    });
    assert!(result.await.is_err());

    // 数据都已经交给网络、只差对方确认的时候，也要报错。
    let mut tx = p.dialed.open_msg_stream().await.unwrap();
    tx.send(&chunk(1 << 20)).await.unwrap();
    drop(soon(p.accepted.accept_msg_stream()).await.unwrap());
    assert!(matches!(soon(tx.finish()).await, Err(NetError::Stopped)));
}

#[tokio::test]
async fn 放弃的流对端读取立刻报错() {
    let p = pair().await;
    let (mut tx, mut rx) = stream(&p.dialed, &p.accepted, &ping(0)).await;
    tx.reset();
    assert!(matches!(soon(rx.recv()).await, Err(NetError::Read(_))));
    assert!(soon(tx.send(&ping(1))).await.is_err());
    assert!(soon(tx.finish()).await.is_err(), "放弃了就不能再算发完");
}

#[tokio::test]
async fn 优先级高的流先发完() {
    let p = pair().await;
    let order = Arc::new(Mutex::new(Vec::new()));
    let (mut low, low_rx) = stream(&p.dialed, &p.accepted, &ping(0)).await;
    let (mut high, high_rx) = stream(&p.dialed, &p.accepted, &ping(1)).await;
    high.set_priority(10).unwrap();
    // 两份一样大的数据在同一刻排进发送队列，低优先级的还先排。
    low.send(&chunk(1 << 20)).await.unwrap();
    high.send(&chunk(1 << 20)).await.unwrap();
    let mut reading = Vec::new();
    for (name, mut rx) in [("低", low_rx), ("高", high_rx)] {
        let order = order.clone();
        reading.push(tokio::spawn(async move {
            rx.recv().await.unwrap().unwrap();
            order.lock().unwrap().push(name);
        }));
    }
    for task in reading {
        soon(task).await.unwrap();
    }
    assert_eq!(*order.lock().unwrap(), ["高", "低"]);
}

#[tokio::test]
async fn 文件连接最多排四兆等着发() {
    let (_listener, _accepted, dialed) = file_link().await;
    let msg = chunk(1 << 20);
    let mut queued = 0;
    // 单线程运行时里不让出，包一个都没走，能立刻写完的就是排得下的。
    for _ in 0..8 {
        let mut tx = dialed.open_msg_stream().await.unwrap();
        tokio::select! {
            biased;
            result = tx.send(&msg) => result.unwrap(),
            () = std::future::ready(()) => break,
        }
        queued += 1;
    }
    assert_eq!(queued, 3, "每条都比 1 MiB 多一个消息头，第 4 条放不完");
}

#[tokio::test]
async fn 分得清对端自己停下和断网() {
    let p = pair().await;
    let mut tx = p.dialed.open_msg_stream().await.unwrap();
    tx.send(&ping(1)).await.unwrap();
    let mut rx = soon(p.accepted.accept_msg_stream()).await.unwrap();
    soon(rx.recv()).await.unwrap();
    tx.reset();
    assert!(soon(rx.recv()).await.unwrap_err().stopped_by_peer());

    let mut tx = p.dialed.open_msg_stream().await.unwrap();
    tx.send(&ping(1)).await.unwrap();
    drop(soon(p.accepted.accept_msg_stream()).await.unwrap());
    let error = soon(async {
        loop {
            if let Err(error) = tx.send(&chunk(1 << 20)).await {
                return error;
            }
        }
    })
    .await;
    assert!(error.stopped_by_peer(), "{error:?}");

    let mut tx = p.dialed.open_msg_stream().await.unwrap();
    tx.send(&ping(1)).await.unwrap();
    drop(soon(p.accepted.accept_msg_stream()).await.unwrap());
    assert!(soon(tx.finish()).await.unwrap_err().stopped_by_peer());

    // 换一条连接：上面灌满过，quinn 被拥塞控制挡住时，关闭连接发不出通知，对端要等超时。
    let p = pair().await;
    let mut tx = p.dialed.open_msg_stream().await.unwrap();
    tx.send(&ping(1)).await.unwrap();
    let mut rx = soon(p.accepted.accept_msg_stream()).await.unwrap();
    soon(rx.recv()).await.unwrap();
    p.dialed.close();
    assert!(!soon(rx.recv()).await.unwrap_err().stopped_by_peer());
    assert!(!tx.send(&ping(2)).await.unwrap_err().stopped_by_peer());
}
