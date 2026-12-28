//! Mac 剪贴板。

use std::path::{Path, PathBuf};

use ms_platform::{ClipboardAccess, ClipboardContent, PlatformError, Result, html_to_text};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSPasteboard, NSPasteboardItem, NSPasteboardWriting,
};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSString, NSURL, ns_string};

const TEXT: &str = "public.utf8-plain-text";
const HTML: &str = "public.html";
const PNG: &str = "public.png";
const TIFF: &str = "public.tiff";

/// 不写明编码，系统自带的软件会把中文读成乱码；浏览器也是这样写的。
const CHARSET: &str = "<meta charset='utf-8'>";

/// 系统剪贴板。
///
/// 只记名字，用的时候再取对象：苹果没有保证同一个 `NSPasteboard` 可以在线程之间传。
#[derive(Default)]
pub struct MacClipboard {
    /// `None` 是通用剪贴板。
    name: Option<String>,
}

impl MacClipboard {
    pub fn new() -> Self {
        Self::default()
    }

    /// 后台线程没有自动释放池，不包起来临时对象会一直堆积。
    fn with_pasteboard<T>(&self, job: impl FnOnce(&NSPasteboard) -> T) -> T {
        autoreleasepool(|_| {
            let pb = match &self.name {
                Some(name) => NSPasteboard::pasteboardWithName(&NSString::from_str(name)),
                None => NSPasteboard::generalPasteboard(),
            };
            job(&pb)
        })
    }
}

impl ClipboardAccess for MacClipboard {
    fn change_count(&mut self) -> Result<u64> {
        let count = self.with_pasteboard(|pb| pb.changeCount());
        u64::try_from(count).map_err(|error| PlatformError::Api(error.to_string()))
    }

    fn read_files(&mut self) -> Result<Vec<PathBuf>> {
        Ok(self.with_pasteboard(files_on))
    }

    fn write_files(&mut self, paths: &[PathBuf]) -> Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        self.with_pasteboard(|pb| {
            let items: Option<Vec<_>> = paths.iter().map(|path| file_item(path)).collect();
            let items = items.ok_or_else(|| PlatformError::Api("文件路径转不成地址".into()))?;
            pb.clearContents();
            accepted(pb.writeObjects(&NSArray::from_retained_slice(&items)))
        })
    }

    fn read(&mut self) -> Result<Option<ClipboardContent>> {
        Ok(self.with_pasteboard(content_on))
    }

    fn write(&mut self, content: &ClipboardContent) -> Result<()> {
        let items = match content {
            ClipboardContent::Text(text) => vec![(TEXT, text.clone().into_bytes())],
            ClipboardContent::Html(html) => vec![
                (HTML, format!("{CHARSET}{html}").into_bytes()),
                (TEXT, html_to_text(html).into_bytes()),
            ],
            ClipboardContent::Png(png) => vec![(PNG, png.clone())],
        };
        self.with_pasteboard(|pb| {
            pb.clearContents();
            items.iter().try_for_each(|(kind, data)| {
                let (kind, data) = (NSString::from_str(kind), NSData::with_bytes(data));
                accepted(pb.setData_forType(Some(&data), &kind))
            })
        })
    }
}

fn accepted(done: bool) -> Result<()> {
    let refused = || PlatformError::Api("剪贴板没有接受写入的数据".into());
    done.then_some(()).ok_or_else(refused)
}

/// 剪贴板里的本机文件；拖放时文件也放在这样一块剪贴板里。
///
/// 调用的线程要有自动释放池。
pub(crate) fn files_on(pb: &NSPasteboard) -> Vec<PathBuf> {
    // 旧格式给的是真实路径，访达放进 `public.file-url` 的只是引用。
    let old_format = pb.propertyListForType(ns_string!("NSFilenamesPboardType"));
    if let Some(paths) = old_format.and_then(|list| list.downcast::<NSArray>().ok()) {
        let paths = paths
            .iter()
            .filter_map(|path| path.downcast::<NSString>().ok());
        return paths.map(|path| path.to_string().into()).collect();
    }
    let items = pb.pasteboardItems().map(|items| items.to_vec());
    let path =
        |item: &NSPasteboardItem| local_path(&*item.stringForType(ns_string!("public.file-url"))?);
    items
        .iter()
        .flatten()
        .filter_map(|item| path(item))
        .collect()
}

