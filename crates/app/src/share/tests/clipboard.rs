//! 剪贴板内容的收发，以及谁写剪贴板的几条规则。

use std::time::{Duration, Instant};

use ms_platform::ClipboardContent::{self, Html, Png, Text};
use ms_proto::{ClipboardFormat, ClipboardOffer, Msg, Ping};

use super::*;

const LIMIT: usize = 10 * MIB;

#[tokio::test]
async fn 三种内容都能过去并且两边各记一次历史() {
    let p = sharing("三种内容").await;
    for content in [
        Text("三种内容：文字".into()),
        Html("<b>三种内容：HTML</b>".into()),
        Png(pattern(700_000, 1)),
    ] {
        p.a.clipboard.copy(content.clone());
        p.a.share().cursor_left();
        until("内容写进对端剪贴板", || {
            p.b.clipboard
                .with(|state| state.content.as_ref() == Some(&content))
        })
        .await;
        until("两边都记了历史", || {
            records_of(&content) == [false, true]
        })
        .await;
    }
}

#[tokio::test]
async fn 收到的内容不会弹回去() {
    let p = sharing("不弹回去").await;
    p.a.copy_and_leave("不弹回去：来自 a");
    until("到了 b", || p.b.clipboard.text().is_some()).await;
    p.b.share().cursor_left();
    a_while().await;
    assert_eq!(p.a.clipboard.with(|state| state.writes), 0);
    assert_eq!(p.b.clipboard.with(|state| state.reads), 0, "连读都不用读");

    // b 的用户自己复制的照样能过去。
    p.b.copy_and_leave("不弹回去：来自 b");
    until("到了 a", || {
        p.a.clipboard.text().as_deref() == Some("不弹回去：来自 b")
    })
    .await;
}

#[tokio::test]
async fn 同样的内容离开两次只发一次() {
    let p = sharing("只发一次").await;
    let content = Text("只发一次".into());
    p.a.copy_and_leave("只发一次");
    until("到了 b", || p.b.clipboard.text().is_some()).await;
    p.a.share().cursor_left();
    a_while().await;
    assert_eq!(p.b.clipboard.with(|state| state.writes), 1);
    assert_eq!(records_of(&content), [false, true]);
}

#[tokio::test]
async fn 等人来读才给数据的内容也只发一次() {
    let p = sharing("读时才给").await;
    let content = Text("读时才给".into());
    p.a.clipboard.with(|state| state.given_on_read = 1);
    p.a.copy_and_leave("读时才给");
    until("到了 b", || p.b.clipboard.text().is_some()).await;
    for _ in 0..2 {
        p.a.share().cursor_left();
        a_while().await;
    }
    assert_eq!(p.b.clipboard.with(|state| state.writes), 1);
    assert_eq!(records_of(&content), [false, true]);
}

#[tokio::test]
async fn 读的同时用户又复制的也会发() {
    let p = sharing("读的同时").await;
    p.a.clipboard
        .with(|state| state.copied_meanwhile = Some(Text("读的同时：后复制的".into())));
    p.a.copy_and_leave("读的同时：先复制的");
    a_while().await;
    p.a.share().cursor_left();
    until("后复制的到了", || {
        p.b.clipboard.text().as_deref() == Some("读的同时：后复制的")
    })
    .await;
}

#[tokio::test]
async fn 剪贴板一直在变也照样发() {
    let p = sharing("一直在变").await;
    p.a.clipboard.with(|state| state.given_on_read = u32::MAX);
    p.a.copy_and_leave("一直在变");
    until("到了 b", || p.b.clipboard.text().is_some()).await;
    assert!(p.a.clipboard.with(|state| state.reads) < 10, "不能一直读");
}

#[tokio::test]
async fn 新会话里从没发过() {
    let mut p = sharing("新会话").await;
    p.a.copy_and_leave("新会话");
    until("到了 b", || p.b.clipboard.with(|state| state.writes) == 1).await;
    p.a.start();
    p.b.start();
    p.a.share().cursor_left();
    until("又发了一次", || {
        p.b.clipboard.with(|state| state.writes) == 2
    })
    .await;
}

