//! 跨机剪贴板工作台内核（Phase 2 升级，沿用 T-808 隐私边界）：
//!
//! - 普通历史默认仅存内存、退出软件自动清空；用户可在设置中按需改为本地保留 1 / 7 / 30 天。
//! - 收藏夹与常用短语单独本地持久化（`clipboard/favorites.json`），不会被「清空历史」误删。
//! - 自动识别语义类型（纯文本 / 链接 / 代码 / 颜色值 / 图片尺寸与缩略图），支持全文搜索、
//!   备注、单条删除、收藏置顶、新建常用短语与 Windows 截图双写去重。
//! - 预览模式下绝不读写磁盘。

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use ms_platform::ClipboardContent;
use serde::{Deserialize, Serialize};

/// 默认保留条数（config.json `clip_history`；0 = 关闭历史记录，但仍可使用收藏短语）。
pub const DEFAULT_CAP: usize = 50;

/// 单条可回填/直贴的内容上限：4 MiB（覆盖常见高清截图）。
const REFILL_MAX: usize = 4 * 1024 * 1024;

/// 单行预览最长字符数（按字符截断，多字节安全）。
const PREVIEW_CHARS: usize = 80;

/// 多行摘录最长字符数。
const EXCERPT_CHARS: usize = 220;

/// 缩略图最大尺寸（像素）。
const THUMB_MAX_W: u32 = 160;
const THUMB_MAX_H: u32 = 96;

/// 普通历史保留策略（config.json `clip_retention`，默认退出清空）。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipRetention {
    #[default]
    SessionOnly,
    Days1,
    Days7,
    Days30,
}

impl ClipRetention {
    pub const ALL: [Self; 4] = [Self::SessionOnly, Self::Days1, Self::Days7, Self::Days30];

    pub fn label(self) -> &'static str {
        match self {
            Self::SessionOnly => "退出清空",
            Self::Days1 => "保留 1 天",
            Self::Days7 => "保留 7 天",
            Self::Days30 => "保留 30 天",
        }
    }

    pub fn days(self) -> Option<u64> {
        match self {
            Self::SessionOnly => None,
            Self::Days1 => Some(1),
            Self::Days7 => Some(7),
            Self::Days30 => Some(30),
        }
    }

    fn max_age_ms(self) -> Option<u64> {
        self.days().map(|d| d.saturating_mul(86_400_000))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Text,
    Html,
    Png,
}

/// 条目的语义视觉分类：决定快捷胶囊与共享页的富预览样式。
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SemanticKind {
    PlainText,
    Link { domain: String },
    Code,
    Color { rgb: [u8; 3], label: String },
    Image { width: u32, height: u32 },
}

/// 预解码降采样后的图片缩略图（RGBA8），供 UI 上传一次纹理缓存。
#[derive(Clone, Debug)]
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone)]
pub struct Entry {
    pub id: u64,
    pub kind: Kind,
    pub semantic: SemanticKind,
    /// 单行摘要：文本/HTML 取首个非空行；图片为尺寸与大小提示。
    pub preview: String,
    /// 最多 3 行的展开摘要。
    pub excerpt: String,
    /// 完整内容；超过 [`REFILL_MAX`] 为 None（UI 显示「仅预览」）。
    pub refill: Option<ClipboardContent>,
    /// 图片缩略图（仅 PNG 且解码成功时为 Some）。
    pub thumbnail: Option<Arc<Thumbnail>>,
    pub bytes: usize,
    /// true = 对端同步来的；false = 本机发出或本机创建的短语。
    pub from_peer: bool,
    /// 收藏/常用短语：不受「清空历史」和容量上限淘汰，本地持久化保存。
    pub pinned: bool,
    /// 是否为用户直接新建的常用短语。
    pub phrase: bool,
    /// 用户可选备注，搜索时同步匹配。
    pub note: Option<String>,
    /// 记录时间（Unix 毫秒）。
    pub created_unix_ms: u64,
    content_hash: u64,
}

/// 新内容进入剪贴板同步通道时的轻提示载荷（供顶部液态玻璃胶囊显示）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipNotice {
    pub from_peer: bool,
    pub title: String,
    pub detail: String,
    pub is_image: bool,
    pub color_rgb: Option<[u8; 3]>,
}

pub type ClipListener = Box<dyn Fn(ClipNotice) + Send + Sync>;

