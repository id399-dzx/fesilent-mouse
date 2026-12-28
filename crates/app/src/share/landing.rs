//! 拖放来的文件该落在哪里。

use std::time::Duration;

use ms_platform::DropTarget;
use ms_proto::Uuid;
use tokio::sync::watch;
use tokio::time::timeout;

/// 文件可能比松手先到，最多等这么久。
const WAIT: Duration = Duration::from_secs(3);
/// 只记最近几次松手；对端乱发也不会越积越多。
const KEEP: usize = 64;

/// 本次会话里的每一次松手：那一批文件，和它们一起落在哪里。
#[derive(Default)]
pub struct Landings(watch::Sender<Vec<(Vec<Uuid>, Option<DropTarget>)>>);

impl Landings {
    pub fn add(&self, ids: Vec<Uuid>, target: Option<DropTarget>) {
        match &target {
            Some(target) => tracing::info!("拖放的落点：{}", target.folder.display()),
            None => tracing::info!("松手的地方不是文件夹，拖来的文件放进接收目录"),
        }
        self.0.send_modify(|landings| {
            landings.push((ids, target));
            if landings.len() > KEEP {
                landings.remove(0);
            }
        });
    }

    /// 等这个文件的落点，附带它在那一批里的位置；没有落点或等不到返回 `None`。
    pub async fn wait(&self, id: Uuid) -> Option<(DropTarget, usize)> {
        let mut landings = self.0.subscribe();
        let arrived =
            landings.wait_for(|landings| landings.iter().any(|(ids, _)| ids.contains(&id)));
        let Ok(Ok(landings)) = timeout(WAIT, arrived).await else {
            tracing::info!("没有等到拖来的文件的落点，放进接收目录");
            return None;
        };
        let index = |ids: &[Uuid]| ids.iter().position(|known| *known == id);
        let mut landings = landings.iter();
        landings.find_map(|(ids, target)| Some((target.clone()?, index(ids)?)))
    }
}
