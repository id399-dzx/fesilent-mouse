//! 复制来的文件：收发、改名、取消、出错、限速、大文件确认。

use std::fs;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Instant, SystemTime};

use ms_proto::Ping;

use super::super::Dir;
use super::*;

const GIB: u64 = 1024 * 1024 * 1024;
const INCOMPATIBLE: &str = "两端未能完成文件传输。请确认软件版本兼容后，重新复制文件发送。";

/// 每秒 `N` 字节的上限。
fn at_most<const N: u64>() -> Option<u64> {
    Some(N)
}

#[tokio::test(flavor = "multi_thread")]
async fn 一次复制多个文件全部收到并一起写进剪贴板() {
    let p = sharing("多个文件").await;
    let contents = [
        ("大一点.bin", pattern(3 * MIB + 17, 1)),
        ("空的.txt", Vec::new()),
        ("报告.pdf", pattern(1000, 2)),
        ("正好一段.bin", pattern(MIB, 3)),
        (".hidden", pattern(10, 4)),
        ("没有扩展名", pattern(70_000, 5)),
    ];
    let sources: Vec<_> = contents
        .iter()
        .map(|(name, data)| p.dir.file(name, data))
        .collect();
    fs::create_dir_all(&p.b.inbox).unwrap();
    fs::write(p.b.inbox.join("报告.pdf"), "早就有的").unwrap();

    p.a.clipboard.copy_files(&sources);
    p.a.share().cursor_left();
    until("整批写进对端剪贴板", || {
        p.b.clipboard.files().len() == 6
    })
    .await;

    let expected = contents.each_ref().map(|(name, _)| match *name {
        "报告.pdf" => "报告 (1).pdf",
        other => other,
    });
    let mut pasted: Vec<_> = p.b.clipboard.files();
    for (name, (_, data)) in expected.iter().zip(&contents) {
        let path = p.b.inbox.join(name);
        assert!(fs::read(&path).unwrap() == *data, "{name} 的内容不对");
        assert!(pasted.contains(&path), "剪贴板里没有 {name}");
    }
    pasted.sort();
    pasted.dedup();
    assert_eq!(pasted.len(), 6);
    assert_eq!(
        fs::read(p.b.inbox.join("报告.pdf")).unwrap(),
        "早就有的".as_bytes()
    );
    assert_eq!(p.b.received().len(), 7, "没有留下临时文件");

    let sent = p.a.settled(6).await;
    assert_eq!(phases(&sent), [Phase::Done; 6]);
    for (transfer, (name, data)) in sent.iter().zip(&contents) {
        assert_eq!(
            (transfer.name.as_str(), transfer.dir),
            (*name, Dir::Outgoing)
        );
        assert_eq!(transfer.total, data.len() as u64);
        assert_eq!(transfer.transferred, transfer.total);
    }
    let got = p.b.settled(6).await;
    assert_eq!(phases(&got), [Phase::Done; 6]);
    assert!(
        got.iter()
            .all(|t| t.dir == Dir::Incoming && t.transferred == t.total)
    );

    // 收到的文件也不会弹回去。
    p.b.share().cursor_left();
    a_while().await;
    assert_eq!(p.b.transfers.list().len(), 6);
}

#[tokio::test]
async fn 同一次复制的文件分散到达也合成一批() {
    let mut p = connected("分散到达").await;
    p.b.start();
    let address = p.b.listener.local_addr().unwrap();
    let link = soon(p.a.files.connect(address)).await.unwrap();
    let mut first = stream(&p.a.main, &[file_offer(7, "一", 1).into()]).await;
    let whole = [file_offer(7, "二", 1).into(), chunk(b"2")];
    finish(stream(&link, &whole).await).await;
    until("先收完的先写进去", || {
        p.b.clipboard.files().len() == 1
    })
    .await;
    // 中间来的旧复制、拖放，都不打断这一批。
    finish(stream(&p.a.main, &[text_offer(6, 3), chunk(b"old")]).await).await;
    let dropped = FileOffer {
        dropped: true,
        ..file_offer(9, "拖来的", 1)
    };
    let _waiting = stream(&p.a.main, &[dropped.into(), chunk(b"x")]).await;
    first.send(&chunk(b"1")).await.unwrap();
    finish(first).await;
    until("一起写进去", || p.b.clipboard.files().len() == 2).await;
    let last = [file_offer(7, "三", 1).into(), chunk(b"3")];
    finish(stream(&p.a.main, &last).await).await;
    until("后来的也加进去", || p.b.clipboard.files().len() == 3).await;
    let expected = ["二", "一", "三"].map(|name| p.b.inbox.join(name));
    assert_eq!(p.b.clipboard.files(), expected, "按收完的先后");
}

