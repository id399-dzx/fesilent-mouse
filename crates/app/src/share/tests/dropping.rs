//! 拖放来的文件放到松手的地方。

use std::fs;

use super::*;

/// 对端发来一个拖放的文件：开头和内容都发了，结束的事在后台等。
/// 故意填上编号：是不是拖放只看 `dropped`。
async fn dropped_file(conn: &Conn, name: &str, id: Uuid) {
    let offer = FileOffer {
        id,
        dropped: true,
        ..file_offer(1, name, 1)
    };
    let stream = stream(conn, &[offer.into(), chunk(b"x")]).await;
    tokio::spawn(finish(stream));
}

#[tokio::test]
async fn 先松手后到的文件放进落点并带着序号() {
    let p = sharing("先松手").await;
    let folder = p.dir.path().join("落点");
    fs::create_dir_all(&folder).unwrap();
    let target = p.b.drag.aim(&folder);
    let ids = [(); 3].map(|()| Uuid::new_v4());
    p.b.share().drop_here(ids.to_vec());
    a_while().await;
    // 用户马上移走了光标，落点还是松手时的那个。
    p.b.drag.aim(p.dir.path());
    let files = ["零.txt", "一.txt", "二.txt"].map(|name| p.dir.file(name, name.as_bytes()));
    p.a.share()
        .send_dropped(files.into_iter().zip(ids).collect());
    until("三个都摆好", || {
        p.b.drag.with(|state| state.placed.len()) == 3
    })
    .await;

    let mut placed = p.b.drag.with(|state| state.placed.clone());
    placed.sort_by_key(|(_, _, index)| *index);
    let expected = ["零.txt", "一.txt", "二.txt"];
    for (index, name) in expected.into_iter().enumerate() {
        assert_eq!(placed[index], (folder.join(name), target.clone(), index));
        assert_eq!(fs::read(folder.join(name)).unwrap(), name.as_bytes());
    }
    assert_eq!(names_in(&folder).len(), 3, "没有留下临时文件");
    assert!(p.b.received().is_empty());
    a_while().await;
    assert_eq!(p.b.clipboard.with(|state| state.writes), 0);
    assert_eq!(phases(&p.a.settled(3).await), [Phase::Done; 3]);
}

#[tokio::test]
async fn 文件先到就等落点而且先不读数据() {
    let mut p = connected("文件先到").await;
    p.b.start();
    let folder = p.dir.path().join("落点");
    fs::create_dir_all(&folder).unwrap();
    p.b.drag.aim(&folder);
    p.b.drag
        .with(|state| state.delay = Duration::from_millis(300));
    let id = Uuid::new_v4();
    let data = pattern(4 * MIB, 0);
    let size = data.len() as u64;
    let offer = FileOffer {
        id,
        dropped: true,
        ..file_offer(0, "先到.bin", size)
    };
    let mut stream = stream(&p.a.main, &[offer.into()]).await;
    let sending = tokio::spawn(async move {
        for part in data.chunks(MIB) {
            stream.send(&chunk(part)).await.unwrap();
        }
        stream.finish().await.unwrap();
    });
    until("开始收", || p.b.transfers.has_active()).await;
    p.b.share().drop_here(vec![Uuid::new_v4(), id]);
    a_while().await;
    assert_eq!(p.b.only().transferred, 0);
    assert!(!sending.is_finished(), "流量窗口没有放开，发不完");
    soon(sending).await.unwrap();
    until("摆好", || p.b.drag.with(|state| state.placed.len()) == 1).await;
    let (path, _, index) = p.b.drag.with(|state| state.placed[0].clone());
    assert_eq!((path, index), (folder.join("先到.bin"), 1));
}

#[tokio::test]
async fn 没有落点就放进接收目录() {
    let mut p = connected("没有落点").await;
    p.b.start();
    let id = Uuid::new_v4();
    let start = Instant::now();
    dropped_file(&p.a.main, "没人松手.txt", Uuid::new_v4()).await;
    p.b.share().drop_here(vec![id]);
    dropped_file(&p.a.main, "落点不是文件夹.txt", id).await;
    until("知道没有落点就不等了", || {
        p.b.received() == ["落点不是文件夹.txt"]
    })
    .await;
    assert!(start.elapsed() < Duration::from_secs(2));
    p.b.settled(2).await;
    assert!(start.elapsed() >= Duration::from_secs(3));
    assert_eq!(p.b.received(), ["没人松手.txt", "落点不是文件夹.txt"]);
    a_while().await;
    assert!(p.b.drag.with(|state| state.placed.is_empty()));
    assert_eq!(p.b.clipboard.with(|state| state.writes), 0);
}

#[tokio::test]
async fn 拖放来的不算一次复制() {
    let mut p = connected("拖放不算复制").await;
    p.b.start();
    let mut text = stream(&p.a.main, &[text_offer(1, 4)]).await;
    a_while().await;
    let id = Uuid::new_v4();
    p.b.share().drop_here(vec![id]);
    dropped_file(&p.a.main, "拖来的.txt", id).await;
    p.b.settled(1).await;
    a_while().await;
    assert!(p.b.clipboard.files().is_empty());
    text.send(&chunk(b"text")).await.unwrap();
    finish(text).await;
    until("文字照样写进去", || p.b.clipboard.text().is_some()).await;
}
