//! 接收目录里的名字、临时文件和清理。

use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::Duration;

use ms_proto::Uuid;

const TEMP_PREFIX: &str = ".fesilent-transfer-";
const TEMP_SUFFIX: &str = ".ms-part";
/// 这么久没动过的临时文件，不会还有人在写。
const LEFTOVER_AGE: Duration = Duration::from_secs(8 * 3600);
/// 两个系统的名字都不超过 255 个字，更长的只能是乱发的，不截断会白占内存。
const MAX_NAME: usize = 255;

/// 用户目录下的 `Downloads/FesilentMouse`。
pub fn default_receive_dir() -> Option<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
    Some(Path::new(&home).join("Downloads").join("FesilentMouse"))
}

/// 目录里还没有的名字：`报告.pdf` 已经有了，就是 `报告 (1).pdf`。
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    free_paths(dir, name)
        .next()
        .unwrap_or_else(|| dir.join(name))
}

/// 依次给出目录里还没有的名字。
fn free_paths(dir: &Path, name: &str) -> impl Iterator<Item = PathBuf> {
    // 开头的点不算扩展名，`.env` 的编号加在最后。
    let dot = name.rfind('.').filter(|dot| *dot > 0);
    let (stem, extension) = name.split_at(dot.unwrap_or(name.len()));
    let numbered = (1u64..).map(move |n| format!("{stem} ({n}){extension}"));
    let paths = std::iter::once(name.to_owned()).chain(numbered);
    paths
        .map(|name| dir.join(name))
        .filter(|path| path.symlink_metadata().is_err())
}

/// 把对端给的名字变成一个能放心用在任何系统上的文件名。
pub fn clean_name(name: &str) -> String {
    let safe = |c: char| match c {
        '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
        c if c.is_control() => '_',
        c => c,
    };
    let name: String = name.chars().take(MAX_NAME).map(safe).collect();
    match name.trim_end_matches(['.', ' ']) {
        "" => "file".to_owned(),
        name if is_device(name) || name.starts_with(TEMP_PREFIX) => format!("_{name}"),
        name => name.to_owned(),
    }
}

/// Windows 把这些名字当成设备，带扩展名也一样。
fn is_device(name: &str) -> bool {
    let main = name.split('.').next().unwrap_or_default();
    let main = main.trim_end().to_ascii_uppercase();
    let port = main.strip_prefix("COM").or(main.strip_prefix("LPT"));
    matches!(main.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || port.is_some_and(|port| matches!(port.as_bytes(), [b'1'..=b'9']))
}

/// 正在收的临时文件的路径；没有改成正式名字就丢掉时，从磁盘上删掉。
pub struct TempFile(PathBuf);

impl TempFile {
    /// 在 `dir` 里新建一个，目录没有就建。
    pub fn create(dir: &Path) -> io::Result<(Self, File)> {
        fs::create_dir_all(dir)?;
        let name = format!("{TEMP_PREFIX}{}{TEMP_SUFFIX}", Uuid::new_v4());
        let path = dir.join(name);
        let file = File::create_new(&path)?;
        Ok((Self(path), file))
    }

    /// 改成正式名字，已经有同名的就编号；返回最后的路径。
    pub fn place(self, name: &str) -> io::Result<PathBuf> {
        let dir = self.0.parent().unwrap_or(Path::new(""));
        for path in free_paths(dir, name) {
            // 改名会盖掉同名文件，所以先占住名字；占不到说明刚被别人用了，换下一个。
            match File::create_new(&path) {
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                claimed => drop(claimed?),
            }
            let renamed = fs::rename(&self.0, &path);
            if renamed.is_err() {
                remove(&path);
            }
            return renamed.map(|()| path);
        }
        Err(ErrorKind::AlreadyExists.into())
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        remove(&self.0);
    }
}

/// 删掉一个文件，返回删成了没有；本来就没有的不用记日志。
fn remove(path: &Path) -> bool {
    let result = fs::remove_file(path);
    if let Err(error) = &result
        && error.kind() != ErrorKind::NotFound
    {
        tracing::warn!("删不掉 {}：{error}", path.display());
    }
    result.is_ok()
}

/// 清理以前没来得及删的临时文件。
pub fn remove_leftovers(dir: &Path) {
    // 目录还没有就没什么可清理的。
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    let leftovers = entries.filter(|entry| is_leftover(entry).unwrap_or(false));
    let removed = leftovers.filter(|entry| remove(&entry.path())).count();
    if removed > 0 {
        tracing::info!("清理了 {removed} 个没收完的临时文件：{}", dir.display());
    }
}

/// 只认我们自己写出的那种名字，再宽一点就可能删到用户的文件；看不出来的返回 `None`。
fn is_leftover(entry: &fs::DirEntry) -> Option<bool> {
    let name = entry.file_name().into_string().ok()?;
    let id = name.strip_prefix(TEMP_PREFIX)?.strip_suffix(TEMP_SUFFIX)?;
    let ours = Uuid::try_parse(id).ok()?.to_string() == id;
    let meta = entry.metadata().ok()?;
    let idle = meta.modified().ok()?.elapsed().ok()?;
    Some(ours && meta.is_file() && idle >= LEFTOVER_AGE)
}
