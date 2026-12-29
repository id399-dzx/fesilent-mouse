//! Windows 剪贴板。

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::thread::sleep;
use std::time::Duration;

use ms_platform::{ClipboardAccess, ClipboardContent, PlatformError, Result};
use tracing::warn;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::{Error, PCWSTR, w};

use crate::clipboard_fmt::{Format, decode_without_png, dropfiles, encode};

/// 系统剪贴板。
pub struct WinClipboard;

impl ClipboardAccess for WinClipboard {
    fn change_count(&mut self) -> Result<u64> {
        // SAFETY: 没有参数，也不要求先打开剪贴板。
        Ok(unsafe { GetClipboardSequenceNumber() }.into())
    }

    fn read_files(&mut self) -> Result<Vec<PathBuf>> {
        Ok(OpenedClipboard::open()?.files())
    }

    fn write_files(&mut self, paths: &[PathBuf]) -> Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        let data = dropfiles(paths.iter().map(|path| path.as_os_str().encode_wide()));
        replace_clipboard(vec![Prepared::new(CF_HDROP.0.into(), &data)?])
    }

    fn read(&mut self) -> Result<Option<ClipboardContent>> {
        // 密码管理器用它标记不该被别的软件记下来的内容。
        let concealed = registered(w!("Clipboard Viewer Ignore"))?;
        let clipboard = OpenedClipboard::open()?;
        // SAFETY: 只传一个编号，没有这种格式时返回失败。
        if unsafe { IsClipboardFormatAvailable(concealed) }.is_ok() {
            return Ok(None);
        }
        if let Some(png) = clipboard.bytes(Format::Png) {
            return Ok(Some(ClipboardContent::Png(png)));
        }
        let others = [Format::Dib, Format::Html, Format::Text];
        let [dib, html, text] = others.map(|format| clipboard.bytes(format));
        // 转换整屏截图要几十毫秒，先把剪贴板还给别的程序。
        drop(clipboard);
        Ok(decode_without_png(dib, html, text))
    }

    fn write(&mut self, content: &ClipboardContent) -> Result<()> {
        let formats = encode(content).into_iter();
        let items = formats.map(|(format, data)| Prepared::new(format_id(format)?, &data));
        replace_clipboard(items.collect::<Result<_>>()?)
    }
}

fn failed(action: &str, error: &Error) -> PlatformError {
    PlatformError::Api(format!("{action}：{error}"))
}

fn format_id(format: Format) -> Result<u32> {
    match format {
        Format::Png => registered(w!("PNG")),
        Format::Dib => Ok(CF_DIB.0.into()),
        Format::Html => registered(w!("HTML Format")),
        Format::Text => Ok(CF_UNICODETEXT.0.into()),
    }
}

/// 注册名对应的格式编号；同一个名字在所有程序里得到同一个编号。
fn registered(name: PCWSTR) -> Result<u32> {
    // SAFETY: 名字都来自 `w!`，是以 NUL 结尾的常量。
    match unsafe { RegisterClipboardFormatW(name) } {
        0 => Err(failed("注册剪贴板格式失败", &Error::from_win32())),
        format => Ok(format),
    }
}

/// 数据都准备好了才打开剪贴板，占着它的时间越短越好。
fn replace_clipboard(items: Vec<Prepared>) -> Result<()> {
    let _opened = OpenedClipboard::open()?;
    // SAFETY: 剪贴板正由本线程开着。
    unsafe { EmptyClipboard() }.map_err(|error| failed("清空剪贴板失败", &error))?;
    items.into_iter().try_for_each(Prepared::hand_over)
}

/// 正由本线程开着的剪贴板；离开作用域就关上。
struct OpenedClipboard;

impl OpenedClipboard {
    fn open() -> Result<Self> {
        let mut attempt = 1;
        loop {
            // SAFETY: 窗口可以为空；打开成功后一定由 `Drop` 关上。
            match unsafe { OpenClipboard(None) } {
                Ok(()) => return Ok(Self),
                Err(error) if attempt == 10 => return Err(failed("打不开剪贴板", &error)),
                // 多半是别的程序正占着，很快会放开。
                Err(_) => sleep(Duration::from_millis(20)),
            }
            attempt += 1;
        }
    }

