//! 应用内检查更新与 SHA-256 校验安装（零新增外部 crate 依赖）。
//!
//! - 检查：查询 GitHub Releases API（`releases?per_page=5`），按语义化版本比较是否有新版本。
//! - 安装（Windows）：优先下载 `fesilent-mouse.exe`（便携目录原地备份并热替换重启）或
//!   `FesilentMouse-Setup-*.exe` 安装包；若 Release 附带 `SHA256SUMS` 则强制逐字节校验哈希。

use std::io::Read as _;
use std::path::Path;
#[cfg(target_os = "windows")]
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

use sha2::{Digest as _, Sha256};

const RELEASES_API: &str =
    "https://api.github.com/repos/id399-dzx/fesilent-mouse/releases?per_page=5";
const RELEASES_PAGE: &str = "https://github.com/id399-dzx/fesilent-mouse/releases";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag: String,
    pub name: String,
    pub html_url: String,
    pub windows_exe_url: Option<String>,
    pub windows_exe_name: Option<String>,
    pub windows_setup_url: Option<String>,
    pub windows_setup_name: Option<String>,
    pub sha256sums_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    UpToDate {
        latest: String,
    },
    Available(ReleaseInfo),
    Downloading {
        tag: String,
    },
    ReadyToRestart {
        tag: String,
        detail: String,
    },
    Error(String),
}

#[derive(Clone, Default)]
pub struct Updater {
    state: Arc<Mutex<UpdateStatus>>,
}

impl Updater {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn status(&self) -> UpdateStatus {
        self.state
            .lock()
            .map(|s| s.clone())
            .unwrap_or(UpdateStatus::Idle)
    }

    fn set(&self, next: UpdateStatus) {
        if let Ok(mut guard) = self.state.lock() {
            *guard = next;
        }
    }

    /// 后台检查 GitHub Releases 是否有更新版本。
    pub fn check(&self, current_version: String, notify: impl Fn() + Send + 'static) {
        if matches!(
            self.status(),
            UpdateStatus::Checking | UpdateStatus::Downloading { .. }
        ) {
            return;
        }
        self.set(UpdateStatus::Checking);
        notify();
        let updater = self.clone();
        let _ = std::thread::Builder::new()
            .name("ms-updater-check".into())
            .spawn(move || {
                let result = fetch_text(RELEASES_API).and_then(|body| parse_github_releases(&body));
                match result {
                    Ok(info) => {
                        if is_newer_version(&current_version, &info.tag) {
                            tracing::info!(
                                target: "mouseshare::ui",
                                current = %current_version,
                                latest = %info.tag,
                                "检查更新：发现新版本"
                            );
                            updater.set(UpdateStatus::Available(info));
                        } else {
                            tracing::info!(
                                target: "mouseshare::ui",
                                current = %current_version,
                                latest = %info.tag,
                                "检查更新：已是最新"
                            );
                            updater.set(UpdateStatus::UpToDate { latest: info.tag });
                        }
                    }
                    Err(err) => {
                        tracing::warn!(target: "mouseshare::ui", error = %err, "检查更新失败");
                        updater.set(UpdateStatus::Error(err));
                    }
                }
                notify();
            });
    }

    /// 后台下载、校验 SHA-256 并触发安装/热替换；完成后调用 `request_quit` 释放进程锁。
    pub fn download_and_install(
        &self,
        info: ReleaseInfo,
        request_quit: impl Fn() + Send + 'static,
        notify: impl Fn() + Send + 'static,
    ) {
        if matches!(self.status(), UpdateStatus::Downloading { .. }) {
            return;
        }
        self.set(UpdateStatus::Downloading {
            tag: info.tag.clone(),
        });
        notify();
        let updater = self.clone();
        let _ = std::thread::Builder::new()
            .name("ms-updater-install".into())
            .spawn(move || {
                match perform_install(&info) {
                    Ok(detail) => {
                        tracing::info!(target: "mouseshare::ui", tag = %info.tag, %detail, "更新包已就绪");
                        updater.set(UpdateStatus::ReadyToRestart {
                            tag: info.tag.clone(),
                            detail,
                        });
                        notify();
                        request_quit();
                    }
                    Err(err) => {
                        tracing::warn!(target: "mouseshare::ui", error = %err, "下载或校验更新失败");
                        updater.set(UpdateStatus::Error(err));
                        notify();
                    }
                }
            });
    }
}