/// `file:///.file/id=…` 是引用，不能直接当路径；换成真实路径要靠系统，文件没了就换不出来。
fn local_path(url: &NSString) -> Option<PathBuf> {
    let url = NSURL::URLWithString(url)?.filePathURL()?;
    let host = url.host().map(|host| host.to_string()).unwrap_or_default();
    matches!(host.as_str(), "" | "localhost").then(|| url.to_file_path())?
}

fn file_item(path: &Path) -> Option<Retained<ProtocolObject<dyn NSPasteboardWriting>>> {
    let url = NSURL::from_file_path(path)?.absoluteString()?;
    let item = NSPasteboardItem::new();
    let done = item.setString_forType(&url, ns_string!("public.file-url"));
    done.then(|| ProtocolObject::from_retained(item))
}

fn content_on(pb: &NSPasteboard) -> Option<ClipboardContent> {
    // 密码管理器用它标记不该被别的软件记下来的内容。
    if pb
        .types()?
        .containsObject(ns_string!("org.nspasteboard.ConcealedType"))
    {
        return None;
    }
    let data = |kind| {
        let data = pb.dataForType(&NSString::from_str(kind));
        data.filter(|data| !data.is_empty())
    };
    let text = |kind| {
        let text = pb.stringForType(&NSString::from_str(kind))?.to_string();
        (!text.is_empty()).then_some(text)
    };
    let png = data(PNG).map(|png| ClipboardContent::Png(png.to_vec()));
    png.or_else(|| Some(ClipboardContent::Html(html_fragment(&text(HTML)?))))
        .or_else(|| Some(ClipboardContent::Text(text(TEXT)?)))
        // 有的软件复制图片只给 TIFF。
        .or_else(|| Some(ClipboardContent::Png(tiff_to_png(&*data(TIFF)?)?)))
}

fn tiff_to_png(tiff: &NSData) -> Option<Vec<u8>> {
    let image = NSBitmapImageRep::imageRepWithData(tiff)?;
    // SAFETY: 属性字典是空的，里面没有类型不对的值。
    let png = unsafe {
        image.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    };
    Some(png?.to_vec())
}

/// 有的软件放的是整张网页：去掉外壳的标签，留下里面的 `<style>`，颜色和字体都写在那里。
fn html_fragment(html: &str) -> String {
    const SHELL: [&str; 4] = ["!doctype", "html", "head", "body"];
    let html = html.strip_prefix(CHARSET).unwrap_or(html);
    let mut fragment = String::with_capacity(html.len());
    for piece in html.split_inclusive('>') {
        let (text, tag) = piece.rsplit_once('<').unwrap_or((piece, ""));
        let mut words = tag
            .trim_start_matches('/')
            .split([' ', '\t', '\r', '\n', '>']);
        let name = words.next().unwrap_or_default();
        let is_shell = SHELL.iter().any(|shell| shell.eq_ignore_ascii_case(name));
        fragment.push_str(if is_shell { text } else { piece });
    }
    fragment
}

#[cfg(test)]
mod tests {
    use super::*;

    impl MacClipboard {
        fn named(name: &NSString) -> Self {
            Self {
                name: Some(name.to_string()),
            }
        }
    }

    type TestResult = std::result::Result<(), Box<dyn std::error::Error>>;

    /// 临时剪贴板：用户正在用的通用剪贴板绝不能碰。
    struct Scratch {
        pb: Retained<NSPasteboard>,
        clipboard: MacClipboard,
    }

    impl Scratch {
        fn new() -> Self {
            let pb = NSPasteboard::pasteboardWithUniqueName();
            let clipboard = MacClipboard::named(&pb.name());
            Self { pb, clipboard }
        }

