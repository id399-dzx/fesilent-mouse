//! tracing 日志初始化：stderr + 按天滚动文件（SPEC.md §4/§7）。
//! 按天分文件，只保留最近 7 个（启动时与每天换文件时由 tracing-appender 清理，F-1072）。

use std::path::{Path, PathBuf};

use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::{EnvFilter, fmt, layer::SubscriberExt, util::SubscriberInitExt};

/// 默认日志目录（SPEC.md §4）。开发期应以 --log-dir ./logs 覆盖（CLAUDE.md §1.7）。
pub fn default_log_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Logs/FesilentMouse"))
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("FesilentMouse/logs"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

/// 保留的日志天数（SPEC §4）。
const KEEP_DAYS: usize = 7;

/// 按天滚动、只保留最近 [`KEEP_DAYS`] 个文件的日志写入器。
fn file_appender(
    log_dir: &Path,
) -> std::io::Result<tracing_appender::rolling::RollingFileAppender> {
    tracing_appender::rolling::RollingFileAppender::builder()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("mouseshare.log")
        .max_log_files(KEEP_DAYS)
        .build(log_dir)
        .map_err(std::io::Error::other)
}

/// 记哪些：RUST_LOG 优先，否则只记我们自己的代码。
pub fn filter() -> EnvFilter {
    EnvFilter::try_from_default_env().unwrap_or_else(|_| default_filter())
}

fn default_filter() -> EnvFilter {
    EnvFilter::new("mouseshare=info,ms_=info,fesilent_mouse=info")
}

/// 初始化全局日志。返回的 guard 必须存活到进程结束，否则文件日志会丢尾。
pub fn init(log_dir: &Path) -> std::io::Result<WorkerGuard> {
    std::fs::create_dir_all(log_dir)?;
    let file = file_appender(log_dir)?;
    let (file_writer, guard) = tracing_appender::non_blocking(file);

    tracing_subscriber::registry()
        .with(filter())
        .with(fmt::layer().with_writer(std::io::stderr))
        .with(fmt::layer().with_ansi(false).with_writer(file_writer))
        .init();
    Ok(guard)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    /// 收下写出来的日志，供测试查看。
    #[derive(Clone, Default)]
    struct Written(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for Written {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn 没写来源前缀的代码也进日志() {
        let written = Written::default();
        let writer = written.clone();
        let subscriber = tracing_subscriber::registry()
            .with(default_filter())
            .with(fmt::layer().with_writer(move || writer.clone()));
        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!(target: "ms_net::socket", "网络库");
            tracing::info!("主程序");
            tracing::info!(target: "mouseshare::app", "带前缀");
            tracing::debug!(target: "ms_net::socket", "网络库的细节");
            tracing::info!(target: "quinn::endpoint", "第三方库");
        });
        let log = String::from_utf8(written.0.lock().unwrap().clone()).unwrap();
        for wanted in ["网络库", "主程序", "带前缀"] {
            assert!(log.contains(wanted), "缺「{wanted}」：{log}");
        }
        for unwanted in ["细节", "第三方库"] {
            assert!(!log.contains(unwanted), "不该有「{unwanted}」：{log}");
        }
    }

    #[test]
    fn 日志只保留最近7个文件() {
        let dir = std::env::temp_dir().join(format!("fm-logs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for day in 1..=10 {
            let path = dir.join(format!("mouseshare.log.2020-01-{day:02}"));
            std::fs::write(&path, b"x").unwrap();
            // 修改时间按日期递增，清理按新旧判断。
            let t =
                std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(day * 86_400);
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(t)
                .unwrap();
        }
        std::fs::write(dir.join("other.txt"), b"keep").unwrap();
        let _writer = file_appender(&dir).unwrap();
        let logs: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("mouseshare.log"))
            .collect();
        assert!(
            logs.len() <= KEEP_DAYS,
            "最多保留 {KEEP_DAYS} 个，实际 {logs:?}"
        );
        assert!(
            !logs.iter().any(|n| n.ends_with("2020-01-01")),
            "最旧的被删"
        );
        assert!(dir.join("other.txt").exists(), "不碰别的文件");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