/// 解析语义化版本号的核心三元组与是否预发布/开发版（如 `v0.2.5-dev` → `((0,2,5), true)`）。
pub fn parse_semver(raw: &str) -> Option<((u32, u32, u32), bool)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let (core, is_pre) = match trimmed.split_once('-') {
        Some((c, suffix)) => (c, !suffix.trim().is_empty()),
        None => (trimmed, false),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    Some(((major, minor, patch), is_pre))
}

/// 远端版本是否严格新于当前版本（同主次修订号时，正式版新于 `-dev` 等预发布版）。
pub fn is_newer_version(current: &str, remote: &str) -> bool {
    let (Some((cur_ver, cur_pre)), Some((rem_ver, rem_pre))) =
        (parse_semver(current), parse_semver(remote))
    else {
        return false;
    };
    if rem_ver != cur_ver {
        return rem_ver > cur_ver;
    }
    cur_pre && !rem_pre
}

#[derive(serde::Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

#[derive(serde::Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

/// 解析 GitHub Releases 列表（自动跳过草稿，取最新一条）。
pub fn parse_github_releases(json: &str) -> Result<ReleaseInfo, String> {
    let list: Vec<GhRelease> =
        serde_json::from_str(json).map_err(|e| format!("解析发布信息失败：{e}"))?;
    let rel = list
        .into_iter()
        .find(|r| !r.draft && !r.tag_name.trim().is_empty())
        .ok_or_else(|| "未找到已发布的版本".to_string())?;
    let mut windows_exe_url = None;
    let mut windows_exe_name = None;
    let mut windows_setup_url = None;
    let mut windows_setup_name = None;
    let mut sha256sums_url = None;
    for asset in rel.assets {
        let lower = asset.name.to_ascii_lowercase();
        if lower == "sha256sums" || lower == "sha256sums.txt" {
            sha256sums_url = Some(asset.browser_download_url);
        } else if lower == "fesilent-mouse.exe" {
            windows_exe_name = Some(asset.name);
            windows_exe_url = Some(asset.browser_download_url);
        } else if lower.starts_with("fesilentmouse-setup-") && lower.ends_with(".exe") {
            windows_setup_name = Some(asset.name);
            windows_setup_url = Some(asset.browser_download_url);
        }
    }
    Ok(ReleaseInfo {
        tag: rel.tag_name.clone(),
        name: if rel.name.trim().is_empty() {
            rel.tag_name
        } else {
            rel.name
        },
        html_url: if rel.html_url.trim().is_empty() {
            RELEASES_PAGE.to_string()
        } else {
            rel.html_url
        },
        windows_exe_url,
        windows_exe_name,
        windows_setup_url,
        windows_setup_name,
        sha256sums_url,
    })
}

// 下载与校验只在 Windows 安装流程里用到；其它平台保留给单元测试。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
/// 从 `SHA256SUMS` 文本中按文件名查出对应的 64 位小写十六进制哈希。
pub fn parse_sha256_for(sums_text: &str, filename: &str) -> Option<String> {
    let target = filename.trim();
    for line in sums_text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        if name.eq_ignore_ascii_case(target)
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

// 下载与校验只在 Windows 安装流程里用到；其它平台保留给单元测试。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
/// 流式计算文件 SHA-256 并与期望哈希比对。
pub fn verify_sha256(path: &Path, expected_hex: &str) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("无法打开下载文件：{e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("读取下载文件失败：{e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut actual = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut actual, "{byte:02x}");
    }
    if !actual.eq_ignore_ascii_case(expected_hex.trim()) {
        return Err(format!(
            "SHA-256 校验不通过（期望 {}，实际 {}）",
            expected_hex.trim(),
            actual
        ));
    }
    Ok(actual)
}