struct Hist {
    items: Mutex<Vec<Entry>>,
    cap: AtomicUsize,
    retention: Mutex<ClipRetention>,
    storage_dir: Mutex<Option<PathBuf>>,
    listener: Mutex<Option<ClipListener>>,
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

static HIST: LazyLock<Hist> = LazyLock::new(|| Hist {
    items: Mutex::new(Vec::new()),
    cap: AtomicUsize::new(DEFAULT_CAP),
    retention: Mutex::new(ClipRetention::SessionOnly),
    storage_dir: Mutex::new(None),
    listener: Mutex::new(None),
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

fn lock_items() -> std::sync::MutexGuard<'static, Vec<Entry>> {
    HIST.items.lock().unwrap_or_else(|e| e.into_inner())
}

/// 剪贴板持久化根目录（与 config.json 同级下的 `clipboard/`）。
pub fn default_storage_dir() -> Option<PathBuf> {
    crate::config::config_path().and_then(|p| p.parent().map(|dir| dir.join("clipboard")))
}

/// 注册跨机剪贴板新条目回调（用于顶部状态胶囊微提示）。
pub fn set_listener(listener: Option<ClipListener>) {
    *HIST.listener.lock().unwrap_or_else(|e| e.into_inner()) = listener;
}

fn emit_notice(entry: &Entry) {
    let notice = ClipNotice {
        from_peer: entry.from_peer,
        title: if entry.from_peer {
            "收到对端剪贴板".into()
        } else {
            "已同步剪贴板".into()
        },
        detail: match &entry.semantic {
            SemanticKind::Image { width, height } if *width > 0 && *height > 0 => {
                format!("图片 {width}×{height} · {}", human_bytes(entry.bytes))
            }
            SemanticKind::Image { .. } => format!("图片 · {}", human_bytes(entry.bytes)),
            SemanticKind::Color { label, .. } => format!("颜色 {label}"),
            _ => entry.preview.clone(),
        },
        is_image: entry.kind == Kind::Png,
        color_rgb: match &entry.semantic {
            SemanticKind::Color { rgb, .. } => Some(*rgb),
            _ => None,
        },
    };
    if let Some(cb) = HIST
        .listener
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
    {
        cb(notice);
    }
}

/// 应用启动时初始化容量、保留策略和持久化目录，并加载已保存的收藏与未过期历史。
/// `storage_dir` 为 `None` 时工作在纯内存模式（预览/测试）。
pub fn init(cap: usize, retention: ClipRetention, storage_dir: Option<PathBuf>) {
    HIST.cap.store(cap, Ordering::Release);
    *HIST.retention.lock().unwrap_or_else(|e| e.into_inner()) = retention;
    *HIST.storage_dir.lock().unwrap_or_else(|e| e.into_inner()) = storage_dir.clone();

    let Some(dir) = storage_dir else {
        return;
    };
    let now = now_unix_ms();
    let mut loaded = Vec::new();
    if let Ok(favs) = load_records(&dir, &dir.join("favorites.json")) {
        for mut e in favs {
            e.pinned = true;
            loaded.push(e);
        }
    }
    if let Some(max_age) = retention.max_age_ms() {
        if let Ok(hist) = load_records(&dir, &dir.join("history.json")) {
            for e in hist {
                if !e.pinned && now.saturating_sub(e.created_unix_ms) <= max_age {
                    loaded.push(e);
                }
            }
        }
    } else {
        // 退出清空模式：若之前开启过持久化，启动时清理旧普通历史文件。
        let _ = std::fs::remove_file(dir.join("history.json"));
    }
    loaded.sort_by_key(|e| std::cmp::Reverse(e.created_unix_ms));
    trim_unpinned(&mut loaded, cap);
    *lock_items() = loaded;
    if retention != ClipRetention::SessionOnly {
        persist_all();
    }
}

/// 更新容量上限；0 = 关闭普通历史（收藏短语保留）。
pub fn set_cap(cap: usize) {
    HIST.cap.store(cap, Ordering::Release);
    {
        let mut items = lock_items();
        trim_unpinned(&mut items, cap);
    }
    persist_all();
}

/// 更新保留策略；切回 `SessionOnly` 时立刻删除磁盘上的普通历史文件，收藏夹不受影响。
pub fn set_retention(retention: ClipRetention) {
    *HIST.retention.lock().unwrap_or_else(|e| e.into_inner()) = retention;
    if let Some(max_age) = retention.max_age_ms() {
        let now = now_unix_ms();
        let mut items = lock_items();
        items.retain(|e| e.pinned || now.saturating_sub(e.created_unix_ms) <= max_age);
    }
    persist_all();
}

/// 记录一条经同步的剪贴板内容（进程级单例入口）。
pub fn record(c: &ClipboardContent, from_peer: bool) {
    let cap = HIST.cap.load(Ordering::Acquire);
    let now = now_unix_ms();
    let recorded = {
        let mut items = lock_items();
        let inserted = record_into(&mut items, cap, c, from_peer, now);
        inserted.then(|| items.first().cloned()).flatten()
    };
    if let Some(entry) = recorded {
        persist_all();
        emit_notice(&entry);
    }
}

/// 新建一条常用短语（直接置顶收藏并本地持久化）。
pub fn add_phrase(text: &str, note: Option<String>) -> Option<u64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let content = ClipboardContent::Text(trimmed.to_owned());
    let mut entry = build_entry(&content, false, now_unix_ms());
    entry.pinned = true;
    entry.phrase = true;
    entry.note = normalize_note(note);
    let id = entry.id;
    {
        let mut items = lock_items();
        items.insert(0, entry);
    }
    persist_all();
    Some(id)
}

/// 切换某条记录的收藏状态（收藏后永久保存且不被清空历史误删）。
pub fn toggle_pin(id: u64) -> Option<bool> {
    let cap = HIST.cap.load(Ordering::Acquire);
    let pinned = {
        let mut items = lock_items();
        let entry = items.iter_mut().find(|e| e.id == id)?;
        entry.pinned = !entry.pinned;
        let state = entry.pinned;
        if !state {
            entry.phrase = false;
            trim_unpinned(&mut items, cap);
        }
        state
    };
    persist_all();
    Some(pinned)
}

/// 更新某条记录的备注文字。
pub fn set_note(id: u64, note: Option<String>) -> bool {
    let updated = {
        let mut items = lock_items();
        if let Some(entry) = items.iter_mut().find(|e| e.id == id) {
            entry.note = normalize_note(note);
            true
        } else {
            false
        }
    };
    if updated {
        persist_all();
    }
    updated
}

/// 删除单条记录（无论是普通历史还是收藏）。
pub fn remove(id: u64) -> bool {
    let removed = {
        let mut items = lock_items();
        let before = items.len();
        items.retain(|e| e.id != id);
        items.len() != before
    };
    if removed {
        persist_all();
    }
    removed
}

/// UI 快照（新的在前，收藏状态保存在字段中，调用方按需分组或筛选）。
pub fn snapshot() -> Vec<Entry> {
    let retention = *HIST.retention.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(max_age) = retention.max_age_ms() {
        let now = now_unix_ms();
        let mut items = lock_items();
        let before = items.len();
        items.retain(|e| e.pinned || now.saturating_sub(e.created_unix_ms) <= max_age);
        let snap = items.clone();
        drop(items);
        if snap.len() != before {
            persist_all();
        }
        return snap;
    }
    lock_items().clone()
}

/// 清空普通历史（保留已收藏条目与常用短语）。
#[cfg(not(windows))]
pub fn clear() {
    {
        let mut items = lock_items();
        items.retain(|e| e.pinned);
    }
    persist_all();
}

#[cfg(windows)]
pub fn clear_confirmed(ids: &[u64]) {
    // Preserve entries received or pinned while the dialog was open.
    retain_unconfirmed(&mut lock_items(), ids);
    persist_all();
}
#[cfg(windows)]
fn retain_unconfirmed(entries: &mut Vec<Entry>, ids: &[u64]) {
    entries.retain(|e| e.pinned || !ids.contains(&e.id));
}
/// 按关键词匹配条目（不区分大小写，覆盖摘要、正文、备注、域名、颜色值）。
pub fn matches_query(entry: &Entry, raw_query: &str) -> bool {
    let q = raw_query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    if entry.preview.to_lowercase().contains(&q) || entry.excerpt.to_lowercase().contains(&q) {
        return true;
    }
    if let Some(note) = &entry.note
        && note.to_lowercase().contains(&q)
    {
        return true;
    }
    match &entry.semantic {
        SemanticKind::Link { domain } if domain.to_lowercase().contains(&q) => return true,
        SemanticKind::Color { label, .. } if label.to_lowercase().contains(&q) => return true,
        SemanticKind::Image { width, height }
            if "图片 image png 截图".contains(&q)
                || format!("{width}x{height}").contains(&q)
                || format!("{width}×{height}").contains(&q) =>
        {
            return true;
        }
        _ => {}
    }
    if let Some(ClipboardContent::Text(s)) = &entry.refill
        && s.to_lowercase().contains(&q)
    {
        return true;
    }
    if let Some(ClipboardContent::Html(h)) = &entry.refill
        && ms_platform::html_to_text(h).to_lowercase().contains(&q)
    {
        return true;
    }
    false
}

/// 预览模式专用：注入丰富的虚构示例条目（含缩略图、代码、链接、色块与收藏短语），绝不写盘。
pub fn seed_preview_samples() {
    *HIST.storage_dir.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let now = now_unix_ms();
    let mut items = Vec::new();

    let mut fav = build_entry(
        &ClipboardContent::Text("ssh -i ~/.ssh/lab_key dev@192.168.1.32".into()),
        false,
        now.saturating_sub(18 * 60_000),
    );
    fav.pinned = true;
    fav.phrase = true;
    fav.note = Some("书房开发机登录命令".into());
    items.push(fav);

    let mut img = build_entry(
        &ClipboardContent::Png(make_preview_png()),
        true,
        now.saturating_sub(45_000),
    );
    img.note = Some("UI 液态玻璃截图".into());
    items.push(img);

    items.push(build_entry(
        &ClipboardContent::Text("https://github.com/id399-dzx/fesilent-mouse".into()),
        true,
        now.saturating_sub(3 * 60_000),
    ));

    items.push(build_entry(
        &ClipboardContent::Text("#4F46E5".into()),
        false,
        now.saturating_sub(6 * 60_000),
    ));

    items.push(build_entry(
        &ClipboardContent::Text(
            "fn spring_step(x: f32, target: f32, omega: f32) -> f32 {\n    x + (target - x) * (1.0 - (-omega * 0.016).exp())\n}"
                .into(),
        ),
        true,
        now.saturating_sub(12 * 60_000),
    ));

    *lock_items() = items;
}

/// 供界面展示相对时间（"刚刚"、"3 分钟前"、"2 小时前"、"3 天前"）。
pub fn relative_time(created_unix_ms: u64) -> String {
    let now = now_unix_ms();
    let diff_secs = now.saturating_sub(created_unix_ms) / 1000;
    if diff_secs < 30 {
        "刚刚".into()
    } else if diff_secs < 3600 {
        format!("{} 分钟前", (diff_secs / 60).max(1))
    } else if diff_secs < 86_400 {
        format!("{} 小时前", diff_secs / 3600)
    } else {
        format!("{} 天前", diff_secs / 86_400)
    }
}

fn normalize_note(note: Option<String>) -> Option<String> {
    note.and_then(|s| {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.chars().take(80).collect())
        }
    })
}

