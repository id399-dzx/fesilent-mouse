//! 发文件走哪条连接。

use std::sync::Arc;
use std::time::Duration;

use ms_net::{Conn, FilesEndpoint};
use tokio::sync::Mutex;
use tokio::time::{Instant, timeout};

/// 拨号最多等多久。
const DIAL_WAIT: Duration = Duration::from_secs(3);
/// 拨不通以后，这么久之内不再拨，免得每个文件都白等一次。
const RETRY_AFTER: Duration = Duration::from_secs(30);

/// 优先用文件连接，要用的时候才拨；不行就用主连接。
pub struct Link {
    pub main: Conn,
    pub endpoint: Option<Arc<FilesEndpoint>>,
    /// 刚拨通时叫一次。
    pub ready: fn(&FilesEndpoint, &Conn),
    /// 上一次拨号的结果：拨通的连接，或失败的时间。
    pub dialed: Mutex<Option<Result<Conn, Instant>>>,
}

impl Link {
    /// 现在发文件该用的连接。
    pub async fn conn(&self) -> Conn {
        // 拨号时一直锁着，同时要发的几个文件共用这一次的结果。
        let mut dialed = self.dialed.lock().await;
        match &*dialed {
            Some(Ok(conn)) if !conn.is_closed() => return conn.clone(),
            Some(Err(at)) if at.elapsed() < RETRY_AFTER => return self.main.clone(),
            _ => {}
        }
        let result = self.dial().await;
        *dialed = Some(result.clone().map_err(|_| Instant::now()));
        result.unwrap_or_else(|reason| {
            tracing::warn!("文件改走主连接：{reason}");
            self.main.clone()
        })
    }

    async fn dial(&self) -> Result<Conn, String> {
        let endpoint = self.endpoint.as_ref().ok_or("没有文件端点")?;
        let dialing = timeout(DIAL_WAIT, endpoint.connect(self.main.remote_addr()));
        let conn = dialing.await.map_err(|_| "文件连接拨号超时")?;
        let conn = conn.map_err(|error| error.to_string())?;
        if conn.peer_fingerprint() != self.main.peer_fingerprint() {
            conn.close();
            return Err("接文件连接的不是主连接的对方".into());
        }
        tracing::info!("文件连接已拨通：{}", conn.remote_addr());
        (self.ready)(endpoint, &conn);
        Ok(conn)
    }
}
