//! 局域网附近设备：互控启用期间常驻 mDNS 广播与浏览（不随单次连接启停），
//! 发现结果写入 [`ConnStatus`]，供界面列表与连接循环共用。
//!
//! 发现广播只用于展示与选址，不授予任何信任：连接仍须 TLS 指纹校验/人工配对。

use std::sync::Arc;

use ms_net::{Advertisement, Discovery, DiscoveryEvent};
use tokio::task::JoinHandle;

use crate::status::ConnStatus;

/// 本机广播的系统标识（SPEC §2 TXT `os`）。
pub fn local_os() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "other"
    }
}

pub struct NearbyService {
    discovery: Discovery,
    advertisement: Option<Advertisement>,
    status: Arc<ConnStatus>,
    task: JoinHandle<()>,
}

impl NearbyService {
    /// 启动浏览；`port` 为 Some 时同时广播本机（手动直连模式端口随机，不广播）。
    /// 须在 tokio 运行时内调用。
    /// `name` 为本机显示名（用户命名，未设置时为电脑名）。
    pub async fn start(
        own_id: &str,
        name: String,
        port: Option<u16>,
        status: Arc<ConnStatus>,
    ) -> Result<Self, String> {
        let mut discovery = Discovery::new().map_err(|e| e.to_string())?;
        let advertisement = match port {
            Some(port) => {
                let model = tokio::task::spawn_blocking(crate::device_model::local_or_detect)
                    .await
                    .map_err(|e| e.to_string())?;
                let ad = Advertisement {
                    device_id: own_id.to_owned(),
                    name,
                    model: model.name.clone(),
                    form: model.form.code(),
                    os: local_os().to_owned(),
                    port,
                    busy: false,
                };
                discovery.advertise(&ad).map_err(|e| e.to_string())?;
                Some(ad)
            }
            None => None,
        };
        let mut events = discovery
            .browse(own_id.to_owned())
            .map_err(|e| e.to_string())?;
        status.clear_nearby();
        let sink = Arc::clone(&status);
        let task = tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                match event {
                    DiscoveryEvent::Found(peer) => sink.upsert_nearby(peer),
                    DiscoveryEvent::Lost { device_id } => sink.remove_nearby(&device_id),
                }
            }
        });
        Ok(Self {
            discovery,
            advertisement,
            status,
            task,
        })
    }

    /// 本机改名后更新广播中的电脑名（名字没变时不重新宣告）。
    pub fn set_name(&mut self, name: String) {
        let Some(ad) = self.advertisement.as_mut() else {
            return;
        };
        if ad.name == name {
            return;
        }
        ad.name = name;
        if let Err(error) = self.discovery.advertise(ad) {
            tracing::warn!(target: "mouseshare::app", %error, "更新局域网广播失败");
        }
    }

    /// 会话开始/结束时更新广播中的 busy，其他设备据此显示「使用中」并跳过自动连接。
    pub fn set_busy(&mut self, busy: bool) {
        let Some(ad) = self.advertisement.as_mut() else {
            return;
        };
        if ad.busy == busy {
            return;
        }
        ad.busy = busy;
        if let Err(error) = self.discovery.advertise(ad) {
            tracing::warn!(target: "mouseshare::app", %error, "更新局域网广播失败");
        }
    }
}

impl Drop for NearbyService {
    fn drop(&mut self) {
        self.task.abort();
        self.discovery.shutdown();
        self.status.clear_nearby();
    }
}