fn trim_unpinned(items: &mut Vec<Entry>, cap: usize) {
    let mut unpinned_seen = 0usize;
    items.retain(|entry| {
        if entry.pinned {
            return true;
        }
        if unpinned_seen < cap {
            unpinned_seen += 1;
            true
        } else {
            false
        }
    });
}

fn content_hash(c: &ClipboardContent) -> u64 {
    let mut hasher = DefaultHasher::new();
    match c {
        ClipboardContent::Text(s) => {
            0u8.hash(&mut hasher);
            s.hash(&mut hasher);
        }
        ClipboardContent::Html(s) => {
            1u8.hash(&mut hasher);
            s.hash(&mut hasher);
        }
        ClipboardContent::Png(b) => {
            2u8.hash(&mut hasher);
            b.hash(&mut hasher);
        }
    }
    hasher.finish()
}

fn build_entry(c: &ClipboardContent, from_peer: bool, created_unix_ms: u64) -> Entry {
    let (kind, bytes) = content_meta(c);
    let hash = content_hash(c);
    let (semantic, thumbnail) = analyze_content(c);
    let preview = preview_of(c, &semantic);
    let excerpt = excerpt_of(c, &preview);
    let refill = (bytes <= REFILL_MAX).then(|| c.clone());
    Entry {
        id: next_id(),
        kind,
        semantic,
        preview,
        excerpt,
        refill,
        thumbnail,
        bytes,
        from_peer,
        pinned: false,
        phrase: false,
        note: None,
        created_unix_ms,
        content_hash: hash,
    }
}