    /// 这种格式的数据；没有或是空的返回 `None`。末尾可能带着系统凑整的多余字节。
    fn bytes(&self, format: Format) -> Option<Vec<u8>> {
        let format = format_id(format).ok()?;
        // SAFETY: 剪贴板正由本线程开着。
        let handle = unsafe { GetClipboardData(format) }.ok()?;
        let memory = HGLOBAL(handle.0);
        // SAFETY: 句柄归系统所有，剪贴板关上之前一直有效；这里只锁定、复制、解锁，不释放。
        // 锁定成功时，指针后面有 `GlobalSize` 那么多字节可读，期间没有人会改。
        let bytes = unsafe {
            let start = GlobalLock(memory).cast::<u8>();
            if start.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(start, GlobalSize(memory)).to_vec();
            // 锁定次数减到 0 时也报「失败」，返回值没有用。
            let _ = GlobalUnlock(memory);
            bytes
        };
        (!bytes.is_empty()).then_some(bytes)
    }

    fn files(&self) -> Vec<PathBuf> {
        // SAFETY: 剪贴板正由本线程开着。
        let Ok(handle) = (unsafe { GetClipboardData(CF_HDROP.0.into()) }) else {
            return Vec::new();
        };
        // SAFETY: `CF_HDROP` 的句柄就是 `HDROP`，归系统所有，剪贴板关上之前一直有效；
        // 写入的长度由缓冲区的切片决定，不会越界。
        let query = |index, name: Option<&mut [u16]>| unsafe {
            DragQueryFileW(HDROP(handle.0), index, name)
        };
        let path = |index| {
            // 先问长度再取：路径可能超过 260 个字符。长度不含结尾的 NUL。
            let len = usize::try_from(query(index, None)).unwrap_or_default();
            let mut name = vec![0; len + 1];
            let copied = query(index, Some(&mut name));
            name.truncate(usize::try_from(copied).unwrap_or_default());
            PathBuf::from(OsString::from_wide(&name))
        };
        // 序号为全 1 时返回文件的个数。
        (0..query(u32::MAX, None)).map(path).collect()
    }
}

impl Drop for OpenedClipboard {
    fn drop(&mut self) {
        // SAFETY: 有这个值就说明剪贴板由本线程开着。
        if let Err(error) = unsafe { CloseClipboard() } {
            warn!("关不上剪贴板：{error}");
        }
    }
}

/// 装好数据、还没交给剪贴板的内存；没交出去就由 `Drop` 释放。
struct Prepared {
    format: u32,
    memory: HGLOBAL,
}

impl Prepared {
    fn new(format: u32, data: &[u8]) -> Result<Self> {
        // SAFETY: 剪贴板只收 `GMEM_MOVEABLE` 的内存。
        let memory = unsafe { GlobalAlloc(GMEM_MOVEABLE, data.len()) }
            .map_err(|error| failed("申请剪贴板内存失败", &error))?;
        let prepared = Self { format, memory };
        // SAFETY: 内存刚申请到，只有这里在用，长度不小于 `data`；锁定成功指针才有效。
        unsafe {
            let start = GlobalLock(memory).cast::<u8>();
            if start.is_null() {
                return Err(failed("锁定剪贴板内存失败", &Error::from_win32()));
            }
            start.copy_from_nonoverlapping(data.as_ptr(), data.len());
            // 锁定次数减到 0 时也报「失败」，返回值没有用。
            let _ = GlobalUnlock(memory);
        }
        Ok(prepared)
    }

    /// 要在剪贴板开着的时候调用。
    fn hand_over(self) -> Result<()> {
        // SAFETY: 内存是 `GMEM_MOVEABLE` 的，已经解锁，之后也不再使用。
        unsafe { SetClipboardData(self.format, Some(HANDLE(self.memory.0))) }
            .map_err(|error| failed("写入剪贴板失败", &error))?;
        // 成功后内存归系统，不能再释放。
        std::mem::forget(self);
        Ok(())
    }
}

impl Drop for Prepared {
    fn drop(&mut self) {
        // SAFETY: 能走到这里，说明内存没有交给系统，仍归自己。
        // `windows` 把成功时返回的空句柄当成错误，返回值没有用。
        let _ = unsafe { GlobalFree(Some(self.memory)) };
    }
}

/// 会改掉系统剪贴板，所以平时不跑；只在 CI 的 Windows 机器上跑（见 build.yml）。
/// 每种内容都让系统自带的 PowerShell 读一次、写一次，证明别的程序也认。
#[cfg(test)]
mod real_clipboard {
    use std::error::Error as StdError;
    use std::process::Command;
    use std::{env, fs, result};

