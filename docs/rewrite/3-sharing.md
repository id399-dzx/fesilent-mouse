# 第 3 批功能说明：剪贴板与文件

两台电脑共用一套键鼠时，在这台复制的文字、图片、文件，光标去到另一台后就能直接粘贴；也可以拖着文件过去松手。这一批分成互不依赖的两份：

- **甲：共享模块**（`share`）：什么时候发、怎么发、收到后放哪儿、界面上的传输列表。
- **乙：系统剪贴板**：Mac 和 Windows 上怎么读写剪贴板，以及 HTML、图片的格式转换。

不包括：键鼠怎么穿屏、拖放怎么识别、界面怎么画、剪贴板历史怎么存。

## 总要求

- Rust 2024 版，工具链 1.101.0。不许 `unwrap`、`expect`、会越界的下标、有损的 `as` 转换，也不许 panic；对端发来任何内容都不能让程序崩溃、写出接收目录之外，或占用超出上限的内存。
- `unsafe` 只能出现在乙的两个系统剪贴板文件里，每处写 `// SAFETY:` 说明为什么安全。
- 只用给定的依赖，不加新的；已有依赖可以按需打开功能开关。
- 代码越少越好：能用一个类型表达的不写两个；没有调用方的功能不写。注释用简体中文，只写「为什么」。
- 给用户看的文字、日志都用简体中文。日志用不带 `target` 的 `tracing::info!` / `warn!`；不记剪贴板内容，只记类型和字节数。
- 测试要能证明行为：先写测试、看它失败，再写实现。

---

# 甲：共享模块

写成一个独立的库 `crates/share`，之后会原样搬进主程序当子模块。所以内部互相引用只用 `super::` 和 `self::`，不用 `crate::`；测试也放在 `src/` 里的子模块，不放 `tests/`。

## 一、相关消息（`ms-proto`，已经写好）

| 消息 | 字段 | 含义 |
|---|---|---|
| `ClipboardOffer` | `copy: u64, format: ClipboardFormat`（`Text`、`Html`、`Png`）, `size: u32` | 一份剪贴板内容的开头；`size` 是总字节数；`copy` 是发送方在本次会话里的第几次复制，从 1 开始 |
| `FileOffer` | `id: Uuid, name: String, size: u64, copy: u64, dropped: bool` | 一个文件的开头；同一次复制的文件 `copy` 相同，和剪贴板内容一起编号；`dropped` 表示是拖放来的 |
| `Chunk` | `data: Vec<u8>` | 接着上面两种开头的一段数据 |

一条流只传一份东西：一个开头，若干 `Chunk`，数据总量正好等于 `size`，然后正常结束。少了、多了、夹着别的消息，都算没收完整，丢掉。`size` 为 0 时一个 `Chunk` 也没有。

## 二、接口

