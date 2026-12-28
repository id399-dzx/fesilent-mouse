//! 收：对端开的每一条流。

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ms_net::{Conn, Endpoint, MsgRecvStream};
use ms_platform::ClipboardContent;
use ms_proto::{Chunk, ClipboardFormat, ClipboardOffer, FileOffer, Msg};
use tokio::io::AsyncWriteExt;
use tokio::task::spawn_blocking;

use super::Session;
use super::board::MAX_CONTENT;
use super::disk::{TempFile, clean_name};
use super::failure::{Failure, Result};
use super::transfers::{Dir, Ticket};

/// 同时在收的剪贴板内容合起来最多占多少内存；卡住的流会一直占着。
pub const CONTENT_ROOM: usize = 64 * 1024 * 1024;
/// 对端同时最多有几条文件连接。正常只有一条，断线重拨时会多出一两条。
const MAX_LINKS: usize = 8;

/// 接对端拨来的文件连接，其余的连接都关掉。
pub async fn accept_links(session: Arc<Session>, listener: Endpoint) {
    let mut links: Vec<Conn> = Vec::new();
    while let Some(accepted) = listener.accept().await {
        links.retain(|link| !link.is_closed());
        let expected = |conn: &Conn| {
            conn.is_file_link() && conn.peer_fingerprint() == session.main.peer_fingerprint()
        };
        match accepted {
            Ok(conn) if expected(&conn) && links.len() < MAX_LINKS => {
                session.spawn(accept_streams(session.clone(), conn.clone()));
                links.push(conn);
            }
            Ok(conn) => {
                tracing::warn!("关掉了不该有的连接：{}", conn.remote_addr());
                conn.close();
            }
            Err(error) => tracing::warn!("有人连接但没有成功：{error}"),
        }
    }
}

/// 收这条连接上的每一条流，直到连接断开。各收各的，一条卡住不影响别的。
pub async fn accept_streams(session: Arc<Session>, conn: Conn) {
    while let Ok(stream) = conn.accept_msg_stream().await {
        session.spawn(receive(session.clone(), stream));
    }
}

async fn receive(session: Arc<Session>, mut stream: MsgRecvStream) {
    match stream.recv().await {
        Ok(Some(Msg::ClipboardOffer(offer))) => {
            if let Err(error) = receive_content(&session, stream, offer).await {
                tracing::warn!("对端的内容没有收下：{offer:?}：{error}");
            }
        }
        Ok(Some(Msg::FileOffer(offer))) => receive_file(&session, stream, offer).await,
        Ok(_) => tracing::warn!("对端开了一条不认识的流，已丢掉"),
        Err(error) => tracing::warn!("对端开了一条流，但读不到开头：{error}"),
    }
}

async fn receive_content(
    session: &Session,
    mut stream: MsgRecvStream,
    offer: ClipboardOffer,
) -> Result<()> {
    let ClipboardOffer { copy, format, size } = offer;
    session.board.arrive(copy).await;
    if size > MAX_CONTENT {
        return Err(Failure::Malformed("内容太大"));
    }
    let room = session.content_room.try_acquire_many(size);
    let _room = room.map_err(|_| Failure::Malformed("同时在收的内容太多"))?;
    let mut left = size.into();
    let mut bytes = Vec::new();
    while let Some(data) = next_chunk(&mut stream, &mut left).await? {
        bytes.extend(data);
    }
    let text = |bytes| String::from_utf8(bytes).map_err(|_| Failure::Malformed("不是 UTF-8"));
    let content = match format {
        ClipboardFormat::Text => ClipboardContent::Text(text(bytes)?),
        ClipboardFormat::Html => ClipboardContent::Html(text(bytes)?),
        ClipboardFormat::Png => ClipboardContent::Png(bytes),
    };
    let board = &session.board;
    let writing = board.run(move |board| board.write_content(copy, &content));
    Ok(writing.await.map_err(io::Error::other)?)
}

/// 普通复制来的收进接收目录，再写进剪贴板；拖放来的放到松手的地方，不进剪贴板。
async fn receive_file(session: &Session, stream: MsgRecvStream, offer: FileOffer) {
    let name = clean_name(&offer.name);
    let ticket = session
        .transfers
        .begin(name.clone(), Dir::Incoming, offer.size);
    let work = async {
        let landing = if offer.dropped {
            session.landings.wait(offer.id).await
        } else {
            session.board.arrive(offer.copy).await;
            None
        };
        let target = landing.as_ref().map(|(target, _)| &target.folder);
        let folder = target.unwrap_or(&session.receive_dir);
        let path = save(&ticket, stream, offer.size, folder, name).await?;
        Ok((path, landing))
    };
    let Some((path, landing)) = ticket.run(work).await else {
        return;
    };
    if let Some((target, index)) = landing {
        let drag = session.drag.clone();
        spawn_blocking(move || drag().after_drop(&path, &target, index));
    } else if !offer.dropped {
        let board = &session.board;
        let writing = board.run(move |board| board.write_file(offer.copy, path));
        if let Err(error) = writing.await {
            tracing::warn!("收到的文件没有写进剪贴板：{error}");
        }
    }
}

/// 收完整再改成正式名字；中途停下的不留痕迹。返回最后放在哪。
async fn save(
    ticket: &Ticket,
    mut stream: MsgRecvStream,
    size: u64,
    folder: &Path,
    name: String,
) -> Result<PathBuf> {
    let folder = folder.to_owned();
    // 在阻塞线程上建好再连同清理的责任一起交回来，这时被取消也不会漏删。
    let creating = spawn_blocking(move || TempFile::create(&folder));
    let (temp, file) = creating.await.map_err(io::Error::from)??;
    let mut file = tokio::fs::File::from_std(file);
    let mut left = size;
    while let Some(data) = next_chunk(&mut stream, &mut left).await? {
        file.write_all(&data).await?;
        ticket.advance(data.len() as u64);
    }
    file.flush().await?;
    drop(file);
    let placing = spawn_blocking(move || temp.place(&name));
    let path = placing.await.map_err(io::Error::from)??;
    tracing::info!("文件已收完：{}", path.display());
    Ok(path)
}

/// 下一段数据，`left` 是还差多少；正好够数、流也正常结束时返回 `None`。
async fn next_chunk(stream: &mut MsgRecvStream, left: &mut u64) -> Result<Option<Vec<u8>>> {
    match stream.recv().await? {
        None if *left == 0 => Ok(None),
        Some(Msg::Chunk(Chunk { data })) if *left > 0 && data.len() as u64 <= *left => {
            *left -= data.len() as u64;
            Ok(Some(data))
        }
        _ => Err(Failure::Malformed("数据多了、少了，或夹着别的消息")),
    }
}
