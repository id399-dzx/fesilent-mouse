//! 系统字体加载：整个进程只映射一次字体文件，各窗口共用（从 ui.rs 拆出，F-1072）。

use super::*;

/// 动态查找新版 macOS 迁移到 AssetsV2 的苹方字库，兼容旧路径。
#[cfg(target_os = "macos")]
pub(super) fn find_macos_pingfang() -> Option<std::path::PathBuf> {
    let direct = std::path::PathBuf::from("/System/Library/Fonts/PingFang.ttc");
    if direct.exists() {
        return Some(direct);
    }
    let assets_root = std::path::Path::new("/System/Library/AssetsV2");
    let entries = std::fs::read_dir(assets_root).ok()?;
    let mut font_dirs: Vec<std::path::PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("com_apple_MobileAsset_Font"))
        })
        .collect();
    font_dirs.sort();
    font_dirs.reverse();
    for dir in font_dirs {
        let Ok(assets) = std::fs::read_dir(&dir) else {
            continue;
        };
        for asset in assets.filter_map(|entry| entry.ok().map(|entry| entry.path())) {
            let candidate = asset.join("AssetData/PingFang.ttc");
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    None
}

/// 注入系统 CJK 字体（方案 1：PingFang SC Regular/Medium + SF Pro + SF Mono；Windows 使用微软雅黑 + Segoe UI + Consolas）。
/// 整个进程只读一次字体文件，各窗口共用同一份只读字节（F-1072）。
///
/// egui 遇到「自有」字体数据会再复制一份；PingFang.ttc 有 78 MB，原先每个窗口
/// 正文、中等字重各一份再各被复制一次，两个窗口合计约 600 MB 常驻内存。
/// 这里把字节常驻为 `&'static`，交给 egui 的借用路径，不再复制。
pub(super) fn shared_font_bytes(path: &std::path::Path) -> Option<&'static [u8]> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<std::path::PathBuf, &'static [u8]>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut map = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(bytes) = map.get(path) {
        return Some(*bytes);
    }
    let bytes = map_font_file(path)
        .or_else(|| Some(&*Box::leak(std::fs::read(path).ok()?.into_boxed_slice())))?;
    map.insert(path.to_path_buf(), bytes);
    Some(bytes)
}

/// 优先只读映射字体文件（系统按需分页、可回收）；映射不可用时由调用方退回整读。
pub(super) fn map_font_file(path: &std::path::Path) -> Option<&'static [u8]> {
    #[cfg(target_os = "macos")]
    {
        ms_platform_macos::mapped_file::map_readonly(path)
    }
    #[cfg(target_os = "windows")]
    {
        ms_platform_windows::mapped_file::map_readonly(path)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = path;
        None
    }
}

pub(super) fn shared_font(path: &str, index: u32) -> Option<Arc<egui::FontData>> {
    let mut font = egui::FontData::from_static(shared_font_bytes(std::path::Path::new(path))?);
    font.index = index;
    Some(Arc::new(font))
}