```rust
/// 一次会话要用到的东西。
pub struct Setup {
    pub main: Conn,                          // 键鼠主连接；控制流已经被调用方取走，之后对端再开的流都归这里收
    pub listener: Endpoint,                  // 对端拨来的文件连接从这里接
    pub files: Option<Arc<FilesEndpoint>>,   // 拨文件连接用；没有就都走主连接
    pub clipboard: Box<dyn ClipboardAccess>,
    pub drag: Arc<dyn Fn() -> Box<dyn DragBridge> + Send + Sync>,  // 每次要用就取一个新的
    pub receive_dir: PathBuf,
    pub transfers: &'static Transfers,
    pub limit: fn() -> Option<u64>,          // 此刻发文件的速度上限（字节/秒）；没有就不限
    pub record: fn(&ClipboardContent, bool), // 记进剪贴板历史；第二个参数表示是不是对端来的
    pub link_ready: fn(&FilesEndpoint, &Conn), // 文件连接刚拨通时叫一次（上层在 Windows 上设置网络优先级）
}

/// 一次会话的共享功能。丢弃它，本次会话的收发全部立刻停止。
pub struct Share { … }
impl Share {
    pub fn start(setup: Setup) -> Self;                      // 在 tokio 运行时里调用
    pub fn cursor_left(&self);                               // 光标离开本机去了对端
    pub fn send(&self, files: Vec<PathBuf>);                 // 直接发这些文件
    pub fn send_dropped(&self, files: Vec<(PathBuf, Uuid)>); // 发拖放的文件；这些 id 对端已经知道了
    pub fn drop_here(&self, ids: Vec<Uuid>);                 // 对端拖来的这批文件，刚刚在本机光标处松手
}

pub fn default_receive_dir() -> Option<PathBuf>;  // 用户目录/Downloads/FesilentMouse；Windows 看 USERPROFILE，其他看 HOME
pub fn unique_path(dir: &Path, name: &str) -> PathBuf;  // 目录里还没有的名字，规则同「五、收文件」里的编号

pub enum Dir { Outgoing, Incoming }
pub enum Phase { Asking, Running, Done, Cancelled, Failed }   // Asking：大文件等用户确认
/// 一条传输，界面照着它画。
#[derive(Clone)]
pub struct Transfer {
    pub id: u64,                       // 从 1 开始递增
    pub name: String,
    pub dir: Dir,
    pub phase: Phase,
    pub total: u64,
    pub transferred: u64,
    pub rate_bps: f64,                 // 只在 Running 时有值，其余为 0
    pub eta_secs: Option<u64>,         // 只在 Running 且知道速度时有值
    pub secs: u64,                     // 开始到现在或到结束用了几秒，不算等确认的时间
    pub error: Option<&'static str>,   // 失败原因，给用户看的
}
pub struct Transfers { … }
impl Transfers {
    pub const fn new() -> Self;                  // 主程序里是一个 static
    pub fn list(&self) -> Vec<Transfer>;         // 按开始的先后
    pub fn recent(&self) -> Vec<Transfer>;       // 只有已经结束的，最后结束的在最前
    pub fn cancel(&self, id: u64);               // 用户点了取消；等确认的也能取消
    pub fn decide(&self, id: u64, approve: bool);// 用户对大文件的决定
    pub fn has_active(&self) -> bool;            // 有没有 Asking 或 Running 的
    pub fn receive_progress(&self) -> Option<f32>; // 所有正在收的合起来收了几成；没有在收的为 None
    pub fn take_show_request(&self) -> bool;     // 刚有大文件要确认，请把窗口弹出来；读一次就清掉
}
```

`Share` 的四个动作都是立刻返回，活儿在后台做：主循环每一毫秒都在处理键鼠，不能等剪贴板、磁盘或网络。

## 三、发：光标离开本机时

1. 对剪贴板的所有操作都放到阻塞线程（`spawn_blocking`）上做，同一时刻只有一个在用剪贴板。连着离开两次时，前一次读完，再轮到后一次。
2. 看剪贴板的变更序号：和本次会话里上一次发出去的、或者收到后写进去的一样，就什么都不发。新会话开始时当作从没发过。
3. 剪贴板里有文件，就发这些文件，同一批用同一个 `copy`；没有文件才读内容。每次复制读到时就编好号，先读到的号小；直接发文件（`send`）也算一次。
4. 内容读出来是空的（包括被标记为机密的）不发；超过 10 MiB 的不发，记一条日志。要发的先交给 `record(内容, false)`，再走**主连接**开一条流发出去，每个 `Chunk` 256 KiB。
5. 读剪贴板出错只记日志，不算发过，下次离开时再试。

## 四、发文件

