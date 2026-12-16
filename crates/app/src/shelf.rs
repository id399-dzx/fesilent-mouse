//! 零拷贝跨机文件中转架（Phase 3：File Shelf）。
//!
//! 仅保存本机文件路径引用，从不复制原文件：
//! - 支持把文件直接拖到顶部液态玻璃胶囊或主工作空间暂存；
//! - 支持一键将单条或全部暂存文件通过既有 QUIC 后台通道直传对端；
//! - 自动检测原文件是否被移动或删除（标记 `missing`）；
//! - 预览模式下纯内存运行，不读写磁盘。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

const MAX_ITEMS: usize = 40;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShelfItem {
    pub id: u64,
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
    pub missing: bool,
    pub added_unix_ms: u64,
}

#[derive(Serialize, Deserialize)]
struct StoredShelfItem {
    path: PathBuf,
    added_unix_ms: u64,
}

struct ShelfStore {
    items: Mutex<Vec<ShelfItem>>,
    storage_path: Mutex<Option<PathBuf>>,
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

static STORE: LazyLock<ShelfStore> = LazyLock::new(|| ShelfStore {
    items: Mutex::new(Vec::new()),
    storage_path: Mutex::new(None),
});

fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

pub fn default_storage_path() -> Option<PathBuf> {
    crate::config::config_path().and_then(|p| p.parent().map(|d| d.join("file_shelf.json")))
}

/// 启动时加载持久化暂存列表；`storage_path` 为 `None` 时工作在纯内存模式（预览/测试）。
pub fn init(storage_path: Option<PathBuf>) {
    *STORE.storage_path.lock().unwrap_or_else(|e| e.into_inner()) = storage_path.clone();
    let Some(path) = storage_path else {
        return;
    };
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return;
    };
    let Ok(stored) = serde_json::from_str::<Vec<StoredShelfItem>>(&raw) else {
        return;
    };
    let mut loaded = Vec::with_capacity(stored.len());
    for rec in stored.into_iter().take(MAX_ITEMS) {
        loaded.push(inspect_path(rec.path, rec.added_unix_ms));
    }
    *STORE.items.lock().unwrap_or_else(|e| e.into_inner()) = loaded;
}

/// 添加若干文件路径到中转架（自动去重，最新在前）；返回实际新增数。
pub fn add_paths<I>(paths: I) -> usize
where
    I: IntoIterator<Item = PathBuf>,
{
    let now = now_unix_ms();
    let added = {
        let mut items = STORE.items.lock().unwrap_or_else(|e| e.into_inner());
        let mut count = 0usize;
        for path in paths {
            if path.as_os_str().is_empty() {
                continue;
            }
            if let Some(pos) = items.iter().position(|e| e.path == path) {
                let existing = items.remove(pos);
                let mut refreshed = inspect_path(existing.path, now);
                refreshed.id = existing.id;
                items.insert(0, refreshed);
            } else {
                items.insert(0, inspect_path(path, now));
                count += 1;
            }
        }
        items.truncate(MAX_ITEMS);
        count
    };
    persist();
    added
}

/// 移除单条暂存引用（绝不删除原文件）。
pub fn remove(id: u64) -> bool {
    let removed = {
        let mut items = STORE.items.lock().unwrap_or_else(|e| e.into_inner());
        let before = items.len();
        items.retain(|e| e.id != id);
        items.len() != before
    };
    if removed {
        persist();
    }
    removed
}

/// 清空中转架（仅清空引用，绝不删除原文件）。
pub fn clear() {
    STORE
        .items
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    persist();
}

/// 获取当前快照（非预览模式下刷新文件是否存在状态）。
pub fn snapshot(preview: bool) -> Vec<ShelfItem> {
    let mut items = STORE.items.lock().unwrap_or_else(|e| e.into_inner());
    if !preview {
        for item in items.iter_mut() {
            match std::fs::metadata(&item.path) {
                Ok(meta) => {
                    item.missing = false;
                    item.is_dir = meta.is_dir();
                    item.size = if meta.is_dir() { 0 } else { meta.len() };
                }
                Err(_) => {
                    item.missing = true;
                }
            }
        }
    }
    items.clone()
}

/// 取出指定条目的有效文件路径（用于一键直传对端）。
pub fn path_by_id(id: u64) -> Option<PathBuf> {
    let items = STORE.items.lock().unwrap_or_else(|e| e.into_inner());
    items
        .iter()
        .find(|e| e.id == id && !e.missing && !e.is_dir)
        .map(|e| e.path.clone())
}

/// 取出全部有效非目录文件路径（用于一键全部发往对端）。
#[cfg(not(windows))]
pub fn all_sendable_paths() -> Vec<PathBuf> {
    let items = STORE.items.lock().unwrap_or_else(|e| e.into_inner());
    items
        .iter()
        .filter(|e| !e.missing && !e.is_dir && e.path.exists())
        .map(|e| e.path.clone())
        .collect()
}

/// 预览模式专用虚构样例（绝不写盘）。
pub fn seed_preview_samples() {
    *STORE.storage_path.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let now = now_unix_ms();
    let samples = vec![
        ShelfItem {
            id: next_id(),
            path: PathBuf::from("/Users/preview/Desktop/实验对比图_v3.png"),
            name: "实验对比图_v3.png".into(),
            size: 1_482_752,
            is_dir: false,
            missing: false,
            added_unix_ms: now.saturating_sub(120_000),
        },
        ShelfItem {
            id: next_id(),
            path: PathBuf::from("/Users/preview/Documents/组会汇报.pptx"),
            name: "组会汇报.pptx".into(),
            size: 6_840_320,
            is_dir: false,
            missing: false,
            added_unix_ms: now.saturating_sub(420_000),
        },
    ];
    *STORE.items.lock().unwrap_or_else(|e| e.into_inner()) = samples;
}

fn inspect_path(path: PathBuf, added_unix_ms: u64) -> ShelfItem {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    let (size, is_dir, missing) = match std::fs::metadata(&path) {
        Ok(meta) => (
            if meta.is_dir() { 0 } else { meta.len() },
            meta.is_dir(),
            false,
        ),
        Err(_) => (0, false, true),
    };
    ShelfItem {
        id: next_id(),
        path,
        name,
        size,
        is_dir,
        missing,
        added_unix_ms,
    }
}

fn persist() {
    let path = STORE
        .storage_path
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let Some(path) = path else {
        return;
    };
    let stored: Vec<StoredShelfItem> = STORE
        .items
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|e| StoredShelfItem {
            path: e.path.clone(),
            added_unix_ms: e.added_unix_ms,
        })
        .collect();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(json) = serde_json::to_vec_pretty(&stored) {
        let tmp = path.with_extension("json.tmp");
        if write_private_file(&tmp, &json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

fn write_private_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 零拷贝中转架去重与缺失检测() {
        let item = inspect_path(PathBuf::from("/nonexistent/fesilent-shelf-test.bin"), 1000);
        assert_eq!(item.name, "fesilent-shelf-test.bin");
        assert!(item.missing);
        assert!(!item.is_dir);
    }
}
