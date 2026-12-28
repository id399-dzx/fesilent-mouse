//! 传输列表本身的规则；全部用暂停的时钟，不真的等。

use tokio::time::{advance, sleep};

use super::super::Dir;
use super::super::failure::Failure;
use super::super::transfers::Ticket;
use super::*;

fn list() -> &'static Transfers {
    Box::leak(Box::new(Transfers::new()))
}

fn begin(list: &'static Transfers, total: u64) -> Ticket {
    list.begin("名.txt".into(), Dir::Incoming, total)
}

async fn end(ticket: &Ticket, result: Result<(), Failure>) {
    ticket.run(async { result }).await;
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[tokio::test(start_paused = true)]
async fn 编号从一开始并按开始的先后() {
    // 主程序里就是这样放着的。
    static LIST: Transfers = Transfers::new();
    let list = &LIST;
    assert!(!list.has_active() && list.list().is_empty());
    let tickets = [begin(list, 1), begin(list, 1), begin(list, 1)];
    end(&tickets[1], Ok(())).await;
    let ids: Vec<_> = list.list().iter().map(|t| t.id).collect();
    assert_eq!(ids, [1, 2, 3]);
    assert!(list.has_active());
    assert_eq!(
        phases(&list.list()),
        [Phase::Running, Phase::Done, Phase::Running]
    );
}

#[tokio::test(start_paused = true)]
async fn 结束的状态不再变() {
    let list = list();
    let ticket = begin(list, 10);
    list.cancel(1);
    ticket.advance(5);
    end(&ticket, Ok(())).await;
    drop(ticket);
    list.decide(1, true);
    let only = &list.list()[0];
    assert_eq!(
        (only.phase, only.transferred, only.error),
        (Phase::Cancelled, 0, None)
    );

    let ticket = begin(list, 10);
    end(&ticket, Ok(())).await;
    list.cancel(2);
    drop(ticket);
    assert_eq!(list.list()[1].phase, Phase::Done);
    assert!(!list.has_active());
}

#[tokio::test(start_paused = true)]
async fn 任务被丢掉时自动变成取消() {
    let list = list();
    drop(begin(list, 1));
    assert_eq!(phases(&list.list()), [Phase::Cancelled]);
}

#[tokio::test(start_paused = true)]
async fn 用户取消会马上打断正在做的事() {
    let list = list();
    let ticket = begin(list, 1);
    let (result, ()) = tokio::join!(ticket.run(std::future::pending::<Result<(), _>>()), async {
        sleep(ms(10)).await;
        list.cancel(1);
    });
    assert!(result.is_none());
}

#[tokio::test(start_paused = true)]
async fn 只留最近结束的十条() {
    let list = list();
    let running = begin(list, 1);
    for _ in 0..10 {
        drop(begin(list, 1));
    }
    assert_eq!(list.list().len(), 11);
    assert_eq!(list.recent()[0].id, 11);
    let late = begin(list, 1);
    drop(begin(list, 1));
    assert_eq!(list.recent()[0].id, 13, "第 11 条结束时换成新的");
    drop(late);
    let recent: Vec<_> = list.recent().iter().map(|t| t.id).collect();
    assert_eq!(recent, [12, 13, 11, 10, 9, 8, 7, 6, 5, 4], "按结束的先后");
    let all: Vec<_> = list.list().iter().map(|t| t.id).collect();
    assert_eq!(all, [1, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13]);
    drop(running);
}

#[tokio::test(start_paused = true)]
async fn 速度和剩余时间() {
    let list = list();
    let ticket = begin(list, 10_000);
    let now = || list.list().remove(0);
    // 排队的时间不能拉低速度。
    advance(ms(5000)).await;
    ticket.advance(1000);
    assert_eq!(
        (now().rate_bps, now().eta_secs),
        (0.0, None),
        "还不知道速度"
    );
    advance(ms(199)).await;
    ticket.advance(100);
    assert_eq!(now().rate_bps, 0.0, "隔得太近不取样");
    advance(ms(301)).await;
    ticket.advance(900);
    assert_eq!(now().rate_bps, 2000.0, "第一次取样直接用");
    assert_eq!(now().eta_secs, Some(4));
    advance(ms(500)).await;
    ticket.advance(500);
    let rate = now().rate_bps;
    assert!(
        (rate - (0.3 * 1000.0 + 0.7 * 2000.0)).abs() < 1e-6,
        "{rate}"
    );
    assert_eq!(now().eta_secs, Some(4), "7500 / 1700 = 4.41");
    assert_eq!(now().secs, 6);
    end(&ticket, Ok(())).await;
    advance(ms(5000)).await;
    let ended = now();
    assert_eq!((ended.rate_bps, ended.eta_secs, ended.secs), (0.0, None, 6));
}

#[tokio::test(start_paused = true)]
async fn 收了几成按总字节数算() {
    let list = list();
    assert_eq!(list.receive_progress(), None);
    let _sending = list.begin("发.txt".into(), Dir::Outgoing, 100);
    assert_eq!(list.receive_progress(), None, "发送的不算");
    let empty = begin(list, 0);
    assert_eq!(list.receive_progress(), Some(0.0));
    let half = begin(list, 99);
    half.advance(50);
    assert_eq!(list.receive_progress(), Some(0.5));
    let huge = [begin(list, u64::MAX), begin(list, u64::MAX)];
    assert!(list.receive_progress().is_some_and(|share| share < 0.01));
    drop((empty, half, huge));
    assert_eq!(list.receive_progress(), None);
}

#[tokio::test(start_paused = true)]
async fn 等确认的时间不算进用时() {
    let list = list();
    let ticket = begin(list, 5);
    assert!(!list.take_show_request());
    let (approved, ()) = tokio::join!(ticket.confirm(), async {
        sleep(ms(90_000)).await;
        assert_eq!(list.list()[0].phase, Phase::Asking);
        assert_eq!(list.list()[0].secs, 0);
        assert!(list.has_active());
        assert!(list.take_show_request() && !list.take_show_request());
        list.decide(1, true);
    });
    approved.unwrap();
    assert_eq!(list.list()[0].phase, Phase::Running);
    advance(ms(2000)).await;
    assert_eq!(list.list()[0].secs, 2);
    list.decide(1, false);
    assert_eq!(
        list.list()[0].phase,
        Phase::Running,
        "已经同意了的不能再拒绝"
    );
}

#[tokio::test(start_paused = true)]
async fn 两分钟没有确认算取消() {
    let list = list();
    let ticket = begin(list, 5);
    let start = tokio::time::Instant::now();
    let done = ticket.run(async { ticket.confirm().await }).await;
    assert!(done.is_none());
    assert_eq!(start.elapsed().as_secs(), 120);
    let only = &list.list()[0];
    assert_eq!(
        (only.phase, only.error, only.secs),
        (Phase::Cancelled, None, 0)
    );
}

#[tokio::test(start_paused = true)]
async fn 各种失败的说法() {
    use std::io::{Error, ErrorKind};
    let list = list();
    let denied = Error::from(ErrorKind::PermissionDenied);
    let cases = [
        (
            denied.into(),
            Some("无法访问文件。请检查文件和接收目录的读写权限。"),
        ),
        (
            Error::from(ErrorKind::StorageFull).into(),
            Some("无法读写文件。请检查磁盘空间和接收目录后重试。"),
        ),
        (
            ms_net::NetError::Truncated.into(),
            Some("两端未能完成文件传输。请确认软件版本兼容后，重新复制文件发送。"),
        ),
        (ms_net::NetError::Stopped.into(), None),
        (Failure::Cancelled, None),
    ];
    for (failure, reason) in cases {
        end(&begin(list, 1), Err(failure)).await;
        let phase = if reason.is_some() {
            Phase::Failed
        } else {
            Phase::Cancelled
        };
        let latest = &list.recent()[0];
        assert_eq!((latest.phase, latest.error), (phase, reason));
    }
}