        /// 像别的软件那样放几种数据进去。
        fn put(&self, items: &[(&str, &[u8])]) {
            self.pb.clearContents();
            for (kind, data) in items {
                let data = NSData::with_bytes(data);
                assert!(
                    self.pb
                        .setData_forType(Some(&data), &NSString::from_str(kind))
                );
            }
        }

        fn put_file_urls(&self, urls: &[&str]) {
            self.pb.clearContents();
            let items: Vec<_> = urls
                .iter()
                .map(|url| {
                    let item = NSPasteboardItem::new();
                    let kind = NSString::from_str("public.file-url");
                    assert!(item.setString_forType(&NSString::from_str(url), &kind));
                    ProtocolObject::from_retained(item)
                })
                .collect();
            assert!(self.pb.writeObjects(&NSArray::from_retained_slice(&items)));
        }

        fn text(&self, kind: &str) -> Option<String> {
            let text = self.pb.stringForType(&NSString::from_str(kind))?;
            Some(text.to_string())
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // SAFETY: 这个方法没有参数，也没有返回值。
            unsafe { objc2::msg_send![&*self.pb, releaseGlobally] }
        }
    }

    /// 用完就删的文件夹。
    struct TempFolder(PathBuf);

    impl TempFolder {
        fn new(name: &str) -> std::io::Result<Self> {
            let path = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
            std::fs::create_dir_all(&path)?;
            // `/var` 是 `/private/var` 的符号链接，引用换出来的是后者。
            Ok(Self(path.canonicalize()?))
        }

        fn file(&self, name: &str) -> std::io::Result<PathBuf> {
            let path = self.0.join(name);
            std::fs::write(&path, name)?;
            Ok(path)
        }
    }

    impl Drop for TempFolder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// 访达用的 `file:///.file/id=…`。
    fn reference_url(path: &Path) -> Option<Retained<NSString>> {
        NSURL::from_file_path(path)?
            .fileReferenceURL()?
            .absoluteString()
    }

    #[test]
    fn empty_pasteboard_has_nothing() -> TestResult {
        let mut scratch = Scratch::new();
        assert_eq!(scratch.clipboard.read()?, None);
        assert_eq!(scratch.clipboard.read_files()?, Vec::<PathBuf>::new());
        scratch.put(&[("public.png", b""), ("public.utf8-plain-text", b"")]);
        assert_eq!(scratch.clipboard.read()?, None);
        Ok(())
    }

    #[test]
    fn content_round_trips() -> TestResult {
        let mut scratch = Scratch::new();
        for content in [
            ClipboardContent::Text("一\r\n二\n\t三 😀".into()),
            ClipboardContent::Html("<b>中文</b> &amp; <i>x</i>".into()),
            ClipboardContent::Png(vec![0x89, b'P', b'N', b'G', 0, 255]),
        ] {
            scratch.clipboard.write(&content)?;
            assert_eq!(scratch.clipboard.read()?, Some(content));
        }
        Ok(())
    }

    #[test]
    fn works_from_a_background_thread() -> TestResult {
        let scratch = Scratch::new();
        let mut clipboard = MacClipboard::named(&scratch.pb.name());
        let read = std::thread::spawn(move || {
            clipboard.write(&ClipboardContent::Text("后台".into()))?;
            clipboard.read()
        });
        let read = read.join().map_err(|_| "后台线程崩溃")??;
        assert_eq!(read, Some(ClipboardContent::Text("后台".into())));
        Ok(())
    }