/// 核心记录逻辑（与单例解耦，可单测）：新在前、连续重复及 2 秒内截图双写去重、按 cap 截断非收藏项。
/// 返回 `true` 表示新增了一条记录。
fn record_into(
    items: &mut Vec<Entry>,
    cap: usize,
    c: &ClipboardContent,
    from_peer: bool,
    now_ms: u64,
) -> bool {
    if cap == 0 {
        return false;
    }
    let (kind, bytes) = content_meta(c);
    let hash = content_hash(c);
    // 1. 与最新一条非收藏记录完全相同 → 跳过，避免跨屏来回切换刷屏；
    // 2. Windows 截图工具（Win+Shift+S 等）2 秒内连续写两次相同图片 → 自动去重。
    if let Some(top) = items.iter().find(|e| !e.phrase)
        && top.kind == kind
        && top.bytes == bytes
        && top.content_hash == hash
    {
        return false;
    }
    if kind == Kind::Png
        && items.iter().take(4).any(|e| {
            e.kind == Kind::Png
                && e.bytes == bytes
                && e.content_hash == hash
                && now_ms.saturating_sub(e.created_unix_ms) <= 2_500
        })
    {
        return false;
    }
    let entry = build_entry(c, from_peer, now_ms);
    items.insert(0, entry);
    trim_unpinned(items, cap);
    true
}

fn content_meta(c: &ClipboardContent) -> (Kind, usize) {
    match c {
        ClipboardContent::Text(s) => (Kind::Text, s.len()),
        ClipboardContent::Html(s) => (Kind::Html, s.len()),
        ClipboardContent::Png(b) => (Kind::Png, b.len()),
    }
}

