//! 用真的连接、真的磁盘文件和一个假剪贴板，把两台电脑在一个进程里跑起来。

mod clipboard;
mod disk;
mod dropping;
mod files;
mod links;
mod transfers;

use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ms_net::{Conn, Endpoint, FilesEndpoint, Identity, MsgSendStream};
use ms_platform::{
    ClipboardAccess, ClipboardContent, DragBridge, DropKind, DropTarget, PlatformError,
};
use ms_proto::{Chunk, ClipboardFormat, ClipboardOffer, FileOffer, Msg, Uuid};

use super::{Phase, Setup, Share, Transfer, Transfers};

pub const MIB: usize = 1024 * 1024;

/// 测试用的文件夹，测完删掉。
pub struct TestDir(PathBuf);

impl TestDir {
    pub fn new(name: &str) -> Self {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/share-tests/");
        let path = Path::new(root).join(name);
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// 在里面写一个文件，返回它的路径。
    pub fn file(&self, name: &str, content: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    }

    /// 一个不真的占磁盘的大文件。
    pub fn sparse(&self, name: &str, size: u64) -> PathBuf {
        let path = self.file(name, b"");
        let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(size).unwrap();
        path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 假的系统剪贴板；克隆的是同一个。
#[derive(Clone, Default)]
pub struct Clipboard(Arc<Mutex<ClipboardState>>);

#[derive(Default)]
pub struct ClipboardState {
    pub count: u64,
    pub content: Option<ClipboardContent>,
    pub files: Vec<PathBuf>,
    /// 接下来几次读内容要出错。
    pub failing_reads: u32,
    /// 接下来几次写要出错。
    pub failing_writes: u32,
    /// 接下来几次读到东西时，变更序号会跟着变：很多软件等有人来读才给数据。
    pub given_on_read: u32,
    /// 用户在下一次读内容的同时又复制的。
    pub copied_meanwhile: Option<ClipboardContent>,
    pub writes: u32,
    pub reads: u32,
    /// 每次操作都要花这么久。
    pub delay: Duration,
    /// 在哪些线程上被用过。
    pub threads: Vec<std::thread::ThreadId>,
}

impl Clipboard {
    pub fn with<T>(&self, work: impl FnOnce(&mut ClipboardState) -> T) -> T {
        work(&mut self.0.lock().unwrap())
    }

    /// 用户复制了一份内容。
    pub fn copy(&self, content: ClipboardContent) {
        self.with(|state| {
            state.count += 1;
            state.files.clear();
            state.content = Some(content);
        });
    }

    pub fn copy_text(&self, text: &str) {
        self.copy(ClipboardContent::Text(text.to_owned()));
    }

    /// 用户复制了几个文件。
    pub fn copy_files(&self, files: &[PathBuf]) {
        self.with(|state| {
            state.count += 1;
            state.content = None;
            state.files = files.to_vec();
        });
    }

    pub fn text(&self) -> Option<String> {
        self.with(|state| match &state.content {
            Some(ClipboardContent::Text(text)) => Some(text.clone()),
            _ => None,
        })
    }

    pub fn files(&self) -> Vec<PathBuf> {
        self.with(|state| state.files.clone())
    }

    /// 像真的系统调用一样花掉一些时间；睡的时候不锁着，测试照样能模拟用户复制。
    fn busy(&self) {
        let delay = self.with(|state| {
            state.threads.push(std::thread::current().id());
            state.delay
        });
        std::thread::sleep(delay);
    }
}

impl ClipboardState {
    fn give(&mut self) {
        if self.given_on_read > 0 {
            self.given_on_read -= 1;
            self.count += 1;
        }
    }
}

fn broken(remaining: &mut u32) -> ms_platform::Result<()> {
    if *remaining == 0 {
        return Ok(());
    }
    *remaining -= 1;
    Err(PlatformError::Api("假剪贴板出错".into()))
}

impl ClipboardAccess for Clipboard {
    fn change_count(&mut self) -> ms_platform::Result<u64> {
        self.busy();
        Ok(self.with(|state| state.count))
    }

    fn read_files(&mut self) -> ms_platform::Result<Vec<PathBuf>> {
        self.busy();
        Ok(self.with(|state| {
            if !state.files.is_empty() {
                state.give();
            }
            state.files.clone()
        }))
    }

    fn write_files(&mut self, paths: &[PathBuf]) -> ms_platform::Result<()> {
        self.busy();
        self.with(|state| {
            broken(&mut state.failing_writes)?;
            state.writes += 1;
            state.count += 1;
            state.content = None;
            state.files = paths.to_vec();
            Ok(())
        })
    }

    fn read(&mut self) -> ms_platform::Result<Option<ClipboardContent>> {
        self.busy();
        self.with(|state| {
            state.reads += 1;
            broken(&mut state.failing_reads)?;
            let content = state.content.clone();
            if content.is_some() {
                state.give();
            }
            if let Some(newer) = state.copied_meanwhile.take() {
                state.count += 1;
                state.content = Some(newer);
            }
            Ok(content)
        })
    }

    fn write(&mut self, content: &ClipboardContent) -> ms_platform::Result<()> {
        self.busy();
        self.with(|state| {
            broken(&mut state.failing_writes)?;
            state.writes += 1;
            state.count += 1;
            state.files.clear();
            state.content = Some(content.clone());
            Ok(())
        })
    }
}

/// 假的系统拖放；克隆的是同一个。
#[derive(Clone, Default)]
pub struct Drag(Arc<Mutex<DragState>>);

#[derive(Default)]
pub struct DragState {
    pub target: Option<DropTarget>,
    pub delay: Duration,
    /// `after_drop` 收到的参数。
    pub placed: Vec<(PathBuf, DropTarget, usize)>,
}

impl Drag {
    pub fn with<T>(&self, work: impl FnOnce(&mut DragState) -> T) -> T {
        work(&mut self.0.lock().unwrap())
    }

    /// 之后松手都落在这个文件夹里。
    pub fn aim(&self, folder: &Path) -> DropTarget {
        let target = DropTarget {
            folder: folder.to_owned(),
            kind: DropKind::FolderWindow,
            point: (3.0, 4.0),
            window: 5,
        };
        self.with(|state| state.target = Some(target.clone()));
        target
    }
}

impl DragBridge for Drag {
    fn drop_target_at_cursor(&mut self) -> Option<DropTarget> {
        std::thread::sleep(self.with(|state| state.delay));
        self.with(|state| state.target.clone())
    }

    fn after_drop(&mut self, file: &Path, target: &DropTarget, index: usize) {
        self.with(|state| state.placed.push((file.to_owned(), target.clone(), index)));
    }
}

/// `record` 只能是普通函数，全部测试共用这一份；各测试用不同的内容来区分。
static RECORDS: Mutex<Vec<(ClipboardContent, bool)>> = Mutex::new(Vec::new());

fn record(content: &ClipboardContent, remote: bool) {
    RECORDS.lock().unwrap().push((content.clone(), remote));
}

/// 这份内容被记过的每一次，按先后。
pub fn records_of(content: &ClipboardContent) -> Vec<bool> {
    let records = RECORDS.lock().unwrap();
    let matching = records.iter().filter(|(recorded, _)| recorded == content);
    matching.map(|(_, remote)| *remote).collect()
}

pub fn loopback() -> SocketAddr {
    ([127, 0, 0, 1], 0).into()
}

/// 一台电脑。
pub struct Machine {
    pub listener: Endpoint,
    pub files: Arc<FilesEndpoint>,
    pub main: Conn,
    pub clipboard: Clipboard,
    pub drag: Drag,
    /// 接收目录；一开始不存在。
    pub inbox: PathBuf,
    pub transfers: &'static Transfers,
    share: Option<Share>,
}

impl Machine {
    fn new(id: &Identity, listener: Endpoint, main: Conn, inbox: PathBuf) -> Self {
        Self {
            files: Arc::new(FilesEndpoint::new(loopback(), id).unwrap()),
            listener,
            main,
            clipboard: Clipboard::default(),
            drag: Drag::default(),
            inbox,
            transfers: Box::leak(Box::new(Transfers::new())),
            share: None,
        }
    }

    pub fn setup(&self) -> Setup {
        let drag = self.drag.clone();
        Setup {
            main: self.main.clone(),
            listener: self.listener.clone(),
            files: Some(self.files.clone()),
            clipboard: Box::new(self.clipboard.clone()),
            drag: Arc::new(move || Box::new(drag.clone())),
            receive_dir: self.inbox.clone(),
            transfers: self.transfers,
            limit: || None,
            record,
            link_ready: |_, _| {},
        }
    }

    pub fn start(&mut self) {
        self.start_with(self.setup());
    }

    pub fn start_with(&mut self, setup: Setup) {
        self.share = Some(Share::start(setup));
    }

    pub fn stop(&mut self) {
        self.share = None;
    }

    pub fn share(&self) -> &Share {
        self.share.as_ref().unwrap()
    }

    /// 用户复制一段文字，然后光标去了对端。
    pub fn copy_and_leave(&self, text: &str) {
        self.clipboard.copy_text(text);
        self.share().cursor_left();
    }

    /// 传输列表里唯一的一条。
    pub fn only(&self) -> Transfer {
        let list = self.transfers.list();
        assert_eq!(list.len(), 1, "{list:?}");
        list[0].clone()
    }

    /// 等列表里有 `count` 条，而且全部结束。
    pub async fn settled(&self, count: usize) -> Vec<Transfer> {
        until("传输全部结束", || {
            self.transfers.list().len() == count && !self.transfers.has_active()
        })
        .await;
        self.transfers.list()
    }

    /// 接收目录里的全部名字，包括临时文件，排好序。
    pub fn received(&self) -> Vec<String> {
        names_in(&self.inbox)
    }
}

pub fn names_in(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<_> = entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// 两台用主连接连好的电脑，`a` 是拨出的一方。
pub struct Pair {
    pub a: Machine,
    pub b: Machine,
    pub dir: TestDir,
}

/// 连好，但还没有开始共享；没开始的一方由测试直接用 `main` 收发，扮演各种对端。
pub async fn connected(name: &str) -> Pair {
    let dir = TestDir::new(name);
    let ids = [(); 2].map(|()| Identity::generate().unwrap());
    let [near, far] = [0, 1].map(|n| Endpoint::new(loopback(), &ids[n]).unwrap());
    let address = far.local_addr().unwrap();
    let (accepted, dialed) = tokio::join!(far.accept(), near.connect(address));
    let [id_a, id_b] = ids;
    Pair {
        a: Machine::new(&id_a, near, dialed.unwrap(), dir.path().join("a 收到的")),
        b: Machine::new(
            &id_b,
            far,
            accepted.unwrap().unwrap(),
            dir.path().join("b 收到的"),
        ),
        dir,
    }
}

/// 两边都已经开始共享。
pub async fn sharing(name: &str) -> Pair {
    let mut pair = connected(name).await;
    pair.a.start();
    pair.b.start();
    pair
}

/// 等到条件成立；太久就让测试报错。
pub async fn until(what: &str, mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "没有等到：{what}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// 给「不该发生的事」一点发生的时间。
pub async fn a_while() {
    tokio::time::sleep(Duration::from_millis(150)).await;
}

/// 不让测试一直挂着。
pub async fn soon<F: Future>(work: F) -> F::Output {
    let limit = Duration::from_secs(10);
    tokio::time::timeout(limit, work).await.expect("等太久了")
}

/// 对端第 `copy` 次复制是一段文字。
pub fn text_offer(copy: u64, size: usize) -> Msg {
    let size = u32::try_from(size).unwrap();
    let format = ClipboardFormat::Text;
    ClipboardOffer { copy, format, size }.into()
}

/// 对端第 `copy` 次复制里的一个文件。
pub fn file_offer(copy: u64, name: &str, size: u64) -> FileOffer {
    FileOffer {
        id: Uuid::new_v4(),
        name: name.to_owned(),
        size,
        copy,
        dropped: false,
    }
}

pub fn chunk(data: &[u8]) -> Msg {
    let data = data.to_vec();
    Chunk { data }.into()
}

/// 直接在连接上开一条流，发这几条消息，不结束它。
pub async fn stream(conn: &Conn, msgs: &[Msg]) -> MsgSendStream {
    let mut stream = conn.open_msg_stream().await.unwrap();
    for msg in msgs {
        stream.send(msg).await.unwrap();
    }
    stream
}

/// 正常结束这条流；对端不收也不算错。
pub async fn finish(mut stream: MsgSendStream) {
    let _ = soon(stream.finish()).await;
}

/// 每个字节都和位置有关的内容，错位、缺段都看得出来。
pub fn pattern(size: usize, seed: u8) -> Vec<u8> {
    (0..size)
        .map(|n| (n % 251) as u8 ^ (n / 251 % 241) as u8 ^ seed)
        .collect()
}

pub fn phases(list: &[Transfer]) -> Vec<Phase> {
    list.iter().map(|transfer| transfer.phase).collect()
}