- 每个文件一条流，优先走文件连接：第一次要发时才拨，地址用主连接此刻的对方地址，最多等 3 秒；拨通后对方的证书指纹必须和主连接的一样，否则关掉它。拨不通、超时、指纹不对，都改走主连接，记下原因。拨通的留着接着用，断了下次再拨。会话结束时关掉。注意：连接正在大量发数据时关闭，quinn 可能发不出断开通知，对端要等 8 秒超时才知道；主连接很闲，关闭时对端马上知道，那一头的 `Share` 会随之被丢掉。
- 走主连接发文件时，流的优先级要低于默认值，不能挡住剪贴板。
- 每个文件一开始就在传输列表里出现。最多同时发 4 个，其余排队。
- 只发普通文件。是文件夹就直接记为失败。
- 大于 1 GiB 的先等用户确认，最多等 2 分钟；不同意、超时都算取消。等确认时不占那 4 个名额。
- 平时每个 `Chunk` 1 MiB，不限速。`limit()` 有值时改成 64 KiB，按这个速度匀着发；`limit()` 一变回 `None`，马上恢复。每发一段都要重新看一次 `limit()`。
- 读到的总字节数和开头报的 `size` 不一样（多了或少了），说明文件正在被改，算失败。
- 用户点取消要立刻停，不能等当前这一段发完。没发完就停下的流要用 `reset` 放弃，不能让对端以为正常结束。

## 五、收文件

- 同时收主连接、对端拨来的每一条文件连接上的流。`listener` 在会话期间接到的连接，只留「是文件连接，并且指纹和主连接对方一样」的，其余立刻关掉。
- 每条流各收各的，一条卡住不能影响后面的。第一条消息不认识就记日志，丢掉这条流。
- 文件名不可信，先清理：`/ \ : * ? " < > |` 和控制字符换成 `_`；去掉末尾的点和空格；空了就叫 `file`；主名是 Windows 设备名（`CON`、`PRN`、`AUX`、`NUL`、`COM1`–`COM9`、`LPT1`–`LPT9`，不分大小写，带扩展名也算）的，前面加 `_`；和我们临时文件同样开头的，前面也加 `_`。点开头的名字保留。
- 目录没有就建。先写进**同一目录**里的临时文件 `.fesilent-transfer-<uuid>.ms-part`，收完整再改成正式名字。中途出错、取消、任务被停，临时文件都要删掉。
- 绝不覆盖已有文件：`报告.pdf` 已经有了，就用 `报告 (1).pdf`、`报告 (2).pdf`……两个同名文件同时收完也不能互相覆盖。接收目录可能在 U 盘上（exFAT），不支持硬链接。做法：用「必须不存在才创建」的方式先占住名字，再把临时文件改名盖上去；改名失败要把占位的空文件删掉。
- 会话开始时，清理接收目录里上面那种临时文件（名字完全符合、普通文件、8 小时没动过的）；目录不存在就算了，个别删不掉只记日志。

### 普通复制来的文件：写进剪贴板

收完一个，就把**这一批已经收完的全部路径**一起写进本机剪贴板，这样一次粘贴能贴出一整批。

### 拖放来的文件：放到松手的地方，不进剪贴板

- `drop_here(ids)`：立刻在阻塞线程上问 `drag().drop_target_at_cursor()`——光标马上会移走，不能拖。可能要花一两秒。
- 收到 `dropped` 为真的 `FileOffer`：它可能比 `drop_here` 先到（走的是两条连接）。最多等 3 秒，等到这个 id 有了落点；落点是 `None` 或超时，就放进接收目录。在等的时候不要读这条流的数据。
- 有落点就直接收到那个文件夹里（临时文件也在那里）。收完后在阻塞线程上叫 `drag().after_drop(路径, 落点, 序号)`，序号是这个 id 在 `drop_here` 那一批里的位置，从 0 开始。没有落点的不叫。

## 六、谁写剪贴板

内容和文件都要守这几条规则，写之前在同一把锁里判断：

1. **最新的一次复制说了算。** 读到开头就看 `copy`：比见过的都大，它就是「最新的一次复制」；拖放来的不算。写的时候，如果最新的已经不是自己，就不写。不能靠哪条流先到来分新旧：大文件可能还在排队、等确认，后复制的文字先到。
2. **不盖掉用户刚复制的。** 读到开头时记下剪贴板的变更序号，同一批文件用第一个文件记的。写的时候序号变了，而且不是我们自己刚写成的那个，说明用户在本机又复制了东西，就不写。
3. **不弹回去。** 写完记下新的变更序号，光标离开时就知道这不是用户新复制的。
4. 内容要等流正常结束、长度正好才写；文字和 HTML 必须是合法 UTF-8。声称超过 10 MiB 的，不收。
5. 内容写成功后才叫 `record(内容, true)`。