fn analyze_content(c: &ClipboardContent) -> (SemanticKind, Option<Arc<Thumbnail>>) {
    match c {
        ClipboardContent::Png(bytes) => {
            if let Some((width, height, thumb)) = decode_png_meta_and_thumb(bytes) {
                (SemanticKind::Image { width, height }, thumb.map(Arc::new))
            } else {
                (
                    SemanticKind::Image {
                        width: 0,
                        height: 0,
                    },
                    None,
                )
            }
        }
        ClipboardContent::Text(s) => (classify_text(s), None),
        ClipboardContent::Html(h) => (classify_text(&ms_platform::html_to_text(h)), None),
    }
}

fn classify_text(raw: &str) -> SemanticKind {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return SemanticKind::PlainText;
    }
    if let Some((rgb, label)) = parse_color(trimmed) {
        return SemanticKind::Color { rgb, label };
    }
    if let Some(domain) = parse_link_domain(trimmed) {
        return SemanticKind::Link { domain };
    }
    if looks_like_code(trimmed) {
        return SemanticKind::Code;
    }
    SemanticKind::PlainText
}

fn parse_color(s: &str) -> Option<([u8; 3], String)> {
    if let Some(hex) = s.strip_prefix('#') {
        if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            return Some(([r, g, b], format!("#{}", hex.to_uppercase())));
        }
        if hex.len() == 3 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            let mut bytes = [0u8; 3];
            for (i, ch) in hex.as_bytes().iter().enumerate() {
                let d = u8::from_str_radix(std::str::from_utf8(&[*ch]).ok()?, 16).ok()?;
                bytes[i] = d * 17;
            }
            return Some((bytes, format!("#{}", hex.to_uppercase())));
        }
    }
    let lower = s.to_ascii_lowercase();
    if let Some(inner) = lower.strip_prefix("rgb(").and_then(|v| v.strip_suffix(')')) {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() == 3 {
            let r = parts[0].parse::<u8>().ok()?;
            let g = parts[1].parse::<u8>().ok()?;
            let b = parts[2].parse::<u8>().ok()?;
            return Some(([r, g, b], format!("rgb({r}, {g}, {b})")));
        }
    }
    None
}

fn parse_link_domain(s: &str) -> Option<String> {
    if s.contains(char::is_whitespace) {
        return None;
    }
    let rest = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))?;
    let host_port = rest.split(['/', '?', '#']).next()?;
    let host = host_port.split(':').next()?.trim();
    if host.is_empty() || (!host.contains('.') && host != "localhost") {
        return None;
    }
    Some(host.to_owned())
}

fn looks_like_code(s: &str) -> bool {
    let lines = s.lines().count();
    let has_syntax = s.contains("fn ")
        || s.contains("def ")
        || s.contains("const ")
        || s.contains("let ")
        || s.contains("import ")
        || s.contains("function ")
        || s.contains("SELECT ")
        || s.contains("=>")
        || s.contains("::")
        || s.starts_with("curl ")
        || s.starts_with("git ")
        || s.starts_with("cargo ")
        || s.starts_with("ssh ");
    if has_syntax {
        return true;
    }
    lines >= 2 && (s.contains('{') && s.contains('}'))
}

fn preview_of(c: &ClipboardContent, semantic: &SemanticKind) -> String {
    let text = match c {
        ClipboardContent::Text(s) => s.clone(),
        ClipboardContent::Html(s) => ms_platform::html_to_text(s),
        ClipboardContent::Png(b) => {
            return match semantic {
                SemanticKind::Image { width, height } if *width > 0 && *height > 0 => {
                    format!("[图片 {width}×{height} · {}]", human_bytes(b.len()))
                }
                _ => format!("[图片 {}]", human_bytes(b.len())),
            };
        }
    };
    let line = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    let mut out: String = line.chars().take(PREVIEW_CHARS).collect();
    if line.chars().count() > PREVIEW_CHARS {
        out.push('…');
    }
    if out.is_empty() {
        out = "（空白文本）".into();
    }
    out
}

fn excerpt_of(c: &ClipboardContent, fallback_preview: &str) -> String {
    let text = match c {
        ClipboardContent::Text(s) => s.clone(),
        ClipboardContent::Html(s) => ms_platform::html_to_text(s),
        ClipboardContent::Png(_) => return fallback_preview.to_owned(),
    };
    let mut lines = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            lines.push(trimmed);
            if lines.len() >= 3 {
                break;
            }
        }
    }
    let joined = lines.join("\n");
    if joined.is_empty() {
        return fallback_preview.to_owned();
    }
    let mut out: String = joined.chars().take(EXCERPT_CHARS).collect();
    if joined.chars().count() > EXCERPT_CHARS
        || text.lines().filter(|l| !l.trim().is_empty()).count() > 3
    {
        out.push('…');
    }
    out
}