#[tokio::test]
async fn 前后两次复制的文件不混在一起() {
    let mut p = connected("两次不混").await;
    p.b.start();
    let done = [file_offer(1, "旧一", 1).into(), chunk(b"1")];
    finish(stream(&p.a.main, &done).await).await;
    until("旧的写进去了", || p.b.clipboard.files().len() == 1).await;
    let mut late = stream(&p.a.main, &[file_offer(1, "旧二", 1).into()]).await;
    let new = ["新一", "新二"].map(|name| [file_offer(2, name, 1).into(), chunk(b"n")]);
    finish(stream(&p.a.main, &new[0]).await).await;
    let expected = ["新一", "新二"].map(|name| p.b.inbox.join(name));
    until("只剩新的", || p.b.clipboard.files() == expected[..1]).await;
    late.send(&chunk(b"2")).await.unwrap();
    finish(late).await;
    p.b.settled(3).await;
    a_while().await;
    finish(stream(&p.a.main, &new[1]).await).await;
    until("还是只有新的", || p.b.clipboard.files() == expected).await;
}

#[tokio::test]
async fn 还在排队的旧文件晚到也不盖掉后复制的文字() {
    static LIMIT: AtomicU64 = AtomicU64::new(100_000);
    let mut p = connected("排队的旧文件").await;
    p.b.start();
    let mut setup = p.a.setup();
    setup.limit = || Some(LIMIT.load(Ordering::Relaxed)).filter(|rate| *rate > 0);
    p.a.start_with(setup);
    // 四个名额占满，后复制的一批只能排队。
    let data = pattern(MIB, 0);
    let busy = (0..4).map(|n| p.dir.file(&format!("{n}.bin"), &data));
    p.a.share().send(busy.collect());
    until("名额占满", || p.b.transfers.list().len() == 4).await;
    p.a.clipboard
        .copy_files(&[p.dir.file("旧文件.txt", b"old")]);
    p.a.share().cursor_left();
    until("在排队", || p.a.transfers.list().len() == 5).await;
    p.a.copy_and_leave("排队的旧文件：后复制的文字");
    until("文字先到", || p.b.clipboard.text().is_some()).await;
    assert_eq!(p.b.transfers.list().len(), 4, "旧文件还没开始");
    LIMIT.store(0, Ordering::Relaxed);
    assert_eq!(phases(&p.b.settled(5).await), [Phase::Done; 5]);
    a_while().await;
    let text = p.b.clipboard.text();
    assert_eq!(text.as_deref(), Some("排队的旧文件：后复制的文字"));
    assert!(p.b.received().contains(&"旧文件.txt".to_owned()));
}

#[tokio::test]
async fn 每次复制按读到的先后编号() {
    let mut p = connected("复制的编号").await;
    let mut setup = p.a.setup();
    setup.files = None;
    p.a.start_with(setup);
    let files = ["一", "二", "三", "拖的"].map(|name| p.dir.file(name, b"x"));
    let [one, two, three, dragged] = files;
    p.a.copy_and_leave("复制的编号");
    let mut copies = vec![next_copy(&p.b.main).await];
    p.a.clipboard.copy_files(&[one, two]);
    p.a.share().cursor_left();
    copies.extend([next_copy(&p.b.main).await, next_copy(&p.b.main).await]);
    p.a.share().send_dropped(vec![(dragged, Uuid::new_v4())]);
    copies.push(next_copy(&p.b.main).await);
    p.a.share().send(vec![three]);
    copies.push(next_copy(&p.b.main).await);
    assert_eq!(copies, [1, 2, 2, 0, 3]);
}