#[tokio::test]
async fn 空的和太大的不发() {
    let p = sharing("空的和太大的").await;
    for content in [
        Text(String::new()),
        Png(Vec::new()),
        Text("x".repeat(LIMIT + 1)),
    ] {
        p.a.clipboard.copy(content.clone());
        p.a.share().cursor_left();
        a_while().await;
        assert!(records_of(&content).is_empty(), "不发的也不记历史");
    }
    p.a.clipboard.with(|state| {
        state.count += 1;
        state.content = None;
    });
    p.a.share().cursor_left();
    a_while().await;
    assert_eq!(p.b.clipboard.with(|state| state.writes), 0);

    let largest = Png(vec![9; LIMIT]);
    p.a.clipboard.copy(largest.clone());
    p.a.share().cursor_left();
    until("正好 10 MiB 的能过去", || {
        p.b.clipboard
            .with(|state| state.content.as_ref() == Some(&largest))
    })
    .await;
}

#[tokio::test]
async fn 读剪贴板出错后下次还会再试() {
    let p = sharing("读出错").await;
    p.a.clipboard.with(|state| state.failing_reads = 1);
    p.a.copy_and_leave("读出错");
    until("读过一次", || {
        p.a.clipboard.with(|state| state.reads) == 1
    })
    .await;
    a_while().await;
    assert_eq!(p.b.clipboard.text(), None);
    p.a.share().cursor_left();
    until("第二次成功", || p.b.clipboard.text().is_some()).await;
}

#[tokio::test]
async fn 剪贴板很慢时离开也立刻返回() {
    let p = sharing("剪贴板很慢").await;
    p.a.clipboard
        .with(|state| state.delay = Duration::from_millis(100));
    let start = Instant::now();
    p.a.copy_and_leave("剪贴板很慢");
    p.a.share().cursor_left();
    p.a.share().send(Vec::new());
    p.a.share().drop_here(Vec::new());
    assert!(start.elapsed() < Duration::from_millis(50));
    until("还是到了", || p.b.clipboard.text().is_some()).await;

    let here = std::thread::current().id();
    for machine in [&p.a, &p.b] {
        let threads = machine.clipboard.with(|state| state.threads.clone());
        assert!(!threads.is_empty() && !threads.contains(&here));
    }
}

#[tokio::test]
async fn 连着离开时最后到的是最新的() {
    let p = sharing("连着离开").await;
    p.a.clipboard
        .with(|state| state.delay = Duration::from_millis(20));
    for n in 0..20 {
        p.a.copy_and_leave(&format!("连着离开 {n}"));
        tokio::time::sleep(Duration::from_millis(7)).await;
    }
    until("最新的到了", || {
        p.b.clipboard.text().as_deref() == Some("连着离开 19")
    })
    .await;
    a_while().await;
    assert_eq!(p.b.clipboard.text().as_deref(), Some("连着离开 19"));
}

#[tokio::test]
async fn 一条流卡住时后来的文字照样写进去() {
    let mut p = connected("一条卡住").await;
    p.b.start();
    let offer = file_offer(2, "卡住.bin", 100);
    let _stuck = [
        stream(&p.a.main, &[text_offer(1, 100)]).await,
        stream(&p.a.main, &[offer.into(), chunk(b"abc")]).await,
    ];
    until("卡住的文件已经开始收", || {
        p.b.transfers.has_active()
    })
    .await;
    let data = "照样".as_bytes();
    let later = stream(&p.a.main, &[text_offer(3, data.len()), chunk(data)]).await;
    finish(later).await;
    until("后来的写进去了", || {
        p.b.clipboard.text().as_deref() == Some("照样")
    })
    .await;
}

