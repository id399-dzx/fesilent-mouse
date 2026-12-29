//! 本机剪贴板：看用户有没有新复制的，把对端来的写进去；谁能写的规则都在这里。

use std::path::PathBuf;
use std::sync::Arc;

use ms_platform::{ClipboardAccess, ClipboardContent, PlatformError, Result};
use ms_proto::{ClipboardFormat, ClipboardOffer};
use tokio::sync::Mutex;
use tokio::task::spawn_blocking;

/// 一份剪贴板内容的字节上限，收发都一样。
pub const MAX_CONTENT: u32 = 10 * 1024 * 1024;

/// 用户新复制的东西；还没有编号。
pub enum Copied {
    Files(Vec<PathBuf>),
    Content(ClipboardOffer, ClipboardContent),
}

/// 本机剪贴板，同一时刻只有一个在用。
pub struct Board(Arc<Mutex<State>>);

pub struct State {
    access: Box<dyn ClipboardAccess>,
    record: fn(&ClipboardContent, bool),
    /// 上一次发出去的那份的变更序号。
    sent: Option<u64>,
    /// 上一次由我们写进去的那份的变更序号。
    written: Option<u64>,
    newest: Incoming,
}

/// 对端最新的一次复制。
#[derive(Default)]
struct Incoming {
    /// 对端给的编号，从 1 开始。
    copy: u64,
    /// 它的第一条流到达时，剪贴板的变更序号。
    seen: Option<u64>,
    /// 已经收完的文件。
    files: Vec<PathBuf>,
}

impl Board {
    pub fn new(access: Box<dyn ClipboardAccess>, record: fn(&ClipboardContent, bool)) -> Self {
        Self(Arc::new(Mutex::new(State {
            access,
            record,
            sent: None,
            written: None,
            newest: Incoming::default(),
        })))
    }

    /// 对端第 `copy` 次复制的一条流到了；比见过的都新，就记下此刻剪贴板的变更序号。
    pub async fn arrive(&self, copy: u64) {
        let arriving = self.run(move |state| {
            if copy > state.newest.copy {
                let seen = state.access.change_count().ok();
                let files = Vec::new();
                state.newest = Incoming { copy, seen, files };
            }
            Ok(())
        });
        // 剪贴板出了问题，东西还是要收。
        let _ = arriving.await;
    }

    /// 在阻塞线程上用剪贴板。在异步这边排队：会话停下时，还没轮到的就不会再动剪贴板。
    pub async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut State) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let mut state = self.0.clone().lock_owned().await;
        let working = spawn_blocking(move || work(&mut state)).await;
        working.map_err(|error| PlatformError::Io(error.into()))?
    }
}

impl State {
    /// 用户新复制的东西；没有新的、不能发的返回 `None`。
    pub fn take_new(&mut self) -> Result<Option<Copied>> {
        let mut now = self.access.change_count()?;
        if Some(now) == self.sent || Some(now) == self.written {
            return Ok(None);
        }
        let (mut files, mut content) = self.read()?;
        // 很多软件等人来读才给数据，给的时候序号也会变，和用户又复制了一次分不出来。
        // 变了就再读：给过的不会再给，又复制的这就读到了。一直在变就先发，下次离开再看。
        for _ in 0..3 {
            let after = self.access.change_count()?;
            if after == now {
                break;
            }
            now = after;
            (files, content) = self.read()?;
        }
        self.sent = Some(now);
        if !files.is_empty() {
            return Ok(Some(Copied::Files(files)));
        }
        let Some(content) = content else {
            return Ok(None);
        };
        let (format, bytes) = parts(&content);
        let size = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
        if size == 0 || size > MAX_CONTENT {
            tracing::info!("复制的内容是空的或太大，不发：{format:?}，{size} 字节");
            return Ok(None);
        }
        (self.record)(&content, false);
        let offer = ClipboardOffer {
            copy: 0,
            format,
            size,
        };
        Ok(Some(Copied::Content(offer, content)))
    }

    /// 剪贴板里现在的东西；有文件就不看别的。
    fn read(&mut self) -> Result<(Vec<PathBuf>, Option<ClipboardContent>)> {
        let files = self.access.read_files()?;
        let content = if files.is_empty() {
            self.access.read()?
        } else {
            None
        };
        Ok((files, content))
    }

    /// 一份内容收完了。
    pub fn write_content(&mut self, copy: u64, content: &ClipboardContent) -> Result<()> {
        if self.write(copy, |access| access.write(content))? {
            (self.record)(content, true);
            let (format, bytes) = parts(content);
            tracing::info!("对端的内容已写进剪贴板：{format:?}，{} 字节", bytes.len());
        }
        Ok(())
    }

    /// 又收完一个文件，这一批已经收完的要一起写。
    pub fn write_file(&mut self, copy: u64, path: PathBuf) -> Result<()> {
        if copy == self.newest.copy {
            self.newest.files.push(path);
        }
        let files = self.newest.files.clone();
        if self.write(copy, |access| access.write_files(&files))? {
            tracing::info!("收到的文件已写进剪贴板，这一批到了 {} 个", files.len());
        }
        Ok(())
    }

    /// 最新的一次复制说了算，而且不能盖掉用户在本机刚复制的。返回写了没有。
    fn write(
        &mut self,
        copy: u64,
        put: impl FnOnce(&mut dyn ClipboardAccess) -> Result<()>,
    ) -> Result<bool> {
        if copy != self.newest.copy {
            tracing::info!("没有写进剪贴板：对端后来又复制了别的");
            return Ok(false);
        }
        let now = Some(self.access.change_count()?);
        if now != self.newest.seen && now != self.written {
            tracing::info!("没有写进剪贴板：本机的剪贴板在这期间变过");
            return Ok(false);
        }
        put(self.access.as_mut())?;
        self.written = self.access.change_count().ok();
        Ok(true)
    }
}

/// 内容的种类和字节。
pub fn parts(content: &ClipboardContent) -> (ClipboardFormat, &[u8]) {
    match content {
        ClipboardContent::Text(text) => (ClipboardFormat::Text, text.as_bytes()),
        ClipboardContent::Html(html) => (ClipboardFormat::Html, html.as_bytes()),
        ClipboardContent::Png(png) => (ClipboardFormat::Png, png),
    }
}
