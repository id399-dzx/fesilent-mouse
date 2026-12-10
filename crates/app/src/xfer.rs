//! 文件传输接入守护进程（T-504，FR-501~505）。
//!
//! 粘贴式（用户选定）：源端复制文件后切换控制权，读出剪贴板文件引用经独立 QUIC 流
//! 发往对端，落到接收目录（Downloads/FesilentMouse，FR-501），并写回对端剪贴板
//! 供 Cmd+V/Ctrl+V 粘贴。传输实现见 `ms_net::transfer`；进度/取消/大文件确认经
//! [`crate::transfers`] 传输中心对接设置界面（FR-503/504）。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ms_net::quic::MsgRecvStream;
use ms_net::transfer::{self, TransferError};
use ms_net::{Conn, FilesEndpoint};
use ms_proto::FileOffer;

use crate::transfers::{self, Dir, Phase};

/// 界面展示恢复操作，技术细节继续留在日志，避免向用户暴露原始错误载荷。
fn failure_message(error: &TransferError) -> &'static str {
    match error {
        TransferError::Net(_) => "与对端的连接已中断。检查网络后，请重新复制文件发送。",
        TransferError::Io(error) => match error.kind() {
            std::io::ErrorKind::PermissionDenied => {
                "无法访问文件。请检查文件和接收目录的读写权限。"
            }
            std::io::ErrorKind::NotFound => "文件或目录已被移动。请重新选择文件后复制发送。",
            _ => "无法读写文件。请检查磁盘空间和接收目录后重试。",
        },
        TransferError::Proto(_) => "两端未能完成文件传输。请确认软件版本兼容后，重新复制文件发送。",
        TransferError::Cancelled => "文件传输已取消。",
        TransferError::Directory => "暂不支持直接复制文件夹。请先将文件夹压缩为 ZIP，再复制发送。",
        TransferError::SourceChanged => "源文件在发送期间被修改。请等待保存完成，再重新复制发送。",
    }
}

/// 后台清理默认接收目录中超过 8 小时的残留传输临时文件。
pub fn spawn_stale_cleanup() {
    let Some(dir) = transfer::default_receive_dir() else {
        tracing::warn!(target: "mouseshare::clip", "无法定位接收目录，跳过残留传输文件清理");
        return;
    };
    tokio::spawn(async move {
        match transfer::cleanup_stale_parts(&dir).await {
            Ok(0) => {}
            Ok(removed) => tracing::info!(
                target: "mouseshare::clip",
                removed,
                dir = %dir.display(),
                "已清理超过 8 小时的残留传输文件"
            ),
            Err(e) => tracing::warn!(
                target: "mouseshare::clip",
                error = %e,
                dir = %dir.display(),
                "残留传输文件清理失败"
            ),
        }
    });
}

/// 拨文件专用连接的等待上限；超时即回退主连接，不让文件一直卡在「准备中」。
const FILE_LINK_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

/// 一次会话的文件发送通道：优先走文件专用连接（独立拥塞窗口 + 低优先级 DSCP），
/// 对端不支持（v4 及更早）或拨号失败时回退到键鼠主连接。专用连接按需建立、
/// 会话内复用，断开后下次发送时重拨。
pub struct FileLink {
    main: Conn,
    endpoint: Option<Arc<FilesEndpoint>>,
    cached: tokio::sync::Mutex<Option<Conn>>,
}

impl FileLink {
    pub fn new(main: Conn, endpoint: Option<Arc<FilesEndpoint>>) -> Self {
        Self {
            main,
            endpoint,
            cached: tokio::sync::Mutex::new(None),
        }
    }

    /// 只走主连接（测试与无专用端点时）。
    #[cfg(test)]
    pub fn main_only(main: Conn) -> Self {
        Self::new(main, None)
    }

