//! 发：光标离开时的剪贴板，以及文件。

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::SystemTime;

use ms_net::{Conn, MsgSendStream};
use ms_platform::ClipboardContent;
use ms_proto::{Chunk, ClipboardOffer, FileOffer, Msg, Uuid};
use tokio::fs::{self, File};
use tokio::io::AsyncReadExt;

use super::Session;
use super::board::{Copied, State, parts};
use super::failure::{Failure, Result};
use super::transfers::{Dir, Ticket};

/// 同时发几个文件。
pub const SLOTS: usize = 4;
/// 剪贴板内容一段多大。
const CONTENT_CHUNK: usize = 256 * 1024;
/// 比这个大的文件先问用户。
const CONFIRM_ABOVE: u64 = 1024 * 1024 * 1024;

/// 光标每离开一次，就把用户新复制的发出去。上一次还没读完时又离开几次，合起来只再看一次。
pub async fn follow_cursor(session: Arc<Session>) {
    let mut last = Batch::default();
    loop {
        session.cursor_left.notified().await;
        match session.board.run(State::take_new).await {
            Ok(Some(Copied::Files(paths))) => {
                let files = stamped(paths).await;
                // 大文件没传完时粘贴不了，用户常会回来再复制一次。等正在传的那份就好；
                // 重发的话，那份收完了也不进剪贴板，还多出一个文件（F-1123）。
                if last.files == files && last.on_its_way(&session) {
                    tracing::info!("复制的文件还在传，不重复发");
                    continue;
                }
                let paths = files.iter().map(|(path, _)| path.clone()).collect();
                let (copy, transfers) = send_copied(&session, paths);
                last = Batch {
                    copy,
                    files,
                    transfers,
                };
            }
            Ok(Some(Copied::Content(mut offer, content))) => {
                offer.copy = session.next_copy.fetch_add(1, Ordering::Relaxed);
                session.spawn(send_content(session.clone(), offer, content));
            }
            Ok(None) => {}
            Err(error) => tracing::warn!("读剪贴板失败，下次离开时再试：{error}"),
        }
    }
}

/// 光标离开时发的上一批文件。
#[derive(Default)]
struct Batch {
    copy: u64,
    files: Vec<(PathBuf, Stamp)>,
    transfers: Vec<u64>,
}

/// 大小和修改时间，变了就是另一个文件；读不到的为 `None`。
type Stamp = Option<(u64, Option<SystemTime>)>;

impl Batch {
    /// 还是最新的一次复制，也还在好好地传。
    fn on_its_way(&self, session: &Session) -> bool {
        session.next_copy.load(Ordering::Relaxed) == self.copy + 1
            && session.transfers.on_their_way(&self.transfers)
    }
}

async fn stamped(paths: Vec<PathBuf>) -> Vec<(PathBuf, Stamp)> {
    let mut files = Vec::with_capacity(paths.len());
    for path in paths {
        let meta = fs::metadata(&path).await.ok();
        let stamp = meta.map(|meta| (meta.len(), meta.modified().ok()));
        files.push((path, stamp));
    }
    files
}

async fn send_content(session: Arc<Session>, offer: ClipboardOffer, content: ClipboardContent) {
    let sending = async {
        let mut stream = Outgoing::open(&session.main, 0, offer.into()).await?;
        for data in parts(&content).1.chunks(CONTENT_CHUNK) {
            let data = data.to_vec();
            stream.0.send(&Chunk { data }.into()).await?;
        }
        Result::Ok(stream.0.finish().await?)
    };
    match sending.await {
        Ok(()) => tracing::info!("已发出剪贴板内容：{offer:?}"),
        Err(error) => tracing::warn!("剪贴板内容没有发出：{offer:?}：{error}"),
    }
}

/// 发用户复制的文件，算一次复制。返回是第几次复制，以及每个文件在传输列表里的编号。
pub fn send_copied(session: &Arc<Session>, paths: Vec<PathBuf>) -> (u64, Vec<u64>) {
    let files = paths.into_iter().map(|path| (path, Uuid::new_v4()));
    let copy = session.next_copy.fetch_add(1, Ordering::Relaxed);
    (copy, send_files(session, files.collect(), Some(copy)))
}

/// 在后台各发各的。`copy` 是第几次复制，拖放的没有。
pub fn send_files(
    session: &Arc<Session>,
    files: Vec<(PathBuf, Uuid)>,
    copy: Option<u64>,
) -> Vec<u64> {
    let mut transfers = Vec::with_capacity(files.len());
    for (path, id) in files {
        let name = path.file_name().unwrap_or(path.as_os_str());
        let name = name.to_string_lossy().into_owned();
        let ticket = session.transfers.begin(name.clone(), Dir::Outgoing, 0);
        transfers.push(ticket.id());
        let offer = FileOffer {
            id,
            name,
            size: 0,
            copy: copy.unwrap_or(0),
            dropped: copy.is_none(),
        };
        let sender = session.clone();
        session.spawn(async move {
            let work = send_file(&sender, &ticket, &path, offer);
            if ticket.run(work).await.is_some() {
                tracing::info!("文件已发完：{}", path.display());
            }
        });
    }
    transfers
}

async fn send_file(
    session: &Session,
    ticket: &Ticket,
    path: &Path,
    mut offer: FileOffer,
) -> Result<()> {
    let meta = fs::metadata(path).await?;
    if meta.is_dir() {
        return Err(Failure::Folder);
    }
    if !meta.is_file() {
        // 管道、设备这些一打开就可能卡住。
        return Err(io::Error::other("不是普通文件").into());
    }
    if meta.len() > CONFIRM_ABOVE {
        ticket.set_total(meta.len());
        ticket.confirm().await?;
    }
    let slot = session.send_slots.acquire().await;
    let _slot = slot.map_err(io::Error::other)?;

    // 排队的时候文件可能变了，以现在的大小为准。
    let mut file = File::open(path).await?;
    offer.size = file.metadata().await?.len();
    let mut left = offer.size;
    ticket.set_total(left);
    // 低于默认的 0：走主连接时，剪贴板内容先发。
    let mut stream = Outgoing::open(&session.link.conn().await, -1, offer.into()).await?;
    loop {
        // 一次要够空间，不然每段都从几十字节读起，来回很多趟。
        let mut data = Vec::with_capacity(session.pace.chunk());
        let mut chunk = (&mut file).take(data.capacity() as u64);
        let size = chunk.read_to_end(&mut data).await? as u64;
        // 多了、少了都说明文件正在被改。
        left = left.checked_sub(size).ok_or(Failure::Changed)?;
        if size == 0 {
            break;
        }
        session.pace.wait(size).await;
        stream.0.send(&Chunk { data }.into()).await?;
        ticket.advance(size);
    }
    if left > 0 {
        return Err(Failure::Changed);
    }
    Ok(stream.0.finish().await?)
}

/// 发出去的一条流。没发完就丢掉时放弃它，不然对端会当成正常结束。
struct Outgoing(MsgSendStream);

impl Outgoing {
    /// 开一条流并发出开头。
    async fn open(conn: &Conn, priority: i32, offer: Msg) -> Result<Self> {
        let mut stream = Self(conn.open_msg_stream().await?);
        stream.0.set_priority(priority)?;
        stream.0.send(&offer).await?;
        Ok(stream)
    }
}

impl Drop for Outgoing {
    fn drop(&mut self) {
        // 已经发完的不受影响。
        self.0.reset();
    }
}