    /// 本进程占用的内存，单位 KiB。
    fn resident_kib() -> std::result::Result<u64, Box<dyn std::error::Error>> {
        let pid = std::process::id().to_string();
        let output = std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &pid])
            .output()?;
        Ok(String::from_utf8(output.stdout)?.trim().parse()?)
    }

    #[test]
    fn repeated_reads_do_not_pile_up() -> TestResult {
        let scratch = Scratch::new();
        scratch.put(&[("public.utf8-plain-text", &vec![b'x'; 4 << 20])]);
        let mut clipboard = MacClipboard::named(&scratch.pb.name());
        let reads = std::thread::spawn(move || {
            let before = resident_kib().map_err(|error| error.to_string())?;
            for _ in 0..100 {
                clipboard.read().map_err(|error| error.to_string())?;
            }
            // 要在线程结束前量：线程一结束，堆积的对象就会放掉。
            let after = resident_kib().map_err(|error| error.to_string())?;
            Ok::<_, String>(after.saturating_sub(before))
        });
        let grown = reads.join().map_err(|_| "后台线程崩溃")??;
        assert!(grown < 100 << 10, "读 100 次 4 MiB，多占 {grown} KiB");
        Ok(())
    }

    #[test]
    fn writing_replaces_everything() -> TestResult {
        let mut scratch = Scratch::new();
        scratch.clipboard.write(&ClipboardContent::Png(vec![1]))?;
        scratch
            .clipboard
            .write(&ClipboardContent::Text("新的".into()))?;
        assert_eq!(
            scratch.pb.dataForType(&NSString::from_str("public.png")),
            None
        );
        assert_eq!(
            scratch.clipboard.read()?,
            Some(ClipboardContent::Text("新的".into()))
        );
        Ok(())
    }

    #[test]
    fn html_brings_plain_text_and_its_encoding() -> TestResult {
        let mut scratch = Scratch::new();
        let html = "<p>第一行</p><p>a &lt; b</p>";
        scratch
            .clipboard
            .write(&ClipboardContent::Html(html.into()))?;
        assert_eq!(
            scratch.text("public.utf8-plain-text").as_deref(),
            Some("第一行\na < b")
        );
        let written = scratch.text("public.html").unwrap_or_default();
        assert_eq!(written, format!("<meta charset='utf-8'>{html}"));
        Ok(())
    }

    #[test]
    fn whole_pages_become_fragments() -> TestResult {
        let mut scratch = Scratch::new();
        let page = "<!DOCTYPE html PUBLIC \"-//W3C//DTD HTML 4.01//EN\">\n<HTML lang=zh><head><style>p.p1 {color: red}</style></head>\
                    <body class=\"a\"><header>题</header><p class=\"p1\">1 < 2</p></body></html>";
        scratch.put(&[("public.html", page.as_bytes())]);
        let fragment =
            "\n<style>p.p1 {color: red}</style><header>题</header><p class=\"p1\">1 < 2</p>";
        assert_eq!(
            scratch.clipboard.read()?,
            Some(ClipboardContent::Html(fragment.into()))
        );
        Ok(())
    }

    #[test]
    fn concealed_content_is_not_read() -> TestResult {
        let mut scratch = Scratch::new();
        scratch.put(&[
            ("public.utf8-plain-text", b"password"),
            ("org.nspasteboard.ConcealedType", b""),
        ]);
        assert_eq!(scratch.clipboard.read()?, None);
        Ok(())
    }

    /// 一黑一白两个像素。
    fn sample_tiff() -> Vec<u8> {
        // 每项是（标签，值）：宽、高、位深、不压缩、0 是黑、像素的位置、每像素一个数、行数、字节数。
        let tags: [(u16, u32); 9] = [
            (256, 2),
            (257, 1),
            (258, 8),
            (259, 1),
            (262, 1),
            (273, 8),
            (277, 1),
            (278, 1),
            (279, 2),
        ];
        let mut tiff = b"II*\0\x0a\0\0\0\x00\xff\x09\0".to_vec();
        for (tag, value) in tags {
            tiff.extend(tag.to_le_bytes());
            tiff.extend([3, 0, 1, 0, 0, 0]);
            tiff.extend(value.to_le_bytes());
        }
        tiff.extend([0; 4]);
        tiff
    }

    #[test]
    fn best_format_wins_and_tiff_is_last() -> TestResult {
        let mut scratch = Scratch::new();
        let tiff = sample_tiff();
        let all: [(&str, &[u8]); 4] = [
            ("public.tiff", &tiff),
            ("public.utf8-plain-text", b"text"),
            ("public.html", b"<b>html</b>"),
            ("public.png", b"png"),
        ];
        let mut kinds = Vec::new();
        for count in (1..=all.len()).rev() {
            scratch.put(all.get(..count).unwrap_or_default());
            kinds.push(scratch.clipboard.read()?);
        }
        let last = kinds.pop().flatten();
        assert_eq!(
            kinds,
            [
                Some(ClipboardContent::Png(b"png".into())),
                Some(ClipboardContent::Html("<b>html</b>".into())),
                Some(ClipboardContent::Text("text".into())),
            ]
        );
        let Some(ClipboardContent::Png(png)) = last else {
            return Err(format!("只有 TIFF 时应当得到 PNG，得到 {last:?}").into());
        };
        let image =
            NSBitmapImageRep::imageRepWithData(&NSData::with_bytes(&png)).ok_or("PNG 打不开")?;
        assert!(png.starts_with(b"\x89PNG"));
        assert_eq!((image.pixelsWide(), image.pixelsHigh()), (2, 1));
        Ok(())
    }

    #[test]
    fn change_count_moves_with_every_write() -> TestResult {
        let mut scratch = Scratch::new();
        let before = scratch.clipboard.change_count()?;
        assert_eq!(scratch.clipboard.change_count()?, before);
        scratch
            .clipboard
            .write(&ClipboardContent::Text("同样的内容".into()))?;
        let once = scratch.clipboard.change_count()?;
        scratch
            .clipboard
            .write(&ClipboardContent::Text("同样的内容".into()))?;
        let twice = scratch.clipboard.change_count()?;
        assert!(before != once && once != twice);
        Ok(())
    }

    #[test]
    fn file_names_survive_unchanged() -> TestResult {
        let folder = TempFolder::new("clipboard-names")?;
        let mut paths = vec![folder.0.clone()];
        for name in [
            "空 格.txt",
            "中文é.txt",
            "a#b?c%d%20.txt",
            "a&b='\"<>;:.txt",
        ] {
            paths.push(folder.file(name)?);
        }
        let mut scratch = Scratch::new();
        scratch.clipboard.write_files(&paths)?;
        assert_eq!(scratch.clipboard.read_files()?, paths);
        let items = scratch.pb.pasteboardItems().ok_or("没有条目")?;
        assert_eq!(items.len(), paths.len());
        Ok(())
    }

    #[test]
    fn writing_no_files_changes_nothing() -> TestResult {
        let mut scratch = Scratch::new();
        scratch
            .clipboard
            .write(&ClipboardContent::Text("留着".into()))?;
        let before = scratch.clipboard.change_count()?;
        scratch.clipboard.write_files(&[])?;
        assert_eq!(scratch.clipboard.change_count()?, before);
        Ok(())
    }

    #[test]
    fn finder_references_become_real_paths() -> TestResult {
        let folder = TempFolder::new("clipboard-reference")?;
        let (kept, gone) = (folder.file("中 文#?%.txt")?, folder.file("gone.txt")?);
        let kept_url = reference_url(&kept).ok_or("没有引用地址")?;
        let gone_url = reference_url(&gone).ok_or("没有引用地址")?;
        assert!(kept_url.to_string().starts_with("file:///.file/id="));
        std::fs::remove_file(&gone)?;

        assert_eq!(local_path(&kept_url), Some(kept.clone()));
        assert_eq!(local_path(&gone_url), None);

        let mut scratch = Scratch::new();
        scratch.put_file_urls(&[&gone_url.to_string(), &kept_url.to_string()]);
        assert_eq!(scratch.clipboard.read_files()?, [kept]);
        scratch.put_file_urls(&[&gone_url.to_string()]);
        assert_eq!(scratch.clipboard.read_files()?, Vec::<PathBuf>::new());
        Ok(())
    }

    #[test]
    fn only_local_files_have_a_path() {
        let path = |url: &str| local_path(&NSString::from_str(url));
        assert_eq!(path("file:///tmp/a%20b"), Some("/tmp/a b".into()));
        assert_eq!(path("file://localhost/tmp/a"), Some("/tmp/a".into()));
        for url in [
            "file://server/share/a",
            "https://example.com/tmp/a",
            "/tmp/a",
            "乱写 %zz",
            "",
        ] {
            assert_eq!(path(url), None, "{url}");
        }
    }
}