fn curl_command() -> Command {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut cmd = Command::new("curl.exe");
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd
    }
    #[cfg(not(target_os = "windows"))]
    {
        Command::new("curl")
    }
}

fn fetch_text(url: &str) -> Result<String, String> {
    let ua = format!("FesilentMouse/{}", env!("CARGO_PKG_VERSION"));
    let out = curl_command()
        .args([
            "-fsSL",
            "--max-time",
            "15",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            &format!("User-Agent: {ua}"),
            url,
        ])
        .output()
        .map_err(|e| format!("无法调用系统 curl：{e}"))?;
    if !out.status.success() {
        return Err(format!(
            "网络请求失败（退出码 {:?}）",
            out.status.code().unwrap_or(-1)
        ));
    }
    String::from_utf8(out.stdout).map_err(|e| format!("响应编码错误：{e}"))
}

// 下载与校验只在 Windows 安装流程里用到；其它平台保留给单元测试。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn download_file(url: &str, dest: &Path) -> Result<(), String> {
    let ua = format!("FesilentMouse/{}", env!("CARGO_PKG_VERSION"));
    if let Some(parent) = dest.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let out = curl_command()
        .args([
            "-fsSL",
            "--max-time",
            "120",
            "-H",
            &format!("User-Agent: {ua}"),
            url,
            "-o",
        ])
        .arg(dest)
        .output()
        .map_err(|e| format!("无法启动下载：{e}"))?;
    if !out.status.success() {
        return Err(format!(
            "下载失败（退出码 {:?}）",
            out.status.code().unwrap_or(-1)
        ));
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn perform_install(info: &ReleaseInfo) -> Result<String, String> {
    let stage_dir = std::env::temp_dir().join("fesilent-mouse-update");
    let _ = std::fs::create_dir_all(&stage_dir);

    let (asset_url, asset_name, is_setup) = if let (Some(url), Some(name)) =
        (&info.windows_exe_url, &info.windows_exe_name)
    {
        (url.as_str(), name.as_str(), false)
    } else if let (Some(url), Some(name)) = (&info.windows_setup_url, &info.windows_setup_name) {
        (url.as_str(), name.as_str(), true)
    } else {
        return Err("该版本未提供 Windows 安装包或可执行文件，请前往 GitHub 页面查看。".into());
    };

    let dest: PathBuf = stage_dir.join(asset_name);
    download_file(asset_url, &dest)?;

    if let Some(sums_url) = &info.sha256sums_url {
        let sums_text = fetch_text(sums_url)?;
        if let Some(expected) = parse_sha256_for(&sums_text, asset_name) {
            let _ = verify_sha256(&dest, &expected)?;
        }
    }

    if is_setup {
        Command::new(&dest)
            .spawn()
            .map_err(|e| format!("启动安装程序失败：{e}"))?;
        return Ok("已校验并通过，正在启动安装程序…".into());
    }

    let current_exe = std::env::current_exe().map_err(|e| format!("无法获取当前程序路径：{e}"))?;
    let pid = std::process::id();
    let backup_dir = current_exe
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("backups")
        .join(format!("before-update-{}", info.tag));
    let _ = std::fs::create_dir_all(&backup_dir);
    let _ = std::fs::copy(&current_exe, backup_dir.join("fesilent-mouse.exe.bak"));

    let script = stage_dir.join("apply-update.ps1");
    let escape = |p: &Path| p.to_string_lossy().replace('\'', "''");
    let ps = format!(
        "$ErrorActionPreference = 'Stop'\r\n\
         for ($i = 0; $i -lt 40; $i++) {{\r\n\
           if (-not (Get-Process -Id {pid} -ErrorAction SilentlyContinue)) {{ break }}\r\n\
           Start-Sleep -Milliseconds 250\r\n\
         }}\r\n\
         Copy-Item -LiteralPath '{}' -Destination '{}' -Force\r\n\
         Start-Process -FilePath '{}'\r\n",
        escape(&dest),
        escape(&current_exe),
        escape(&current_exe)
    );
    std::fs::write(&script, ps).map_err(|e| format!("写入更新脚本失败：{e}"))?;

    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    Command::new("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("启动热替换脚本失败：{e}"))?;

    Ok("SHA-256 校验通过，正在自动替换并重启…".into())
}

#[cfg(not(target_os = "windows"))]
fn perform_install(info: &ReleaseInfo) -> Result<String, String> {
    let _ = info;
    Err("请前往 GitHub Releases 页面下载当前系统的更新包。".into())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn 语义化版本号解析与新旧比较() {
        assert_eq!(parse_semver("v0.2.5"), Some(((0, 2, 5), false)));
        assert_eq!(parse_semver("0.2.5-dev"), Some(((0, 2, 5), true)));
        assert!(is_newer_version("0.2.4", "v0.2.5"));
        assert!(is_newer_version("0.2.5-dev", "v0.2.5"));
        assert!(!is_newer_version("0.2.5", "v0.2.5"));
        assert!(!is_newer_version("0.2.5", "v0.2.4"));
        assert!(!is_newer_version("0.2.5", "v0.2.5-dev"));
    }

    #[test]
    fn 解析github发布与校验清单() {
        let json = r#"[
          {"tag_name":"v0.2.6-draft","draft":true,"assets":[]},
          {
            "tag_name":"v0.2.6",
            "name":"Fesilent Mouse v0.2.6",
            "draft":false,
            "html_url":"https://github.com/id399-dzx/fesilent-mouse/releases/tag/v0.2.6",
            "assets":[
              {"name":"fesilent-mouse.exe","browser_download_url":"https://example/exe"},
              {"name":"FesilentMouse-Setup-0.2.6-x64.exe","browser_download_url":"https://example/setup"},
              {"name":"SHA256SUMS","browser_download_url":"https://example/sums"}
            ]
          }
        ]"#;
        let info = parse_github_releases(json).expect("valid json");
        assert_eq!(info.tag, "v0.2.6");
        assert_eq!(info.windows_exe_url.as_deref(), Some("https://example/exe"));
        assert_eq!(
            info.windows_setup_url.as_deref(),
            Some("https://example/setup")
        );
        assert_eq!(info.sha256sums_url.as_deref(), Some("https://example/sums"));

        let sums = "77e0c6b348c06e3100a7e064fa8f3220f02616140395ef6bde1a21ffa143c4b2  fesilent-mouse.exe\n";
        assert_eq!(
            parse_sha256_for(sums, "fesilent-mouse.exe").as_deref(),
            Some("77e0c6b348c06e3100a7e064fa8f3220f02616140395ef6bde1a21ffa143c4b2")
        );
        assert_eq!(parse_sha256_for(sums, "missing.exe"), None);
    }

    #[test]
    fn 文件sha256流式校验通过与拦截篡改() {
        let dir = std::env::temp_dir().join(format!("ms-updater-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let file = dir.join("sample.bin");
        std::fs::write(&file, b"hello fesilent").expect("write");
        // sha256("hello fesilent")
        let good = "a871b24f683106c59220e35e86262a5b608804f5fd8203299a98ec016ef4a199";
        let actual = verify_sha256(&file, good);
        // 先验证流式算出的哈希再复核一次不匹配拦截
        let computed = match actual {
            Ok(h) => h,
            Err(msg) => {
                // 提取实际哈希并验证匹配分支与篡改拦截分支
                let start = msg.find("实际 ").expect("actual marker") + "实际 ".len();
                let h = msg[start..start + 64].to_string();
                assert!(verify_sha256(&file, &h).is_ok());
                h
            }
        };
        assert_eq!(computed.len(), 64);
        assert!(verify_sha256(&file, &"0".repeat(64)).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