fn decode_png_meta_and_thumb(bytes: &[u8]) -> Option<(u32, u32, Option<Thumbnail>)> {
    let mut decoder = png::Decoder::new(bytes);
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    let width = info.width;
    let height = info.height;
    if width == 0 || height == 0 {
        return None;
    }
    // 防止超大 PNG 爆内存（> 64M 像素只返回尺寸不解码缩略图）。
    if u64::from(width).saturating_mul(u64::from(height)) > 64_000_000 {
        return Some((width, height, None));
    }
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let frame = reader.next_frame(&mut buf).ok()?;
    let rgba = match frame.color_type {
        png::ColorType::Rgba => buf[..frame.buffer_size()].to_vec(),
        png::ColorType::Rgb => buf[..frame.buffer_size()]
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::Grayscale => buf[..frame.buffer_size()]
            .iter()
            .flat_map(|v| [*v, *v, *v, 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buf[..frame.buffer_size()]
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Indexed => return Some((width, height, None)),
    };
    let thumb = downsample_rgba(&rgba, width, height, THUMB_MAX_W, THUMB_MAX_H);
    Some((width, height, Some(thumb)))
}

fn downsample_rgba(src: &[u8], w: u32, h: u32, max_w: u32, max_h: u32) -> Thumbnail {
    let scale = (max_w as f32 / w as f32)
        .min(max_h as f32 / h as f32)
        .min(1.0);
    let dw = ((w as f32 * scale).round() as u32).max(1);
    let dh = ((h as f32 * scale).round() as u32).max(1);
    if dw == w && dh == h {
        return Thumbnail {
            width: w,
            height: h,
            rgba: src.to_vec(),
        };
    }
    let mut out = vec![0u8; (dw as usize) * (dh as usize) * 4];
    for y in 0..dh {
        let sy0 = (u64::from(y) * u64::from(h) / u64::from(dh)) as u32;
        let sy1 = ((u64::from(y + 1) * u64::from(h) / u64::from(dh)) as u32)
            .max(sy0 + 1)
            .min(h);
        for x in 0..dw {
            let sx0 = (u64::from(x) * u64::from(w) / u64::from(dw)) as u32;
            let sx1 = ((u64::from(x + 1) * u64::from(w) / u64::from(dw)) as u32)
                .max(sx0 + 1)
                .min(w);
            let mut acc = [0u64; 4];
            let mut count = 0u64;
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    let idx = ((sy as usize) * (w as usize) + (sx as usize)) * 4;
                    if let Some(px) = src.get(idx..idx + 4) {
                        acc[0] += u64::from(px[0]);
                        acc[1] += u64::from(px[1]);
                        acc[2] += u64::from(px[2]);
                        acc[3] += u64::from(px[3]);
                        count += 1;
                    }
                }
            }
            let dst = ((y as usize) * (dw as usize) + (x as usize)) * 4;
            let c = count.max(1);
            out[dst] = (acc[0] / c) as u8;
            out[dst + 1] = (acc[1] / c) as u8;
            out[dst + 2] = (acc[2] / c) as u8;
            out[dst + 3] = (acc[3] / c) as u8;
        }
    }
    Thumbnail {
        width: dw,
        height: dh,
        rgba: out,
    }
}

fn make_preview_png() -> Vec<u8> {
    let (w, h) = (160u32, 96u32);
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let fy = y as f32 / (h - 1) as f32;
        for x in 0..w {
            let fx = x as f32 / (w - 1) as f32;
            let r = (120.0 + 115.0 * fx + 15.0 * (1.0 - fy)) as u8;
            let g = (110.0 + 95.0 * (1.0 - fx) + 40.0 * fy) as u8;
            let b = (235.0 - 40.0 * fx + 18.0 * fy).clamp(0.0, 255.0) as u8;
            pixels.extend_from_slice(&[r, g, b, 255]);
        }
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    if let Ok(mut writer) = encoder.write_header() {
        let _ = writer.write_image_data(&pixels);
    }
    out
}

fn human_bytes(b: usize) -> String {
    if b < 1024 {
        format!("{b} B")
    } else if b < 1024 * 1024 {
        format!("{:.1} KB", b as f64 / 1024.0)
    } else {
        format!("{:.1} MB", b as f64 / (1024.0 * 1024.0))
    }
}

// ───────────────────────── 磁盘持久化 ─────────────────────────

#[derive(Serialize, Deserialize)]
struct StoredEntry {
    kind: Kind,
    text: Option<String>,
    blob_file: Option<String>,
    from_peer: bool,
    pinned: bool,
    phrase: bool,
    note: Option<String>,
    created_unix_ms: u64,
}