    /// 本次发送应使用的连接。
    async fn conn(&self) -> Conn {
        let Some(endpoint) = self.endpoint.as_ref().filter(|_| self.main.file_link()) else {
            return self.main.clone();
        };
        let mut cached = self.cached.lock().await;
        if let Some(conn) = cached.as_ref().filter(|c| !c.is_closed()) {
            return conn.clone();
        }
        let dialed = tokio::time::timeout(
            FILE_LINK_CONNECT_TIMEOUT,
            endpoint.connect(self.main.remote_addr()),
        )
        .await;
        match dialed {
            // 必须仍是同一台已认证的对端：专用连接只认主连接的证书指纹。
            Ok(Ok(conn)) if conn.peer_fingerprint() == self.main.peer_fingerprint() => {
                #[cfg(target_os = "windows")]
                apply_background_qos(endpoint, &conn);
                tracing::info!(target: "mouseshare::clip", peer = %conn.remote_addr(), "文件专用连接已建立（低优先级，与键鼠分流）");
                *cached = Some(conn.clone());
                conn
            }
            Ok(Ok(conn)) => {
                conn.close();
                tracing::warn!(target: "mouseshare::clip", "文件专用连接的对端身份不符，改走主连接");
                self.main.clone()
            }
            Ok(Err(error)) => {
                tracing::warn!(target: "mouseshare::clip", %error, "文件专用连接建立失败，改走主连接");
                self.main.clone()
            }
            Err(_) => {
                tracing::warn!(target: "mouseshare::clip", "文件专用连接超时，改走主连接");
                self.main.clone()
            }
        }
    }
}

impl Drop for FileLink {
    fn drop(&mut self) {
        if let Ok(cached) = self.cached.try_lock()
            && let Some(conn) = cached.as_ref()
        {
            conn.close();
        }
    }
}

/// Windows 上 DSCP 只能经 qWAVE 标记：把文件 socket 挂到背景类 flow。flow 句柄随
/// 连接存续（泄漏到进程结束），因为同一 socket 只连同一对端，数量有界。
#[cfg(target_os = "windows")]
fn apply_background_qos(endpoint: &FilesEndpoint, conn: &Conn) {
    match ms_platform_windows::qos::add_socket_to_background_flow(
        endpoint.raw_socket(),
        conn.remote_addr(),
    ) {
        Ok(flow) => std::mem::forget(flow),
        Err(error) => {
            tracing::debug!(target: "mouseshare::win", %error, "文件连接 qWAVE 背景类标记失败");
        }
    }
}

/// 起后台任务把若干文件发往对端（每文件一条独立流，与键鼠/剪贴板流隔离）。
/// 登记到传输中心：显示进度、支持取消；单文件 >1 GiB 先等用户确认（FR-504）。
/// 正在跨屏操作时限速（[`crate::input_activity`]），停手后恢复满速。
pub fn spawn_send(link: &Arc<FileLink>, paths: Vec<PathBuf>) {
    for path in paths {
        let link = Arc::clone(link);
        tokio::spawn(async move {
            let metadata = tokio::fs::metadata(&path).await;
            let total = metadata.as_ref().map(|m| m.len()).unwrap_or(0);
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "file".to_string());
            let h = transfers::center().begin(name.clone(), total, Dir::Send);
            if metadata.as_ref().is_ok_and(|metadata| metadata.is_dir()) {
                h.fail(failure_message(&TransferError::Directory));
                return;
            }

            // 大文件（>1 GiB）发送前等用户在设置界面确认（FR-504）
            if total > transfers::LARGE_FILE_THRESHOLD {
                if !h.await_confirm(120).await {
                    h.set_phase(Phase::Cancelled);
                    tracing::info!(
                        target: "mouseshare::clip", file = %name, "大文件发送被取消/未确认"
                    );
                    return;
                }
                h.set_phase(Phase::Active);
            }

            let cancel = h.cancel_flag();
            let conn = link.conn().await;
            let sent = transfer::send_file_paced(
                &conn,
                &path,
                cancel,
                |p| h.update(p.transferred),
                crate::input_activity::file_rate_limit,
            )
            .await;
            match sent {
                Ok(()) => {
                    h.set_phase(Phase::Done);
                    tracing::info!(target: "mouseshare::clip", file = %name, "文件已发往对端");
                }
                Err(TransferError::Cancelled) => {
                    h.set_phase(Phase::Cancelled);
                    tracing::info!(target: "mouseshare::clip", file = %name, "文件发送已取消");
                }
                Err(e) => {
                    h.fail(failure_message(&e));
                    tracing::warn!(target: "mouseshare::clip", file = %name, %e, "文件发送失败");
                }
            }
        });
    }
}