#[tokio::test]
async fn 迟到的旧内容不盖掉新的() {
    let mut p = connected("迟到的旧内容").await;
    p.b.start();
    let mut old = stream(&p.a.main, &[text_offer(1, 3)]).await;
    // 先让对端认出旧的，再开新的。
    until("旧的已经到了", || {
        !p.b.clipboard.with(|state| state.threads.is_empty())
    })
    .await;
    a_while().await;
    finish(stream(&p.a.main, &[text_offer(2, 3), chunk(b"new")]).await).await;
    until("新的写进去了", || {
        p.b.clipboard.text().as_deref() == Some("new")
    })
    .await;
    old.send(&chunk(b"old")).await.unwrap();
    finish(old).await;
    a_while().await;
    assert_eq!(p.b.clipboard.text().as_deref(), Some("new"));
    assert!(records_of(&Text("old".into())).is_empty());
}

#[tokio::test]
async fn 新的还没收完时旧的也不写() {
    let mut p = connected("新的还没收完").await;
    p.b.start();
    let mut old = stream(&p.a.main, &[text_offer(1, 3)]).await;
    a_while().await;
    let mut new = stream(&p.a.main, &[text_offer(2, 3)]).await;
    a_while().await;
    old.send(&chunk(b"old")).await.unwrap();
    finish(old).await;
    a_while().await;
    assert_eq!(p.b.clipboard.text(), None);
    new.send(&chunk(b"new")).await.unwrap();
    finish(new).await;
    until("新的写进去了", || p.b.clipboard.text().is_some()).await;
}

#[tokio::test]
async fn 不盖掉用户在本机新复制的() {
    let mut p = connected("用户新复制的").await;
    p.b.start();
    for (copy, leave_before_arrival) in [(1, false), (2, true)] {
        let mut late = stream(&p.a.main, &[text_offer(copy, 4)]).await;
        a_while().await;
        p.b.clipboard.copy_text("用户新复制的");
        if leave_before_arrival {
            // 已经发出去的也还是用户自己的，不能当成是我们写进去的。
            p.b.share().cursor_left();
            a_while().await;
        }
        late.send(&chunk(b"late")).await.unwrap();
        finish(late).await;
        a_while().await;
        assert_eq!(p.b.clipboard.text().as_deref(), Some("用户新复制的"));
    }
    // 之后对端再复制的照样能写。
    finish(stream(&p.a.main, &[text_offer(3, 4), chunk(b"next")]).await).await;
    until("之后的能写", || {
        p.b.clipboard.text().as_deref() == Some("next")
    })
    .await;
}

#[tokio::test]
async fn 不完整或不合规的内容一律丢掉() {
    let mut p = connected("不合规的内容").await;
    p.b.start();
    let ping = Msg::from(Ping { seq: 1, t0: 1 });
    let bad: &[&[Msg]] = &[
        &[text_offer(1, 5), chunk(b"four")],
        &[text_offer(1, 3), chunk(b"four")],
        &[text_offer(1, 4), chunk(b"four"), chunk(b"!")],
        &[text_offer(1, 4), chunk(b"four"), chunk(b"")],
        &[text_offer(1, 4), chunk(b"fo"), ping.clone(), chunk(b"ur")],
        &[text_offer(1, 4), chunk(b"four"), text_offer(1, 4)],
        &[text_offer(1, 4), chunk(&[b'a', 0xff, 0xfe, b'b'])],
        &[text_offer(1, LIMIT + 1)],
        &[text_offer(1, u32::MAX as usize), chunk(b"four")],
        &[ping],
        &[chunk(b"four")],
    ];
    for msgs in bad {
        let mut stream = p.a.main.open_msg_stream().await.unwrap();
        for msg in *msgs {
            // 对端发现不对就不收了，后面的发不出去也正常。
            let _ = stream.send(msg).await;
        }
        finish(stream).await;
    }
    let mut abandoned = stream(&p.a.main, &[text_offer(1, 4), chunk(b"four")]).await;
    abandoned.reset();
    a_while().await;
    assert_eq!(p.b.clipboard.with(|state| state.writes), 0);

    finish(stream(&p.a.main, &[text_offer(2, 4), chunk(b"good")]).await).await;
    until("之后还能收", || p.b.clipboard.text().is_some()).await;
}