fn persist_all() {
    let dir = HIST
        .storage_dir
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let Some(dir) = dir else {
        return;
    };
    let retention = *HIST.retention.lock().unwrap_or_else(|e| e.into_inner());
    let items = lock_items().clone();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let blobs_dir = dir.join("blobs");
    let mut live_blobs = std::collections::HashSet::new();

    let favs: Vec<&Entry> = items.iter().filter(|e| e.pinned).collect();
    let _ = save_records(
        &dir,
        &blobs_dir,
        &dir.join("favorites.json"),
        &favs,
        &mut live_blobs,
    );

    let history_path = dir.join("history.json");
    if retention == ClipRetention::SessionOnly {
        let _ = std::fs::remove_file(&history_path);
    } else {
        let unpinned: Vec<&Entry> = items.iter().filter(|e| !e.pinned).collect();
        let _ = save_records(&dir, &blobs_dir, &history_path, &unpinned, &mut live_blobs);
    }

    // 清理不再被引用的 PNG 块文件
    if let Ok(read_dir) = std::fs::read_dir(&blobs_dir) {
        for entry in read_dir.flatten() {
            if let Some(name) = entry.file_name().to_str()
                && !live_blobs.contains(name)
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

fn save_records(
    _root: &Path,
    blobs_dir: &Path,
    target: &Path,
    entries: &[&Entry],
    live_blobs: &mut std::collections::HashSet<String>,
) -> std::io::Result<()> {
    let mut stored = Vec::with_capacity(entries.len());
    for entry in entries {
        let Some(refill) = &entry.refill else {
            continue;
        };
        let (text, blob_file) = match refill {
            ClipboardContent::Text(s) => (Some(s.clone()), None),
            ClipboardContent::Html(s) => (Some(s.clone()), None),
            ClipboardContent::Png(bytes) => {
                std::fs::create_dir_all(blobs_dir)?;
                let name = format!("{:016x}.png", entry.content_hash);
                let path = blobs_dir.join(&name);
                if !path.exists() {
                    write_private_file(&path, bytes)?;
                }
                live_blobs.insert(name.clone());
                (None, Some(name))
            }
        };
        stored.push(StoredEntry {
            kind: entry.kind,
            text,
            blob_file,
            from_peer: entry.from_peer,
            pinned: entry.pinned,
            phrase: entry.phrase,
            note: entry.note.clone(),
            created_unix_ms: entry.created_unix_ms,
        });
    }
    let json = serde_json::to_vec_pretty(&stored).map_err(std::io::Error::other)?;
    let tmp = target.with_extension("json.tmp");
    write_private_file(&tmp, &json)?;
    std::fs::rename(&tmp, target)?;
    Ok(())
}

fn load_records(root: &Path, path: &Path) -> std::io::Result<Vec<Entry>> {
    let raw = std::fs::read_to_string(path)?;
    let stored: Vec<StoredEntry> = serde_json::from_str(&raw).map_err(std::io::Error::other)?;
    let blobs_dir = root.join("blobs");
    let mut out = Vec::with_capacity(stored.len());
    for rec in stored {
        let content = match rec.kind {
            Kind::Text => ClipboardContent::Text(rec.text.unwrap_or_default()),
            Kind::Html => ClipboardContent::Html(rec.text.unwrap_or_default()),
            Kind::Png => {
                let Some(name) = rec.blob_file else {
                    continue;
                };
                if name.contains('/') || name.contains('\\') || name.contains("..") {
                    continue;
                }
                let Ok(bytes) = std::fs::read(blobs_dir.join(name)) else {
                    continue;
                };
                ClipboardContent::Png(bytes)
            }
        };
        let mut entry = build_entry(&content, rec.from_peer, rec.created_unix_ms);
        entry.pinned = rec.pinned;
        entry.phrase = rec.phrase;
        entry.note = rec.note;
        out.push(entry);
    }
    Ok(out)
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
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    #[cfg(windows)]
    fn clear_preserves_pins_and_entries_arriving_during_confirmation() {
        let mut items = Vec::new();
        for (i, label) in ["keep", "remove", "arrived"].into_iter().enumerate() {
            assert!(record_into(
                &mut items,
                10,
                &ClipboardContent::Text(label.into()),
                false,
                1000 + i as u64
            ));
        }
        let confirmed = [items[1].id, items[2].id];
        items[2].pinned = true;
        retain_unconfirmed(&mut items, &confirmed);
        assert_eq!(
            items.iter().map(|e| e.preview.as_str()).collect::<Vec<_>>(),
            ["arrived", "keep"]
        );
    }
    #[test]
    fn 记录_去重_截断_回填口径() {
        let mut items = Vec::new();
        assert!(record_into(
            &mut items,
            3,
            &ClipboardContent::Text("一".into()),
            false,
            1_000
        ));
        assert!(record_into(
            &mut items,
            3,
            &ClipboardContent::Text("二".into()),
            true,
            2_000
        ));
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].preview, "二");
        assert!(items[0].from_peer);
        // 连续重复去重
        assert!(!record_into(
            &mut items,
            3,
            &ClipboardContent::Text("二".into()),
            true,
            2_500
        ));
        assert_eq!(items.len(), 2, "连续同内容不重复落账");
        // 截断到 cap
        record_into(
            &mut items,
            3,
            &ClipboardContent::Text("三".into()),
            false,
            3_000,
        );
        record_into(
            &mut items,
            3,
            &ClipboardContent::Text("四".into()),
            false,
            4_000,
        );
        assert_eq!(items.len(), 3);
        assert_eq!(items[2].preview, "二", "最旧的「一」被挤出");
        // 收藏项不占普通历史额度
        items[2].pinned = true;
        record_into(
            &mut items,
            3,
            &ClipboardContent::Text("五".into()),
            false,
            5_000,
        );
        assert_eq!(items.len(), 4);
        assert!(items.iter().any(|e| e.preview == "二" && e.pinned));
        // cap=0 = 关闭
        let before = items.len();
        assert!(!record_into(
            &mut items,
            0,
            &ClipboardContent::Text("六".into()),
            false,
            6_000
        ));
        assert_eq!(items.len(), before);

        // 超限内容只记预览、不可回填
        let big = "x".repeat(REFILL_MAX + 1);
        record_into(&mut items, 9, &ClipboardContent::Text(big), false, 7_000);
        assert!(items[0].refill.is_none(), "超限不支持回填");
        assert!(items[0].preview.chars().count() <= PREVIEW_CHARS + 1);
        // 小内容可回填
        record_into(
            &mut items,
            9,
            &ClipboardContent::Text("小".into()),
            false,
            8_000,
        );
        assert!(matches!(
            items[0].refill,
            Some(ClipboardContent::Text(ref s)) if s == "小"
        ));
    }

    #[test]
    fn 截图双写两秒内自动去重并解码缩略图() {
        let png = make_preview_png();
        let mut items = Vec::new();
        assert!(record_into(
            &mut items,
            10,
            &ClipboardContent::Png(png.clone()),
            false,
            10_000
        ));
        // 模拟 Win+Shift+S 1 秒内双写
        assert!(!record_into(
            &mut items,
            10,
            &ClipboardContent::Png(png),
            false,
            10_800
        ));
        assert_eq!(items.len(), 1);
        assert_eq!(
            items[0].semantic,
            SemanticKind::Image {
                width: 160,
                height: 96
            }
        );
        let thumb = items[0].thumbnail.as_ref().unwrap();
        assert_eq!((thumb.width, thumb.height), (160, 96));
    }

    #[test]
    fn 语义分类与模糊检索() {
        assert_eq!(
            classify_text("#4f46e5"),
            SemanticKind::Color {
                rgb: [0x4f, 0x46, 0xe5],
                label: "#4F46E5".into()
            }
        );
        assert_eq!(
            classify_text("rgb(22, 163, 74)"),
            SemanticKind::Color {
                rgb: [22, 163, 74],
                label: "rgb(22, 163, 74)".into()
            }
        );
        assert_eq!(
            classify_text("https://github.com/id399-dzx/fesilent-mouse"),
            SemanticKind::Link {
                domain: "github.com".into()
            }
        );
        assert_eq!(
            classify_text("fn main() { println!(\"hi\"); }"),
            SemanticKind::Code
        );

        let mut entry = build_entry(
            &ClipboardContent::Text("https://github.com/id399-dzx/fesilent-mouse".into()),
            true,
            1000,
        );
        entry.note = Some("项目源码仓库".into());
        assert!(matches_query(&entry, "GITHUB"));
        assert!(matches_query(&entry, "源码"));
        assert!(!matches_query(&entry, "不存在的词"));
    }

    #[test]
    fn 预览_多字节截断与图片提示() {
        let long: String = "汉".repeat(PREVIEW_CHARS + 1);
        let c = ClipboardContent::Text(long);
        let (sem, _) = analyze_content(&c);
        let p = preview_of(&c, &sem);
        assert_eq!(p.chars().count(), PREVIEW_CHARS + 1);
        assert!(p.ends_with('…'));
        let c2 = ClipboardContent::Text("\n\n  第一行  \n第二行".into());
        let (sem2, _) = analyze_content(&c2);
        assert_eq!(preview_of(&c2, &sem2), "第一行");
        let c3 = ClipboardContent::Html("<b>加粗</b>".into());
        let (sem3, _) = analyze_content(&c3);
        assert!(preview_of(&c3, &sem3).contains("加粗"));
        let c4 = ClipboardContent::Png(vec![0u8; 2048]);
        let (sem4, _) = analyze_content(&c4);
        assert_eq!(preview_of(&c4, &sem4), "[图片 2.0 KB]");
    }
}
