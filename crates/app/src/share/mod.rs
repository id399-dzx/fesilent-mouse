//! 两台电脑之间的剪贴板与文件。

mod board;
mod disk;
mod failure;
mod landing;
mod link;
mod pace;
mod recv;
mod send;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
mod transfers;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use ms_net::{Conn, Endpoint, FilesEndpoint};
use ms_platform::{ClipboardAccess, ClipboardContent, DragBridge};
use ms_proto::Uuid;
use tokio::runtime::Handle;
use tokio::sync::{Mutex, Notify, Semaphore, watch};

use self::board::Board;
pub use self::disk::{default_receive_dir, unique_path};
use self::landing::Landings;
use self::link::Link;
use self::pace::Pace;
pub use self::transfers::{Dir, Phase, Transfer, Transfers};

/// 一次会话要用到的东西。
pub struct Setup {
    /// 键鼠主连接；控制流已经被调用方取走，之后对端再开的流都归这里收。
    pub main: Conn,
    /// 对端拨来的文件连接从这里接。
    pub listener: Endpoint,
    /// 拨文件连接用；没有就都走主连接。
    pub files: Option<Arc<FilesEndpoint>>,
    pub clipboard: Box<dyn ClipboardAccess>,
    /// 每次要用就取一个新的。
    pub drag: Arc<dyn Fn() -> Box<dyn DragBridge> + Send + Sync>,
    pub receive_dir: PathBuf,
    pub transfers: &'static Transfers,
    /// 此刻发文件的速度上限（字节/秒）；没有就不限。
    pub limit: fn() -> Option<u64>,
    /// 记进剪贴板历史；第二个参数表示是不是对端来的。
    pub record: fn(&ClipboardContent, bool),
    /// 文件连接刚拨通时叫一次。
    pub link_ready: fn(&FilesEndpoint, &Conn),
}

/// 一次会话的共享功能。丢弃它，本次会话的收发全部立刻停止。
///
/// 四个动作都立刻返回，活儿在后台做。
pub struct Share(Arc<Session>);

/// 一次会话里各个任务共用的东西。
struct Session {
    main: Conn,
    link: Link,
    board: Board,
    drag: Arc<dyn Fn() -> Box<dyn DragBridge> + Send + Sync>,
    landings: Landings,
    receive_dir: PathBuf,
    transfers: &'static Transfers,
    pace: Pace,
    cursor_left: Notify,
    send_slots: Semaphore,
    content_room: Semaphore,
    /// 本机下一次复制的编号；对端靠它分新旧。
    next_copy: AtomicU64,
    runtime: Handle,
    stopped: watch::Sender<bool>,
}

impl Share {
    /// 开始收发。要在 tokio 运行时里调用。
    pub fn start(setup: Setup) -> Self {
        let session = Arc::new(Session {
            link: Link {
                main: setup.main.clone(),
                endpoint: setup.files,
                ready: setup.link_ready,
                dialed: Mutex::default(),
            },
            main: setup.main,
            board: Board::new(setup.clipboard, setup.record),
            drag: setup.drag,
            landings: Landings::default(),
            receive_dir: setup.receive_dir,
            transfers: setup.transfers,
            pace: Pace::new(setup.limit),
            cursor_left: Notify::new(),
            send_slots: Semaphore::new(send::SLOTS),
            content_room: Semaphore::new(recv::CONTENT_ROOM),
            next_copy: AtomicU64::new(1),
            runtime: Handle::current(),
            stopped: watch::Sender::new(false),
        });
        let receive_dir = session.receive_dir.clone();
        tokio::task::spawn_blocking(move || disk::remove_leftovers(&receive_dir));
        session.spawn(send::follow_cursor(session.clone()));
        session.spawn(recv::accept_streams(session.clone(), session.main.clone()));
        session.spawn(recv::accept_links(session.clone(), setup.listener));
        Self(session)
    }

    /// 光标离开本机去了对端。
    pub fn cursor_left(&self) {
        self.0.cursor_left.notify_one();
    }

    /// 直接发这些文件。
    pub fn send(&self, files: Vec<PathBuf>) {
        send::send_copied(&self.0, files);
    }

    /// 发拖放的文件；这些 id 对端已经知道了。
    pub fn send_dropped(&self, files: Vec<(PathBuf, Uuid)>) {
        send::send_files(&self.0, files, None);
    }

    /// 对端拖来的这批文件，刚刚在本机光标处松手。
    pub fn drop_here(&self, ids: Vec<Uuid>) {
        let (session, drag) = (self.0.clone(), self.0.drag.clone());
        // 光标马上会移走，不能等后台任务轮到了再问。
        let runtime = &self.0.runtime;
        let asking = runtime.spawn_blocking(move || drag().drop_target_at_cursor());
        self.0.spawn(async move {
            session.landings.add(ids, asking.await.ok().flatten());
        });
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        // 任务都拿着会话，不叫停就谁也不会被释放。
        self.0.stopped.send_replace(true);
    }
}

impl Session {
    /// 在后台做一件事，会话停下时丢开它。
    fn spawn(&self, work: impl Future<Output = ()> + Send + 'static) {
        let mut stopped = self.stopped.subscribe();
        self.runtime.spawn(async move {
            tokio::select! {
                biased;
                _ = stopped.wait_for(|stopped| *stopped) => {}
                () = work => {}
            }
        });
    }
}