#[tokio::test]
async fn 声称超过上限的发全了也不收() {
    let mut p = connected("声称超过上限").await;
    p.b.start();
    for (copy, size) in [(1, LIMIT + 1), (2, LIMIT)] {
        let mut stream = stream(&p.a.main, &[text_offer(copy, size)]).await;
        for part in vec![b'a'; size].chunks(MIB) {
            let _ = stream.send(&chunk(part)).await;
        }
        finish(stream).await;
    }
    until("正好 10 MiB 的收下了", || {
        p.b.clipboard.text().is_some()
    })
    .await;
    assert_eq!(p.b.clipboard.with(|state| state.writes), 1);
}

#[tokio::test]
async fn 同时在收的内容总量有上限() {
    let mut p = connected("总量上限").await;
    p.b.start();
    let mut stuck = Vec::new();
    for _ in 0..20 {
        stuck.push(stream(&p.a.main, &[text_offer(1, LIMIT)]).await);
    }
    // 被拒收的流写不进去；没有拒收的只是排在发送缓冲里。
    let mut refused = 0;
    a_while().await;
    for stream in &mut stuck {
        refused += u32::from(stream.send(&chunk(b"x")).await.is_err());
    }
    assert_eq!(refused, 14, "只留得下 6 份 10 MiB 的");
}

#[tokio::test]
async fn 写剪贴板出错时不记历史也不影响下一次() {
    let p = sharing("写出错").await;
    p.b.clipboard.with(|state| state.failing_writes = 1);
    p.a.copy_and_leave("写出错：第一次");
    until("试过一次", || {
        p.b.clipboard.with(|state| state.failing_writes) == 0
    })
    .await;
    p.a.copy_and_leave("写出错：第二次");
    until("第二次成功", || p.b.clipboard.text().is_some()).await;
    assert_eq!(records_of(&Text("写出错：第一次".into())), [false]);
}

#[tokio::test]
async fn 剪贴板坏了文件照样算收完() {
    let p = sharing("剪贴板坏了").await;
    p.b.clipboard.with(|state| state.failing_writes = 1);
    p.a.share().send(vec![p.dir.file("一.txt", b"1")]);
    assert_eq!(phases(&p.b.settled(1).await), [Phase::Done]);
    assert_eq!(p.b.received(), ["一.txt"]);
}

#[tokio::test]
async fn 会话停下后不再写剪贴板() {
    let mut p = connected("停下后不写").await;
    p.b.clipboard
        .with(|state| state.delay = Duration::from_millis(300));
    p.b.start();
    let msgs = [text_offer(1, 4), chunk(b"late")];
    finish(stream(&p.a.main, &msgs).await).await;
    // 这时开头还在登记，内容排在后面。
    a_while().await;
    p.b.stop();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(p.b.clipboard.with(|state| state.writes), 0);
}

#[tokio::test]
async fn 发出去的流格式和约定的一样() {
    let mut p = connected("流的格式").await;
    p.a.start();
    let data = pattern(600_000, 7);
    p.a.clipboard.copy(ClipboardContent::Png(data.clone()));
    p.a.share().cursor_left();
    let mut stream = soon(p.b.main.accept_msg_stream()).await.unwrap();
    let head = soon(stream.recv()).await.unwrap().unwrap();
    let format = ClipboardFormat::Png;
    assert_eq!(
        head,
        Msg::from(ClipboardOffer {
            copy: 1,
            format,
            size: 600_000
        })
    );
    let mut received = Vec::new();
    let mut sizes = Vec::new();
    while let Some(msg) = soon(stream.recv()).await.unwrap() {
        let Msg::Chunk(chunk) = msg else {
            panic!("夹着别的消息");
        };
        sizes.push(chunk.data.len());
        received.extend(chunk.data);
    }
    assert_eq!(sizes, [256 * 1024, 256 * 1024, 600_000 - 512 * 1024]);
    assert!(received == data);
}