    use super::*;

    type TestResult<T = ()> = result::Result<T, Box<dyn StdError>>;

    const TEXT: &str = "第一行\r\n表情😀 a&b";

    fn powershell(script: &str) -> TestResult<String> {
        let script = format!(
            "$ErrorActionPreference='Stop'; Add-Type -AssemblyName System.Windows.Forms,System.Drawing; {script}"
        );
        let output = Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", &script])
            .output()?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into());
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    /// PowerShell 输出中文要看系统语言，改成输出每个字的编号来比。
    fn codes(text: &str) -> String {
        let units: Vec<_> = text.encode_utf16().map(|unit| unit.to_string()).collect();
        units.join(",")
    }

    fn png(width: u32, height: u32, pixel: [u8; 4]) -> TestResult<Vec<u8>> {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let pixels = usize::try_from(width * height)?;
        encoder
            .write_header()?
            .write_image_data(&pixel.repeat(pixels))?;
        Ok(bytes)
    }

    #[test]
    #[ignore = "会改掉系统剪贴板，只在 CI 上跑"]
    fn text() -> TestResult {
        let mut clipboard = WinClipboard;
        let before = clipboard.change_count()?;
        clipboard.write(&ClipboardContent::Text(TEXT.into()))?;
        assert_ne!(clipboard.change_count()?, before);
        assert_eq!(clipboard.read()?, Some(ClipboardContent::Text(TEXT.into())));
        assert!(clipboard.read_files()?.is_empty());
        let seen = powershell("[int[]][char[]](Get-Clipboard -Raw) -join ','")?;
        assert_eq!(seen, codes(TEXT));

        powershell("Set-Clipboard -Value '别的程序写的'")?;
        assert_eq!(
            clipboard.read()?,
            Some(ClipboardContent::Text("别的程序写的".into()))
        );
        Ok(())
    }

    #[test]
    #[ignore = "会改掉系统剪贴板，只在 CI 上跑"]
    fn html() -> TestResult {
        let mut clipboard = WinClipboard;
        let content = ClipboardContent::Html("<p>中</p><p>文</p>".into());
        clipboard.write(&content)?;
        assert_eq!(clipboard.read()?, Some(content));
        let seen = powershell(
            "[int[]][char[]](Get-Clipboard -Raw) -join ','; [Windows.Forms.Clipboard]::ContainsText('Html')",
        )?;
        assert_eq!(
            seen.replace("\r\n", " "),
            format!("{} True", codes("中\n文"))
        );
        Ok(())
    }