因为规则 1、2 没写进剪贴板的文件仍然留在接收目录里，照样算收完。

## 七、传输列表

- 结束的状态不能再变。发或收的任务被丢掉时，没结束的自动变成 `Cancelled`；这样会话断开后，列表里不会留下永远在动的进度条。
- 已经结束的最多留最近 10 条，没结束的都留着。
- 速度：两次取样至少隔 200 毫秒；新取样占三成，旧值占七成；第一次取样直接用。剩余秒数 = 剩下的字节 / 速度，四舍五入。等确认的时间不算进速度和用时。
- 大小为 0 的文件，在 `receive_progress` 里按 1 字节算，免得除以零。
- 用户取消，或对端放弃、不收了（`NetError::stopped_by_peer()` 为真），都是 `Cancelled`，没有失败原因。其余出错是 `Failed`，原因用这些原话：

| 情况 | 文字 |
|---|---|
| 连接断了等网络错误 | 与对端的连接已中断。检查网络后，请重新复制文件发送。 |
| 没有权限 | 无法访问文件。请检查文件和接收目录的读写权限。 |
| 文件或目录不在了 | 文件或目录已被移动。请重新选择文件后复制发送。 |
| 其他读写错误 | 无法读写文件。请检查磁盘空间和接收目录后重试。 |
| 对端发来的不完整或不合规 | 两端未能完成文件传输。请确认软件版本兼容后，重新复制文件发送。 |
| 是文件夹 | 暂不支持直接复制文件夹。请先将文件夹压缩为 ZIP，再复制发送。 |
| 发送时文件被改 | 源文件在发送期间被修改。请等待保存完成，再重新复制发送。 |

技术细节（错误原文、路径）写进日志。

## 八、日志

出问题时只有日志可以看，所以这些地方各记一条：发出一份内容、收到并写入一份内容、没写入的原因、文件发完、文件收完放在哪、取消、失败的原文、文件连接拨通、改走主连接的原因、拖放的落点、清理了几个残留文件。

## 九、要有的测试

用真的 `Conn`（回环地址互连）、真的磁盘文件和一个假剪贴板。测试用的文件夹建在 `concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/share-tests/")` 下，每个测试一个，测完删掉。

- 文字、HTML、图片从一端到另一端，历史记录两边各叫一次；收到的内容不会弹回去；同样的内容离开两次只发一次；空的、超过 10 MiB 的不发；读剪贴板出错后下次还会再试；`cursor_left` 在剪贴板很慢时也立刻返回。
- 一次复制多个文件，全部收到，最后剪贴板里是完整的一批；内容逐字节相同；0 字节的文件、中文名、同名自动编号；两个同名文件同时到，都在。
- 一条流卡住时，后来的文字照样写进剪贴板。
- 迟到的旧内容、旧文件不盖掉新的，也不盖掉用户在本机新复制的；但文件仍在接收目录里。
- 发的一方取消、收的一方取消，两边都是 `Cancelled`，临时文件都没了；一边的 `Share` 丢掉，两边列表里都没有还在进行的。
- 文件夹、不存在的文件、发送时变大和变小的文件，各得到上表里的文字。
- 对端声称的大小不对（多、少、超大）、名字里带 `../` 或 Windows 设备名，都不出接收目录、不留临时文件、不留占位的空文件。
- 拖放：落点先到、文件先到、一直没有落点、落点是 `None`；序号正确；不写剪贴板。
- 走文件连接；没有文件端点、拨不通、指纹不对时改走主连接；连接断了会重拨；会话期间别人的连接会被关掉。
- 限速：`limit` 有值时总用时符合速度，变回 `None` 后马上恢复（允许误差，不依赖机器快慢）。
- 大文件（用稀疏文件，不真的写 1 GiB）：等确认、同意、拒绝、超时（用暂停的时钟）。
- 传输列表：结束状态不再变、只留 10 条已结束的、第 11 条结束时 `recent` 的第一条会换成新的、速度和剩余时间、弹窗请求。