pub(super) fn install_cjk_font(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let medium_family = egui::FontFamily::Name("medium".into());
    let mut medium_list = fonts
        .families
        .get(&egui::FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    // 1. 优先加载系统西文 UI 字体与等宽字体
    #[cfg(target_os = "macos")]
    {
        if let Some(font) = shared_font("/System/Library/Fonts/SFNS.ttf", 0) {
            fonts.font_data.insert("system-ui".to_owned(), font);
            if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                f.insert(0, "system-ui".to_owned());
            }
            medium_list.insert(0, "system-ui".to_owned());
        }
        if let Some(font) = shared_font("/System/Library/Fonts/SFNSMono.ttf", 0) {
            fonts.font_data.insert("system-mono".to_owned(), font);
            if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
                f.insert(0, "system-mono".to_owned());
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(font) = shared_font("C:\\Windows\\Fonts\\segoeui.ttf", 0) {
            fonts.font_data.insert("system-ui".to_owned(), font);
            if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                f.insert(0, "system-ui".to_owned());
            }
        }
        if let Some(font) = shared_font("C:\\Windows\\Fonts\\segoeuib.ttf", 0) {
            fonts.font_data.insert("system-ui-medium".to_owned(), font);
            medium_list.insert(0, "system-ui-medium".to_owned());
        } else if fonts.font_data.contains_key("system-ui") {
            medium_list.insert(0, "system-ui".to_owned());
        }
        if let Some(font) = shared_font("C:\\Windows\\Fonts\\consola.ttf", 0) {
            fonts.font_data.insert("system-mono".to_owned(), font);
            if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
                f.insert(0, "system-mono".to_owned());
            }
        }
    }

    // 2. 加载精确字重的系统中文字体（Regular 用于正文，Medium 用于标题与主操作）
    type FontFace = (std::path::PathBuf, u32);
    let mut cjk_candidates: Vec<(FontFace, Option<FontFace>)> = Vec::new();
    #[cfg(target_os = "macos")]
    {
        if let Some(pingfang) = find_macos_pingfang() {
            // PingFang.ttc: [3]=PingFangSC-Regular, [7]=PingFangSC-Medium
            cjk_candidates.push(((pingfang.clone(), 3), Some((pingfang, 7))));
        }
        let hiragino = std::path::PathBuf::from("/System/Library/Fonts/Hiragino Sans GB.ttc");
        cjk_candidates.push(((hiragino.clone(), 0), Some((hiragino, 2))));
        cjk_candidates.push((
            (
                std::path::PathBuf::from("/System/Library/Fonts/STHeiti Light.ttc"),
                1,
            ),
            Some((
                std::path::PathBuf::from("/System/Library/Fonts/STHeiti Medium.ttc"),
                1,
            )),
        ));
    }
    #[cfg(target_os = "windows")]
    {
        cjk_candidates.push((
            (std::path::PathBuf::from("C:\\Windows\\Fonts\\msyh.ttc"), 0),
            Some((
                std::path::PathBuf::from("C:\\Windows\\Fonts\\msyhbd.ttc"),
                0,
            )),
        ));
        cjk_candidates.push((
            (
                std::path::PathBuf::from("C:\\Windows\\Fonts\\simhei.ttf"),
                0,
            ),
            None,
        ));
    }

    let mut loaded_path = None;
    for ((regular_path, regular_index), medium_spec) in cjk_candidates {
        let Some(regular_bytes) = shared_font_bytes(&regular_path) else {
            continue;
        };
        let mut regular_font = egui::FontData::from_static(regular_bytes);
        regular_font.index = regular_index;
        let regular_arc = Arc::new(regular_font);
        fonts
            .font_data
            .insert("cjk-regular".to_owned(), Arc::clone(&regular_arc));
        if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            f.push("cjk-regular".to_owned());
        }
        if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
            f.push("cjk-regular".to_owned());
        }

        let mut medium_loaded = false;
        if let Some((medium_path, medium_index)) = medium_spec {
            // 同一个 .ttc 里的另一字重：共用同一份字节，只换字形索引。
            if let Some(bytes) = shared_font_bytes(&medium_path) {
                let mut medium_font = egui::FontData::from_static(bytes);
                medium_font.index = medium_index;
                fonts
                    .font_data
                    .insert("cjk-medium".to_owned(), Arc::new(medium_font));
                medium_list.push("cjk-medium".to_owned());
                medium_loaded = true;
            }
        }
        if !medium_loaded {
            medium_list.push("cjk-regular".to_owned());
        }
        loaded_path = Some((regular_path, regular_index));
        break;
    }

    // 手机屏的界面用的两种字重。系统西文字体的粗细 egui 调不了，所以这里西文也用苹方的，同一行里粗细才一样
    #[cfg(target_os = "macos")]
    {
        // PingFang.ttc: [7]=PingFangSC-Medium，[11]=PingFangSC-Semibold
        let pingfang = find_macos_pingfang();
        for (family, index) in [("label", 7), ("semibold", 11)] {
            let mut list = medium_list.clone();
            let font = pingfang
                .as_deref()
                .and_then(|path| shared_font(path.to_str()?, index));
            if let Some(font) = font {
                let name = format!("cjk-{family}");
                fonts.font_data.insert(name.clone(), font);
                list.insert(0, name);
            }
            let family = egui::FontFamily::Name(family.into());
            fonts.families.insert(family, list);
        }
    }

    fonts.families.insert(medium_family, medium_list);
    ctx.set_fonts(fonts);
    if let Some((path, index)) = loaded_path {
        tracing::info!(
            target: "mouseshare::ui",
            font = %path.display(),
            face_index = index,
            "已加载方案 1 系统字体"
        );
    } else {
        tracing::warn!(target: "mouseshare::ui", "未找到系统中文字体，界面中文可能为方块");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 用到没登记的字体族，egui 会直接崩。
    #[test]
    fn 界面用到的字重都登记了() {
        let ctx = egui::Context::default();
        install_cjk_font(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let families = ctx.fonts(|fonts| fonts.families());
        let needed: &[&str] = if cfg!(target_os = "macos") {
            &["medium", "label", "semibold"]
        } else {
            &["medium"]
        };
        for name in needed {
            let family = egui::FontFamily::Name((*name).into());
            assert!(families.contains(&family), "少了 {name}");
        }
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn 字体文件只读一次_各窗口共用同一份字节() {
        let dir = std::env::temp_dir().join(format!("fm-font-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("font.bin");
        std::fs::write(&path, vec![7u8; 4096]).unwrap();
        let a = shared_font_bytes(&path).unwrap();
        // 第二个窗口拿到的是第一次读入（或映射）的同一块内存。
        let b = shared_font_bytes(&path).unwrap();
        assert!(std::ptr::eq(a, b), "两次取到的应是同一块内存");
        assert_eq!(b.len(), 4096);
        assert!(b.iter().all(|&x| x == 7));
        assert!(shared_font_bytes(&dir.join("missing.ttc")).is_none());
        // 借用的字体数据交给 egui 时不会再复制（Cow::Borrowed）。
        let font = shared_font(path.to_str().unwrap(), 3).unwrap();
        assert!(matches!(font.font, std::borrow::Cow::Borrowed(_)));
        assert_eq!(font.index, 3);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