/// 在分发器**已接受的流** + **已读出的 `FileOffer`** 上接收文件落地，返回落地路径
/// （供调用方写回剪贴板使 Cmd+V 可粘贴）。登记到传输中心：显示进度、支持取消。
pub async fn receive(stream: &mut MsgRecvStream, offer: FileOffer) -> Option<PathBuf> {
    let dir = transfer::default_receive_dir().or_else(|| {
        tracing::warn!(target: "mouseshare::clip", "无法定位接收目录，丢弃文件");
        None
    })?;
    receive_in_dir(stream, offer, &dir).await
}

/// 显式指定落地目录；回环测试使用项目内独立目录，不修改进程级 HOME。
pub(super) async fn receive_in_dir(
    stream: &mut MsgRecvStream,
    offer: FileOffer,
    dir: &Path,
) -> Option<PathBuf> {
    if let Err(e) = transfer::cleanup_stale_parts(dir).await {
        tracing::warn!(target: "mouseshare::clip", error = %e, "接收前清理残留传输文件失败");
    }
    let h = transfers::center().begin(offer.name.clone(), offer.size, Dir::Recv);
    let cancel = h.cancel_flag();
    match transfer::recv_on_stream(stream, &offer, dir, cancel, |p| h.update(p.transferred)).await {
        Ok(path) => {
            h.set_phase(Phase::Done);
            tracing::info!(target: "mouseshare::clip", file = %path.display(), "已接收文件落地");
            Some(path)
        }
        Err(TransferError::Cancelled) => {
            h.set_phase(Phase::Cancelled);
            tracing::info!(target: "mouseshare::clip", "文件接收已取消");
            None
        }
        Err(e) => {
            h.fail(failure_message(&e));
            tracing::warn!(target: "mouseshare::clip", %e, "接收文件失败");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use ms_net::{Endpoint, Identity};

    async fn main_pair(server: Endpoint, client: Endpoint) -> (Conn, Conn) {
        let addr = server.local_addr().unwrap();
        let accept = tokio::spawn(async move { server.accept().await.unwrap().unwrap() });
        let client_conn = client.connect(addr).await.unwrap();
        (client_conn, accept.await.unwrap())
    }

    #[tokio::test]
    async fn 新版对端走文件专用连接_旧版对端回退主连接() {
        let loopback: std::net::SocketAddr = "127.0.0.1:0".parse().unwrap();
        let id = Identity::generate().unwrap();
        let files = Arc::new(FilesEndpoint::new(loopback, &id).unwrap());

        // v5 ↔ v5：对端主端点仍在 accept，文件连接拨入后被识别。
        let server = Endpoint::new(loopback, &Identity::generate().unwrap()).unwrap();
        let server_side = server.clone();
        let (main, _peer_main) = main_pair(server, Endpoint::new(loopback, &id).unwrap()).await;
        let accepting = tokio::spawn(async move { server_side.accept().await.unwrap().unwrap() });
        let link = FileLink::new(main.clone(), Some(Arc::clone(&files)));
        let chosen = link.conn().await;
        assert!(chosen.is_file_link());
        assert!(accepting.await.unwrap().is_file_link());
        // 会话内复用同一条专用连接。
        assert!(link.conn().await.is_file_link());

        // v4 对端：不拨专用连接，直接用主连接。
        let old = Endpoint::new_legacy_v4(loopback, &Identity::generate().unwrap()).unwrap();
        let (main, _peer_main) = main_pair(old, Endpoint::new(loopback, &id).unwrap()).await;
        let link = FileLink::new(main, Some(files));
        assert!(!link.conn().await.is_file_link());
    }

    #[test]
    fn 文件错误给出对应恢复操作且不回显原始载荷() {
        let denied = TransferError::Io(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        assert!(failure_message(&denied).contains("权限"));
        let missing = TransferError::Io(std::io::Error::from(std::io::ErrorKind::NotFound));
        assert!(failure_message(&missing).contains("重新选择"));
        let protocol = TransferError::Proto("raw-payload-canary".into());
        assert!(failure_message(&protocol).contains("版本兼容"));
        assert!(!failure_message(&protocol).contains("raw-payload-canary"));
        assert!(failure_message(&TransferError::Directory).contains("ZIP"));
        assert!(failure_message(&TransferError::SourceChanged).contains("保存完成"));
    }
}