测试里可以用 `unwrap`（测试模块上写 `#[allow(clippy::unwrap_used, clippy::expect_used)]`）。全部加起来不超过 20 秒。

---

# 乙：系统剪贴板

## 一、接口（`ms-platform`，类型已经写好，只缺 `html_to_text`）

```rust
pub enum ClipboardContent { Text(String), Html(String), Png(Vec<u8>) }   // Html 是一段 HTML 片段，不带 <html> 外壳

pub trait ClipboardAccess: Send {
    fn change_count(&mut self) -> Result<u64>;                       // 剪贴板每变一次，这个数就变
    fn read_files(&mut self) -> Result<Vec<PathBuf>>;                // 复制的文件；没有就是空
    fn write_files(&mut self, paths: &[PathBuf]) -> Result<()>;      // 写进去后能在访达、资源管理器里粘贴；空的什么都不做
    fn read(&mut self) -> Result<Option<ClipboardContent>>;          // 没有能用的内容，或被标记为机密，返回 None
    fn write(&mut self, content: &ClipboardContent) -> Result<()>;
}

pub fn html_to_text(html: &str) -> String;
```

调用方会在普通后台线程上用它，同一时刻只有一个调用。

## 二、`html_to_text`

有些地方只认纯文字（浏览器地址栏、终端），所以写 HTML 时要附带一份文字。

- 去掉标签；`<br>` 和段落、标题、列表项、表格行、`div` 的结束处换行，同一行里表格的单元格用制表符隔开；注释、`<style>`、`<script>` 连内容一起去掉。标签名要整个匹配：`<param>`、`<picture>` 不是 `<p>`。属性值的引号里可能有 `>`。
- 解码 `&nbsp;`（变成普通空格）、`&amp;`、`&lt;`、`&gt;`、`&quot;`、`&apos;` 和十进制、十六进制的数字实体；只解一遍，`&amp;lt;` 得到 `&lt;`；不认识的原样留着。
- 去掉整段首尾的空白，中间的原样保留。
- 坏的 HTML（没有收尾的 `<`、`&`）不能崩溃，也不能把后面的内容全吃掉：不像标签的 `<` 当普通字符。
- 用时和长度成正比：输入可能有 10 MiB。

## 三、Mac：`MacClipboard`（`ms-platform-macos/src/clipboard.rs`）

- `MacClipboard::new()` 用系统的通用剪贴板；内部留一个能指定剪贴板的构造方法给测试用。
- `pub(crate) fn files_on(pb: &NSPasteboard) -> Vec<PathBuf>`：从指定的剪贴板读文件，拖放的代码也用它。
- 后台线程没有自动释放池，临时对象会一直堆积：每个对外的方法整个包在 `objc2::rc::autoreleasepool` 里。
- 读文件：先读旧格式 `NSFilenamesPboardType`，它给的是真实路径。访达放进 `public.file-url` 的是 `file:///.file/id=…` 这种引用，拿它当路径会打不开甚至读错文件。没有旧格式时才逐条读 `public.file-url`，由系统把它变成真实路径（`NSURL` 能做到），变不了的跳过。只要本机文件。
- 写文件：一个文件一个 `NSPasteboardItem`，类型 `public.file-url`；空格、中文、`#`、`?`、`%` 都要能原样读回来。
- 读内容：类型里有 `org.nspasteboard.ConcealedType`（密码管理器的标记）就返回 `None`。依次找 PNG、HTML、纯文字；都没有但有 TIFF 时转成 PNG（有的软件复制图片只给 TIFF）。
- 写内容：文字写 `public.utf8-plain-text`；HTML 同时写 `public.html` 和 `html_to_text` 的结果；图片写 `public.png`。先清空再写，任何一项写不进去都返回错误。

## 四、Windows：`WinClipboard`（`ms-platform-windows/src/clipboard.rs`）

