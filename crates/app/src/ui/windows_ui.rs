//! 工作空间与悬浮胶囊共用的安全交互：传输中禁止切换设备、发送前核对接收方、清空历史前确认。
//! （原为 Windows 专用，2026-12-15 起两端共用。）
use super::{App, status_capsule::CapsuleDevice};
use crate::{cliphist, shelf::ShelfItem, transfers};
use std::path::PathBuf;

impl App {
    pub(super) fn switch_blocked(&self, id: &str) -> Option<&'static str> {
        let status = &self.handle.status;
        if transfers::center().has_active() || status.shelf_pending() {
            return Some("请先完成或取消文件传输，再切换设备。");
        }
        status.peer_busy(id).then_some(BUSY)
    }
}
pub(super) const BUSY: &str = "设备正忙，请稍后再试。";

pub(super) fn active_first(
    mut devices: Vec<CapsuleDevice>,
    id: Option<&str>,
) -> Vec<CapsuleDevice> {
    if let Some(i) = devices.iter().position(|d| Some(d.id.as_str()) == id) {
        devices[..=i].rotate_right(1);
    }
    devices
}

pub(super) fn batch_paths(items: &[ShelfItem]) -> Vec<PathBuf> {
    items
        .iter()
        .filter(|s| !s.missing && !s.is_dir)
        .map(|s| s.path.clone())
        .collect()
}

fn clear_id() -> egui::Id {
    egui::Id::new("confirm_clear_unpinned")
}

pub(super) fn clearing(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<Vec<u64>>(clear_id()).is_some())
}
pub(super) fn cancel_clear(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<Vec<u64>>(clear_id()));
}
pub(super) fn request_clear(ctx: &egui::Context, clips: &[cliphist::Entry]) {
    let ids: Vec<u64> = clips.iter().filter(|e| !e.pinned).map(|e| e.id).collect();
    if !ids.is_empty() {
        ctx.data_mut(|d| d.insert_temp(clear_id(), ids));
        ctx.request_repaint();
    }
}

pub(super) fn confirm_clear(ctx: &egui::Context) -> bool {
    let Some(ids) = ctx.data_mut(|d| d.get_temp::<Vec<u64>>(clear_id())) else {
        return false;
    };
    let mut cancel = false;
    let mut confirm = false;
    let response = egui::Modal::new(clear_id()).show(ctx, |ui| {
        ui.set_width(270.);
        ui.heading(format!("清空 {} 条普通记录？", ids.len()));
        ui.label("保留收藏、常用短语和新收到的内容。");
        ui.add_space(10.);
        ui.horizontal(|ui| {
            cancel = ui.button("取消").clicked();
            confirm = ui
                .button(egui::RichText::new("确认清空").color(egui::Color32::from_rgb(212, 64, 66)))
                .clicked();
        });
    });
    if cancel || confirm || response.should_close() {
        ctx.data_mut(|d| d.remove::<Vec<u64>>(clear_id()));
    }
    if confirm {
        cliphist::clear_confirmed(&ids);
    }
    confirm
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn busy_peer_is_blocked_unless_connected_here() {
        let status = crate::status::ConnStatus::new();
        super::super::populate_promo_nearby(&status);
        let busy = "e7".repeat(32);
        assert!(status.peer_busy(&busy));
        assert!(!status.peer_busy(&"01".repeat(32)));
        status.set_peer_fingerprint([0xe7; 32]);
        status.set_connected(true);
        assert!(!status.peer_busy(&busy));
    }
    #[test]
    fn full_batch_includes_seventh_item_and_omits_unavailable() {
        for n in [1, 6, 7, 40] {
            let mut items: Vec<_> = (0..n)
                .map(|id| ShelfItem {
                    id,
                    path: PathBuf::from(id.to_string()),
                    name: id.to_string(),
                    size: 1,
                    is_dir: false,
                    missing: false,
                    added_unix_ms: 0,
                })
                .collect();
            let paths = batch_paths(&items);
            assert_eq!(paths.len(), n as usize);
            items[0].missing = true;
            if n > 1 {
                items[1].is_dir = true;
            }
            assert_eq!(
                batch_paths(&items),
                paths.into_iter().skip(2).collect::<Vec<_>>()
            );
        }
    }
    #[test]
    fn fourth_device_becomes_visible_without_reordering_others() {
        let records = (0..4)
            .map(|i| CapsuleDevice {
                id: i.to_string(),
                name: String::new(),
                battery: None,
                busy: false,
            })
            .collect();
        let list = active_first(records, Some("3"));
        assert_eq!(
            list.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(),
            ["3", "0", "1", "2"]
        );
    }
}