    #[test]
    #[ignore = "会改掉系统剪贴板，只在 CI 上跑"]
    fn picture() -> TestResult {
        let mut clipboard = WinClipboard;
        let orange = png(3, 2, [255, 128, 0, 255])?;
        clipboard.write(&ClipboardContent::Png(orange.clone()))?;
        let Some(ClipboardContent::Png(back)) = clipboard.read()? else {
            return Err("读回来的不是图片".into());
        };
        assert!(back.starts_with(&orange));
        let seen = powershell(
            "$i=Get-Clipboard -Format Image; \"$($i.Width)x$($i.Height) $($i.GetPixel(2,1).ToArgb().ToString('x8'))\"",
        )?;
        assert_eq!(seen, "3x2 ffff8000");

        // 截图工具多半只放位图，没有 PNG。
        powershell(
            "$b=New-Object Drawing.Bitmap 4,3; $b.SetPixel(1,2,[Drawing.Color]::Red); [Windows.Forms.Clipboard]::SetImage($b)",
        )?;
        let Some(ClipboardContent::Png(shot)) = clipboard.read()? else {
            return Err("截图没有读成图片".into());
        };
        let mut reader = png::Decoder::new(std::io::Cursor::new(shot)).read_info()?;
        let mut pixels = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut pixels)?;
        assert_eq!((info.width, info.height), (4, 3));
        let channels = info.color_type.samples();
        let at = (2 * 4 + 1) * channels;
        assert_eq!(pixels.get(at..at + 3), Some([255, 0, 0].as_slice()));
        Ok(())
    }

    #[test]
    #[ignore = "会改掉系统剪贴板，只在 CI 上跑"]
    fn files() -> TestResult {
        let mut clipboard = WinClipboard;
        let dir = env::temp_dir().join("fesilent 剪贴板测试");
        fs::create_dir_all(&dir)?;
        // 临时目录可能是短名，换成完整的再比。
        let full = |path: &PathBuf| fs::canonicalize(path);
        let paths = ["报告 1.txt", "图#%片.png"].map(|name| dir.join(name));
        for path in &paths {
            fs::write(path, "x")?;
        }
        clipboard.write_files(&paths)?;
        assert_eq!(clipboard.read_files()?, paths);
        let seen = powershell(
            "$n=([Windows.Forms.Clipboard]::GetFileDropList() | ForEach-Object { [IO.Path]::GetFileName($_) }) -join '|'; [int[]][char[]]$n -join ','",
        )?;
        assert_eq!(seen, codes("报告 1.txt|图#%片.png"));

        clipboard.write(&ClipboardContent::Text("换掉".into()))?;
        let [first, second] = paths.each_ref().map(|path| path.display());
        powershell(&format!("Set-Clipboard -LiteralPath '{first}','{second}'"))?;
        let back: Vec<_> = clipboard
            .read_files()?
            .iter()
            .map(full)
            .collect::<result::Result<_, _>>()?;
        let expected: Vec<_> = paths.iter().map(full).collect::<result::Result<_, _>>()?;
        assert_eq!(back, expected);
        fs::remove_dir_all(&dir)?;
        Ok(())
    }

    /// 资源管理器这类软件复制时先不给数据（`OleSetClipboard`），有人来读才给；那一读序号就变，
    /// 再读就不变了。`ms-app` 靠这一点分清「给数据」和「用户又复制了一次」（F-1123）。
    #[test]
    #[ignore = "会改掉系统剪贴板，只在 CI 上跑"]
    fn files_given_on_read_settle_after_one_read() -> TestResult {
        let mut clipboard = WinClipboard;
        let file = env::temp_dir().join("fesilent-given-on-read.txt");
        fs::write(&file, "x")?;
        clipboard.write(&ClipboardContent::Text("before".into()))?;
        let before = clipboard.change_count()?;
        // 复制的那个程序要一直在，还要收消息，才给得出数据。
        let script = format!(
            "$ErrorActionPreference='Stop'; Add-Type -AssemblyName System.Windows.Forms; \
             $files=New-Object Collections.Specialized.StringCollection; $null=$files.Add('{}'); \
             $data=New-Object Windows.Forms.DataObject; $data.SetFileDropList($files); $data.SetText('one'); \
             [Windows.Forms.Clipboard]::SetDataObject($data,$false); \
             $end=(Get-Date).AddSeconds(60); \
             while((Get-Date) -lt $end){{[Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 10}}",
            file.display()
        );
        let mut copier = Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", &script])
            .spawn()?;
        let checked = (|| -> TestResult {
            let mut waited = 0;
            while clipboard.change_count()? == before {
                waited += 1;
                if waited > 300 {
                    return Err("等不到复制".into());
                }
                sleep(Duration::from_millis(100));
            }
            // 复制的那一下可能分几步写进去，等它写完。
            sleep(Duration::from_millis(500));
            let copied = clipboard.change_count()?;
            assert_eq!(clipboard.read_files()?.len(), 1);
            let given = clipboard.change_count()?;
            println!("复制后 {copied}，读过一次 {given}");
            assert_ne!(given, copied, "读的那一下序号没有变");
            for _ in 0..3 {
                assert_eq!(clipboard.read_files()?.len(), 1);
            }
            assert_eq!(clipboard.change_count()?, given);
            powershell(
                "$d=[Windows.Forms.Clipboard]::GetDataObject(); foreach($f in $d.GetFormats()){$null=$d.GetData($f)}",
            )?;
            println!("在本机粘贴过 {}", clipboard.change_count()?);
            Ok(())
        })();
        copier.kill()?;
        copier.wait()?;
        fs::remove_file(&file)?;
        checked
    }

    #[test]
    #[ignore = "会改掉系统剪贴板，只在 CI 上跑"]
    fn concealed_content_is_left_alone() -> TestResult {
        let ignore = registered(w!("Clipboard Viewer Ignore"))?;
        let password = crate::clipboard_fmt::text_to_utf16("密码");
        replace_clipboard(vec![
            Prepared::new(CF_UNICODETEXT.0.into(), &password)?,
            Prepared::new(ignore, &[1])?,
        ])?;
        assert_eq!(WinClipboard.read()?, None);
        Ok(())
    }
}