- 用 Win32 剪贴板接口。`OpenClipboard` 传空窗口在真机上可用。别的程序正占着剪贴板时会打不开：每隔 20 毫秒再试，最多试 10 次。打开后无论怎么返回都要关上。
- 变更序号用 `GetClipboardSequenceNumber`，不用打开剪贴板。
- 剪贴板里有注册名为 `Clipboard Viewer Ignore` 的格式时，`read` 返回 `None`。
- 读内容依次找：注册名 `PNG`；`CF_DIB`（转成 PNG，转不了就往下找）；注册名 `HTML Format`；`CF_UNICODETEXT`（到第一个 NUL 为止）。
- 写内容：文字写 `CF_UNICODETEXT`；HTML 同时写 `HTML Format` 和 `CF_UNICODETEXT`（`html_to_text` 的结果）；图片同时写 `CF_DIB` 和 `PNG`，转不成 DIB 时只写 `PNG`。
- 文件用 `CF_HDROP`：读用 `DragQueryFileW`；写用 `DROPFILES` 头加宽字符路径，每条路径以 NUL 结尾，最后再多一个 NUL。路径可能超过 260 个字符。
- 每种要写的数据都先准备好，再打开、清空、写入，占着剪贴板的时间越短越好。`SetClipboardData` 成功后内存归系统；失败时要自己释放。
- 文字的换行原样传，不转换。

## 五、Windows 的格式转换（`ms-platform-windows/src/clipboard_fmt.rs`）

纯计算，不碰系统接口，在 Mac 上也编译、也测试。输入都不可信。

- **`HTML Format`**（微软文档叫 CF_HTML）：前面是几行 `名字:数字` 的头，`StartFragment`、`EndFragment` 是从整段数据开头算起的**字节**位置，内容是 UTF-8。写：头里的数字补零到 10 位，外面套 `<html><body>`，片段两边放 `<!--StartFragment-->`、`<!--EndFragment-->`。读：按两个位置取出片段；数据后面可能有多余的 NUL 或非 UTF-8 的字节；位置不合理就当没有 HTML。
- **DIB → PNG**：支持 40、108、124 字节的头；32 位和 24 位；`BI_RGB` 和 `BI_BITFIELDS`（40 字节头时，三个颜色掩码跟在头后面）；高度为正是从下往上存，为负是从上往下；每行按 4 字节对齐。很多程序把 32 位图的第四个字节全填 0，那不是全透明：全部是 0 时当作不透明。24 位的都不透明。宽或高为 0、尺寸和数据对不上的，返回错误；不能因为伪造的尺寸去申请大内存。
- **PNG → DIB**：40 字节头、32 位、`BI_RGB`、从下往上。灰度、调色板、带透明、16 位的 PNG 都要能转。解码后超过 256 MiB 的不转。
- PNG 编码要快：剪贴板里常有整屏截图，压缩用最快的一档。

## 六、要有的测试

- `html_to_text`：上面每一条规则；随机字节拼的 HTML 不崩溃；10 MiB 的 `<<<<…` 和 `&&&&…` 一秒内处理完。
- Mac：用 `NSPasteboard::pasteboardWithUniqueName()` 建临时剪贴板来测真实读写（文件名带空格、中文、`#?%`；HTML 带出文字；机密标记；只有 TIFF；空剪贴板；变更序号会变），测完 `releaseGlobally`。**绝不能碰通用剪贴板**：那是用户正在用的，内容还会同步到另一台电脑。
- 格式转换：HTML 含中文来回一致，坏的头、越界的位置、尾部有 NUL；DIB 的每种位深、压缩方式、行序，截断和伪造的尺寸；PNG 的每种颜色类型转成 DIB 再转回来，像素不变。
- Windows 的读写不能在 Mac 上跑，用 `cargo clippy --target x86_64-pc-windows-gnu` 保证能编译；能拆成纯计算的（`DROPFILES` 数据、UTF-16 转换）放进 `clipboard_fmt.rs` 测。