/// 下一条流说自己是第几次复制。
async fn next_copy(conn: &Conn) -> u64 {
    let mut stream = soon(conn.accept_msg_stream()).await.unwrap();
    match soon(stream.recv()).await.unwrap() {
        Some(Msg::ClipboardOffer(offer)) => offer.copy,
        Some(Msg::FileOffer(offer)) => offer.copy,
        other => panic!("不该来的消息：{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn 同名文件同时到也都在() {
    let mut p = connected("同名同时到").await;
    p.b.start();
    let mut streams = Vec::new();
    for n in 0..8 {
        let msgs = [file_offer(1, "同名.txt", 1).into(), chunk(&[n])];
        streams.push(stream(&p.a.main, &msgs).await);
    }
    let finishing = streams.into_iter().map(|s| tokio::spawn(finish(s)));
    for task in finishing.collect::<Vec<_>>() {
        task.await.unwrap();
    }
    p.b.settled(8).await;
    let mut contents: Vec<_> =
        p.b.received()
            .iter()
            .map(|name| fs::read(p.b.inbox.join(name)).unwrap())
            .collect();
    contents.sort();
    assert_eq!(contents, (0..8).map(|n| vec![n]).collect::<Vec<_>>());
    assert_eq!(p.b.received()[0], "同名 (1).txt");
}

#[tokio::test]
async fn 直接发的文件也写进剪贴板() {
    let p = sharing("直接发").await;
    p.a.share().send(vec![p.dir.file("直接发.txt", b"hello")]);
    until("写进剪贴板", || {
        p.b.clipboard.files() == [p.b.inbox.join("直接发.txt")]
    })
    .await;
}

#[tokio::test]
async fn 迟到的旧文件不盖掉新的() {
    let mut p = connected("迟到的旧文件").await;
    p.b.start();
    let mut old = stream(&p.a.main, &[file_offer(1, "旧.txt", 1).into()]).await;
    until("旧的开始收", || p.b.transfers.has_active()).await;
    finish(stream(&p.a.main, &[text_offer(2, 3), chunk(b"new")]).await).await;
    until("新的写进去了", || p.b.clipboard.text().is_some()).await;
    old.send(&chunk(b"x")).await.unwrap();
    finish(old).await;
    // 这时才开始的，也还是旧的那一次复制。
    let rest = [file_offer(1, "旧二.txt", 1).into(), chunk(b"y")];
    finish(stream(&p.a.main, &rest).await).await;
    p.b.settled(2).await;
    a_while().await;
    assert_eq!(p.b.clipboard.text().as_deref(), Some("new"));
    assert_eq!(p.b.received(), ["旧.txt", "旧二.txt"]);
}

#[tokio::test]
async fn 文件不盖掉用户在本机新复制的() {
    let mut p = connected("文件不盖掉用户的").await;
    p.b.start();
    let [first, second] = ["一.txt", "二.txt"].map(|name| file_offer(1, name, 1));
    finish(stream(&p.a.main, &[first.into(), chunk(b"1")]).await).await;
    until("第一个写进去了", || p.b.clipboard.files().len() == 1).await;
    p.b.clipboard.copy_text("用户复制的");
    // 按第一个文件记下的序号判断，所以在用户复制之后才开始的第二个也不能写。
    finish(stream(&p.a.main, &[second.into(), chunk(b"2")]).await).await;
    p.b.settled(2).await;
    a_while().await;
    assert_eq!(p.b.clipboard.text().as_deref(), Some("用户复制的"));
    assert_eq!(p.b.received(), ["一.txt", "二.txt"]);
}

/// 用户复制了几个文件，光标去了对端，都还没传完。
async fn copied_halfway(
    name: &str,
    files: &[&str],
    limit: fn() -> Option<u64>,
) -> (Pair, Vec<PathBuf>) {
    let mut p = connected(name).await;
    p.b.start();
    let mut setup = p.a.setup();
    setup.limit = limit;
    p.a.start_with(setup);
    let data = pattern(2 * MIB, 0);
    let files: Vec<_> = files.iter().map(|name| p.dir.file(name, &data)).collect();
    copy_files_and_leave(&p.a, &files);
    until("都开始传了", || {
        let list = p.b.transfers.list();
        list.len() == files.len() && list.iter().any(|transfer| transfer.transferred > 0)
    })
    .await;
    (p, files)
}

fn copy_files_and_leave(machine: &Machine, files: &[PathBuf]) {
    machine.clipboard.copy_files(files);
    machine.share().cursor_left();
}

#[tokio::test]
async fn 还没传完又复制同一个文件不重发() {
    static SLOW: AtomicBool = AtomicBool::new(true);
    let limit = || SLOW.load(Ordering::Relaxed).then_some(200_000);
    let (p, files) = copied_halfway("没传完又复制", &["文件.bin"], limit).await;
    for _ in 0..2 {
        copy_files_and_leave(&p.a, &files);
        a_while().await;
    }
    SLOW.store(false, Ordering::Relaxed);
    assert_eq!(phases(&p.a.settled(1).await), [Phase::Done]);
    p.b.settled(1).await;
    let got = p.b.inbox.join("文件.bin");
    until("第一份就能粘贴", || {
        p.b.clipboard.files() == [got.as_path()]
    })
    .await;
}

#[tokio::test]
async fn 还没传完但文件改过就重发() {
    static SLOW: AtomicBool = AtomicBool::new(true);
    let limit = || SLOW.load(Ordering::Relaxed).then_some(200_000);
    let (p, files) = copied_halfway("没传完但改过", &["文件.bin"], limit).await;
    // 很多软件保存时是换一个新文件，正在传的旧文件不受影响，照样传得完。
    let saved = fs::File::options().write(true).open(&files[0]).unwrap();
    let later = SystemTime::now() + Duration::from_secs(5);
    saved.set_modified(later).unwrap();
    copy_files_and_leave(&p.a, &files);
    until("又发了一份", || p.a.transfers.list().len() == 2).await;
    SLOW.store(false, Ordering::Relaxed);
    assert_eq!(phases(&p.a.settled(2).await), [Phase::Done; 2]);
}

#[tokio::test]
async fn 还没传完中间复制过别的就重发() {
    static SLOW: AtomicBool = AtomicBool::new(true);
    let limit = || SLOW.load(Ordering::Relaxed).then_some(200_000);
    let (p, files) = copied_halfway("没传完复制过别的", &["文件.bin"], limit).await;
    p.a.copy_and_leave("没传完复制过别的");
    until("文字先到", || p.b.clipboard.text().is_some()).await;
    copy_files_and_leave(&p.a, &files);
    SLOW.store(false, Ordering::Relaxed);
    until("最后复制的是文件", || {
        p.b.clipboard.files().len() == 1
    })
    .await;
}

#[tokio::test]
async fn 有一个没传成时又复制就全部重发() {
    static SLOW: AtomicBool = AtomicBool::new(true);
    let limit = || SLOW.load(Ordering::Relaxed).then_some(200_000);
    let (p, files) = copied_halfway("有一个没传成", &["一.bin", "二.bin"], limit).await;
    p.a.transfers.cancel(p.a.transfers.list()[0].id);
    copy_files_and_leave(&p.a, &files);
    SLOW.store(false, Ordering::Relaxed);
    until("两个都到了", || p.b.clipboard.files().len() == 2).await;
}

/// 一个正在慢慢发的文件：两边都已经开始、都还没完。
async fn halfway(name: &str) -> Pair {
    let mut p = connected(name).await;
    p.b.start();
    let mut setup = p.a.setup();
    setup.limit = at_most::<{ 200 * 1024 }>;
    p.a.start_with(setup);
    p.a.share()
        .send(vec![p.dir.file("慢慢发.bin", &pattern(20 * MIB, 0))]);
    until("收到一部分", || {
        p.b.transfers
            .list()
            .first()
            .is_some_and(|t| t.transferred > 0)
    })
    .await;
    assert_eq!(p.b.received().len(), 1, "正在写临时文件");
    p
}

#[tokio::test]
async fn 任何一方取消两边都算取消() {
    for sender_cancels in [true, false] {
        let p = halfway(&format!("取消 {sender_cancels}")).await;
        let (canceller, other) = match sender_cancels {
            true => (&p.a, &p.b),
            false => (&p.b, &p.a),
        };
        canceller.transfers.cancel(canceller.only().id);
        assert_eq!(canceller.only().phase, Phase::Cancelled, "点了就停");
        for transfer in other.settled(1).await {
            assert_eq!(transfer.phase, Phase::Cancelled);
            assert_eq!(transfer.error, None);
        }
        until("临时文件删掉", || p.b.received().is_empty()).await;
        assert!(p.b.clipboard.files().is_empty());
    }
}

#[tokio::test]
async fn 对端一个字节都不读时取消也立刻停() {
    // 流量窗口满了以后，发送方会卡在一段中间。
    let mut p = connected("卡住时取消").await;
    let mut setup = p.a.setup();
    setup.files = None;
    p.a.start_with(setup);
    p.a.share()
        .send(vec![p.dir.file("卡住.bin", &pattern(8 * MIB, 0))]);
    let mut stream = soon(p.b.main.accept_msg_stream()).await.unwrap();
    soon(stream.recv()).await.unwrap();
    a_while().await;
    p.a.transfers.cancel(p.a.only().id);
    let error = soon(async {
        loop {
            match stream.recv().await {
                Ok(Some(_)) => {}
                Ok(None) => panic!("没发完却正常结束了"),
                Err(error) => return error,
            }
        }
    });
    assert!(error.await.stopped_by_peer());
}

#[tokio::test]
async fn 丢掉一边以后两边都没有还在进行的() {
    for sender_leaves in [true, false] {
        let mut p = halfway(&format!("丢掉一边 {sender_leaves}")).await;
        let (gone, left) = match sender_leaves {
            true => (&mut p.a, &mut p.b),
            false => (&mut p.b, &mut p.a),
        };
        gone.stop();
        gone.main.close();
        // 上层看到主连接断了，会把这一头的也丢掉。
        soon(left.main.wait_closed()).await;
        left.stop();
        for machine in [&p.a, &p.b] {
            machine.settled(1).await;
            assert_ne!(machine.only().phase, Phase::Done);
        }
        until("临时文件删掉", || p.b.received().is_empty()).await;
    }
}

#[tokio::test]
async fn 只丢掉发的一边对端也不会当成收完() {
    let mut p = halfway("只丢掉发的一边").await;
    p.a.stop();
    p.b.settled(1).await;
    assert_ne!(p.b.only().phase, Phase::Done);
    until("临时文件删掉", || p.b.received().is_empty()).await;
}

#[tokio::test]
async fn 发不了的文件各有说法() {
    let p = sharing("发不了的").await;
    let folder = p.dir.path().join("文件夹");
    fs::create_dir_all(&folder).unwrap();
    let missing = p.dir.path().join("没有这个");
    let good = p.dir.file("好的.txt", b"ok");
    p.a.share().send(vec![folder, missing, good]);
    let list = p.a.settled(3).await;
    assert_eq!(phases(&list), [Phase::Failed, Phase::Failed, Phase::Done]);
    assert_eq!(
        list[0].error,
        Some("暂不支持直接复制文件夹。请先将文件夹压缩为 ZIP，再复制发送。")
    );
    assert_eq!(
        list[1].error,
        Some("文件或目录已被移动。请重新选择文件后复制发送。")
    );
    assert_eq!(p.b.transfers.list().len(), 1, "发不了的不该惊动对端");
}

#[tokio::test]
async fn 发送时文件变大或变小算失败() {
    for new_size in [3 * MIB, MIB] {
        let mut p = connected(&format!("发送时改成 {new_size}")).await;
        p.b.start();
        let mut setup = p.a.setup();
        setup.limit = at_most::<{ 8 * 1024 * 1024 }>;
        p.a.start_with(setup);
        let path = p.dir.file("在改.bin", &pattern(2 * MIB, 0));
        p.a.share().send(vec![path.clone()]);
        until("开始收", || p.b.transfers.has_active()).await;
        let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(new_size as u64).unwrap();
        let sent = p.a.settled(1).await;
        assert_eq!(sent[0].phase, Phase::Failed);
        assert_eq!(
            sent[0].error,
            Some("源文件在发送期间被修改。请等待保存完成，再重新复制发送。")
        );
        p.b.settled(1).await;
        assert_eq!(p.b.only().phase, Phase::Cancelled, "对端看到的是放弃");
        assert!(p.b.received().is_empty());
    }
}

#[tokio::test]
async fn 不合规的文件流不留下任何东西() {
    let mut p = connected("不合规的文件").await;
    p.b.start();
    let ping = Msg::from(Ping { seq: 1, t0: 1 });
    let bad: Vec<Vec<Msg>> = vec![
        vec![file_offer(1, "多.txt", 3).into(), chunk(b"four")],
        vec![
            file_offer(1, "多一段.txt", 4).into(),
            chunk(b"four"),
            chunk(b"!"),
        ],
        vec![file_offer(1, "少.txt", 5).into(), chunk(b"four")],
        vec![file_offer(1, "超大.txt", u64::MAX).into(), chunk(b"four")],
        vec![file_offer(1, "零.txt", 0).into(), chunk(b"")],
        vec![
            file_offer(1, "夹着.txt", 4).into(),
            chunk(b"fo"),
            ping,
            chunk(b"ur"),
        ],
        vec![file_offer(1, "../../逃出去.txt", 5).into(), chunk(b"four")],
    ];
    let count = bad.len();
    for msgs in bad {
        let mut stream = p.a.main.open_msg_stream().await.unwrap();
        for msg in &msgs {
            let _ = stream.send(msg).await;
        }
        finish(stream).await;
    }
    for transfer in p.b.settled(count).await {
        assert_eq!(transfer.phase, Phase::Failed, "{}", transfer.name);
        assert_eq!(transfer.error, Some(INCOMPATIBLE), "{}", transfer.name);
    }
    assert!(p.b.received().is_empty());
    assert!(p.b.clipboard.files().is_empty());
    assert_eq!(names_in(p.dir.path()), ["b 收到的"]);
}

#[tokio::test]
async fn 不可信的名字出不了接收目录() {
    let mut p = connected("不可信的名字").await;
    p.b.start();
    let names = [
        "../逃出去.txt",
        "/etc/passwd",
        "..\\..\\x",
        "con.txt",
        "..",
        "",
    ];
    for name in names {
        let msgs = [file_offer(1, name, 1).into(), chunk(b"x")];
        finish(stream(&p.a.main, &msgs).await).await;
    }
    let list = p.b.settled(names.len()).await;
    assert_eq!(phases(&list), [Phase::Done; 6]);
    let expected = [
        ".._.._x",
        ".._逃出去.txt",
        "_con.txt",
        "_etc_passwd",
        "file",
        "file (1)",
    ];
    assert_eq!(p.b.received(), expected);
    assert_eq!(names_in(p.dir.path()), ["b 收到的"]);
}

#[tokio::test]
async fn 接收目录建不出来时说得清() {
    let mut p = connected("目录建不出来").await;
    fs::write(&p.b.inbox, "这里是一个文件，不是目录").unwrap();
    p.b.start();
    let msgs = [file_offer(1, "x.txt", 1).into(), chunk(b"x")];
    let mut stream = p.a.main.open_msg_stream().await.unwrap();
    for msg in &msgs {
        let _ = stream.send(msg).await;
    }
    finish(stream).await;
    let list = p.b.settled(1).await;
    let reason = "无法读写文件。请检查磁盘空间和接收目录后重试。";
    assert_eq!(list[0].error, Some(reason));
}

#[tokio::test]
async fn 连接断了的说法() {
    let mut p = connected("连接断了").await;
    p.b.start();
    let _stream = stream(&p.a.main, &[file_offer(1, "x.txt", 1).into()]).await;
    until("开始收", || p.b.transfers.has_active()).await;
    p.a.main.close();
    let list = p.b.settled(1).await;
    let reason = "与对端的连接已中断。检查网络后，请重新复制文件发送。";
    assert_eq!(list[0].error, Some(reason));
    assert!(p.b.received().is_empty());
}

#[tokio::test]
async fn 最多同时发四个() {
    let mut p = connected("最多四个").await;
    let mut setup = p.a.setup();
    setup.files = None;
    p.a.start_with(setup);
    // 比流量窗口大，对端不读就发不完。
    let data = pattern(2 * MIB, 0);
    let paths = (0..6).map(|n| p.dir.file(&format!("{n}.bin"), &data));
    p.a.share().send(paths.collect());
    assert_eq!(p.a.transfers.list().len(), 6, "一开始就全部列出来");
    let mut streams = Vec::new();
    for _ in 0..4 {
        streams.push(soon(p.b.main.accept_msg_stream()).await.unwrap());
    }
    let mut fifth = Box::pin(p.b.main.accept_msg_stream());
    let early = tokio::time::timeout(Duration::from_millis(200), &mut fifth).await;
    assert!(early.is_err(), "前四个没完，第五个就来了");
    // 排着队的时候，剪贴板不受影响。
    p.a.copy_and_leave("最多同时发四个");
    let mut text = soon(&mut fifth).await.unwrap();
    let head = soon(text.recv()).await.unwrap();
    assert!(matches!(head, Some(Msg::ClipboardOffer(_))), "{head:?}");
    drop(streams.pop());
    let mut fifth = soon(p.b.main.accept_msg_stream()).await.unwrap();
    let head = soon(fifth.recv()).await.unwrap();
    assert!(matches!(head, Some(Msg::FileOffer(_))), "{head:?}");
}

#[tokio::test]
async fn 限速时总用时符合速度() {
    let mut p = connected("限速").await;
    p.b.start();
    let mut setup = p.a.setup();
    setup.limit = at_most::<{ 1024 * 1024 }>;
    p.a.start_with(setup);
    let paths = (0..4).map(|n| p.dir.file(&format!("{n}.bin"), &pattern(MIB / 4, n)));
    let start = Instant::now();
    p.a.share().send(paths.collect());
    let list = p.a.settled(4).await;
    let secs = start.elapsed().as_secs_f64();
    assert_eq!(phases(&list), [Phase::Done; 4]);
    // 四个文件合起来 1 MiB，每秒 1 MiB；开头几段不用等，所以下限放宽一些。
    assert!((0.7..3.0).contains(&secs), "用了 {secs} 秒");
}

#[tokio::test]
async fn 不限速以后马上恢复() {
    static LIMIT: AtomicU64 = AtomicU64::new(10_000);
    let mut p = connected("恢复速度").await;
    p.b.start();
    let mut setup = p.a.setup();
    setup.limit = || Some(LIMIT.load(Ordering::Relaxed)).filter(|rate| *rate > 0);
    p.a.start_with(setup);
    let path = p.dir.file("恢复.bin", &pattern(4 * MIB, 0));
    p.a.share().send(vec![path]);
    until("开始收", || p.b.transfers.has_active()).await;
    a_while().await;
    let slow = p.a.only();
    assert!(slow.transferred <= 128 * 1024, "{slow:?}");
    LIMIT.store(0, Ordering::Relaxed);
    // 按原来的速度下一段还要等 6 秒多。
    let start = Instant::now();
    p.a.settled(1).await;
    assert_eq!(p.a.only().phase, Phase::Done);
    assert!(start.elapsed() < Duration::from_secs(4));
}

#[tokio::test]
async fn 大文件先等确认() {
    let mut p = connected("大文件").await;
    p.a.start();
    // 正好 1 GiB 的不用问。
    p.a.share().send(vec![p.dir.sparse("一 GiB.bin", GIB)]);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(p.a.only().phase, Phase::Running);
    assert!(!p.a.transfers.take_show_request());
    p.a.transfers.cancel(1);

    let big = p.dir.sparse("更大.bin", GIB + 1);
    p.a.share()
        .send(vec![big.clone(), big.clone(), big.clone(), big]);
    let waiting = || {
        let list = p.a.transfers.list();
        list.iter().filter(|t| t.phase == Phase::Asking).count()
    };
    until("都在等确认", || waiting() == 4).await;
    assert!(p.a.transfers.take_show_request());
    assert!(!p.a.transfers.take_show_request(), "读一次就清掉");
    let first =
        p.a.transfers
            .list()
            .iter()
            .find(|t| t.phase == Phase::Asking)
            .unwrap()
            .clone();
    assert_eq!(
        (first.total, first.secs, first.eta_secs),
        (GIB + 1, 0, None)
    );

    // 等确认的不占名额。
    p.a.share().send(vec![p.dir.file("小的.txt", b"x")]);
    let mut small = soon(async {
        loop {
            let mut stream = p.b.main.accept_msg_stream().await.unwrap();
            if let Ok(Some(Msg::FileOffer(offer))) = stream.recv().await
                && offer.name == "小的.txt"
            {
                return stream;
            }
        }
    })
    .await;
    while let Ok(Some(_)) = small.recv().await {}

    p.a.transfers.decide(first.id, false);
    p.a.transfers.decide(first.id + 1, true);
    p.a.transfers.cancel(first.id + 2);
    let phase = |id| {
        let list = p.a.transfers.list();
        list.iter().find(|t| t.id == id).map(|t| t.phase)
    };
    assert_eq!(phase(first.id), Some(Phase::Cancelled));
    assert_eq!(phase(first.id + 1), Some(Phase::Running));
    assert_eq!(phase(first.id + 2), Some(Phase::Cancelled));
    assert_eq!(phase(first.id + 3), Some(Phase::Asking));
    let mut approved = soon(p.b.main.accept_msg_stream()).await.unwrap();
    let head = soon(approved.recv()).await.unwrap();
    assert!(matches!(head, Some(Msg::FileOffer(offer)) if offer.size == GIB + 1));
}
