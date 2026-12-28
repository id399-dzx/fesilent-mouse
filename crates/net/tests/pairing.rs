//! 配对码要防的是中间人：先锁定随机数，再公开，谁都没法试着把两边凑成同一个数。
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Duration;

use common::*;
use ms_net::{Endpoint, Identity, NetError};
use ms_proto::{Msg, PairCommit, PairReveal};

#[tokio::test]
async fn 有人冒充时两边数字不同() {
    let middle = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let left = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let right = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let mut same = 0;
    // 偶然相同的机会是百万分之一，连着三次都相同就一定是算错了。
    for _ in 0..3 {
        let (a, _, _, b) = soon(async {
            tokio::join!(
                left.connect(middle.local_addr().unwrap()),
                middle.accept(),
                right.accept(),
                middle.connect(right.local_addr().unwrap()),
            )
        })
        .await;
        same += u32::from(a.unwrap().pairing_code() == b.unwrap().pairing_code());
    }
    assert!(same < 3);
}

#[tokio::test]
async fn 没收到对方的摘要之前不公开自己的随机数() {
    let (listener, fingerprint, own, raw) = raw_dial().await;
    let mut rx = soon(raw.accept_uni()).await.unwrap();
    let Msg::PairCommit(theirs) = read_msg(&mut rx).await else {
        panic!("第一条应该是摘要");
    };
    let mut byte = [0; 1];
    let early = tokio::time::timeout(Duration::from_millis(300), rx.read_exact(&mut byte)).await;
    assert!(early.is_err(), "对方还没锁定，就公开了随机数");

    let nonce = [9; 32];
    let mut tx = raw.open_uni().await.unwrap();
    let hash = commitment(&nonce, &own);
    tx.write_all(&frame(&PairCommit { hash }.into()))
        .await
        .unwrap();
    let Msg::PairReveal(reveal) = read_msg(&mut rx).await else {
        panic!("第二条应该是随机数");
    };
    assert_eq!(commitment(&reveal.nonce, &fingerprint), theirs.hash);
    tx.write_all(&frame(&PairReveal { nonce }.into()))
        .await
        .unwrap();
    assert!(soon(listener.accept()).await.unwrap().is_ok());
}

/// 裸端交出这两条消息后，监听端应该拒绝并断开。
async fn refused(raw: &quinn::Connection, listener: &Endpoint, msgs: &[Msg]) {
    let mut tx = raw.open_uni().await.unwrap();
    for msg in msgs {
        tx.write_all(&frame(msg)).await.unwrap();
    }
    let result = soon(listener.accept()).await.unwrap();
    assert!(matches!(result, Err(NetError::Pairing)), "{result:?}");
    soon(raw.closed()).await;
}

#[tokio::test]
async fn 公开的随机数和摘要对不上就断开() {
    let (listener, _, own, raw) = raw_dial().await;
    let hash = commitment(&[1; 32], &own);
    let nonce = [2; 32];
    refused(
        &raw,
        &listener,
        &[PairCommit { hash }.into(), PairReveal { nonce }.into()],
    )
    .await;
}

#[tokio::test]
async fn 把我们的摘要和随机数照搬回来不算() {
    let (listener, _, _, raw) = raw_dial().await;
    let mut rx = soon(raw.accept_uni()).await.unwrap();
    let mut tx = raw.open_uni().await.unwrap();
    for _ in 0..2 {
        let msg = read_msg(&mut rx).await;
        tx.write_all(&frame(&msg)).await.unwrap();
    }
    let result = soon(listener.accept()).await.unwrap();
    assert!(matches!(result, Err(NetError::Pairing)), "{result:?}");
}

#[tokio::test]
async fn 不按顺序来就断开() {
    let (listener, _, _, raw) = raw_dial().await;
    refused(&raw, &listener, &[PairReveal { nonce: [2; 32] }.into()]).await;
}

#[tokio::test]
async fn 对方一直不出声就放弃() {
    let (listener, _, _, raw) = raw_dial().await;
    let result = soon(listener.accept()).await.unwrap();
    assert!(matches!(result, Err(NetError::Pairing)), "{result:?}");
    soon(raw.closed()).await;
}
