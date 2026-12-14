//! 托盘面板的亮度逻辑（F-1068）：拖动写入节流、面板贴托盘图标定位。

use std::time::{Duration, Instant};

use egui::{Pos2, Rect, Vec2};

/// 拖动中两次写入的最小间隔：DDC/CI 一次写入要数十毫秒，太快会堵塞显示器。
pub const WRITE_INTERVAL: Duration = Duration::from_millis(150);

/// 拖动写入节流：拖动中最多每 [`WRITE_INTERVAL`] 写一次最新值，松手必写最终值。
#[derive(Debug, Default)]
pub struct Throttle {
    last_sent: Option<Instant>,
    last_value: Option<u8>,
}

impl Throttle {
    /// 拖动中给出新值：到了可以写的时候返回要写的值。
    pub fn offer(&mut self, now: Instant, percent: u8) -> Option<u8> {
        if self.last_value == Some(percent) {
            return None;
        }
        let due = self
            .last_sent
            .is_none_or(|sent| now.saturating_duration_since(sent) >= WRITE_INTERVAL);
        if !due {
            return None;
        }
        self.last_sent = Some(now);
        self.last_value = Some(percent);
        Some(percent)
    }

    /// 松手：无论间隔，返回最终值并重置。
    pub fn release(&mut self, percent: u8) -> u8 {
        self.last_sent = None;
        self.last_value = None;
        percent
    }
}

/// 面板左上角（逻辑坐标）：贴着托盘图标、朝工作区内侧弹出，并整体夹在工作区内。
/// 任务栏方向由图标相对工作区的位置判断（图标在工作区之外的那一侧就是任务栏）。
pub fn panel_origin(icon: Rect, work: Rect, size: Vec2) -> Pos2 {
    const GAP: f32 = 8.0;
    let c = icon.center();
    let (x, y) = if c.y >= work.max.y {
        (c.x - size.x / 2.0, work.max.y - size.y - GAP)
    } else if c.y <= work.min.y {
        (c.x - size.x / 2.0, work.min.y + GAP)
    } else if c.x <= work.min.x {
        (work.min.x + GAP, c.y - size.y / 2.0)
    } else if c.x >= work.max.x {
        (work.max.x - size.x - GAP, c.y - size.y / 2.0)
    } else {
        // 图标在工作区内（如溢出托盘弹窗里）：放在图标上方。
        (c.x - size.x / 2.0, icon.min.y - size.y - GAP)
    };
    let clamp = |v: f32, lo: f32, hi: f32| v.min(hi).max(lo);
    Pos2::new(
        clamp(x, work.min.x + GAP, work.max.x - size.x - GAP),
        clamp(y, work.min.y + GAP, work.max.y - size.y - GAP),
    )
}

/// 预览用的假亮度后端：两块显示器，一块不支持（检查面板样式）。
pub fn preview_backend() -> Box<dyn ms_platform::brightness::Brightness> {
    struct Preview;
    impl ms_platform::brightness::Brightness for Preview {
        fn list(&mut self) -> Vec<ms_platform::brightness::DisplayBrightness> {
            vec![
                ms_platform::brightness::DisplayBrightness {
                    id: "a".into(),
                    name: "DELL U3824DW".into(),
                    percent: Some(65),
                    estimated: false,
                    unsupported: None,
                },
                ms_platform::brightness::DisplayBrightness {
                    id: "b".into(),
                    name: "笔记本屏幕".into(),
                    percent: Some(80),
                    estimated: false,
                    unsupported: None,
                },
                ms_platform::brightness::DisplayBrightness {
                    id: "c".into(),
                    name: "外接显示器".into(),
                    percent: None,
                    estimated: false,
                    unsupported: Some("显示器没有响应 DDC/CI（可能未在显示器菜单里开启）".into()),
                },
            ]
        }
        fn set(&mut self, _: &str, _: u8) -> ms_platform::Result<()> {
            Ok(())
        }
    }
    Box::new(Preview)
}

/// 面板看到的亮度状态。
#[derive(Debug, Clone, Default)]
pub struct PanelState {
    pub displays: Vec<ms_platform::brightness::DisplayBrightness>,
    /// 正在读取（打开面板后的第一次枚举）。
    pub loading: bool,
}

enum Command {
    Refresh,
    Drag { id: String, percent: u8 },
    Release { id: String, percent: u8 },
}

/// 后台亮度服务：独占平台亮度接口，界面只发命令、读快照，不等硬件。
pub struct BrightnessService {
    tx: std::sync::mpsc::Sender<Command>,
    state: std::sync::Arc<std::sync::Mutex<PanelState>>,
}

impl BrightnessService {
    /// 启动后台线程。`make` 在线程内创建平台接口（None = 平台不支持）；`changed` 在状态变化后调用（请求重画）。
    pub fn spawn(
        make: impl FnOnce() -> Option<Box<dyn ms_platform::brightness::Brightness>> + Send + 'static,
        changed: impl Fn() + Send + 'static,
    ) -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<Command>();
        let state = std::sync::Arc::new(std::sync::Mutex::new(PanelState::default()));
        let shared = std::sync::Arc::clone(&state);
        std::thread::Builder::new()
            .name("ms-brightness".into())
            .spawn(move || worker(make(), &rx, &shared, &changed))
            .ok();
        Self { tx, state }
    }

    pub fn refresh(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.loading = true;
        }
        let _ = self.tx.send(Command::Refresh);
    }

    /// 拖动中：节流写入。
    pub fn drag(&self, id: &str, percent: u8) {
        let _ = self.tx.send(Command::Drag {
            id: id.to_string(),
            percent,
        });
    }

    /// 松手：立即写最终值。
    pub fn release(&self, id: &str, percent: u8) {
        let _ = self.tx.send(Command::Release {
            id: id.to_string(),
            percent,
        });
    }

    pub fn snapshot(&self) -> PanelState {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

/// 后台线程：拖动值按显示器合并、节流写入；松手立即写；空闲时把被节流挡下的最新值补写。
fn worker(
    mut device: Option<Box<dyn ms_platform::brightness::Brightness>>,
    rx: &std::sync::mpsc::Receiver<Command>,
    state: &std::sync::Mutex<PanelState>,
    changed: &dyn Fn(),
) {
    use std::collections::HashMap;
    let mut throttles: HashMap<String, Throttle> = HashMap::new();
    let mut pending: HashMap<String, u8> = HashMap::new();
    let update = |id: &str, percent: u8| {
        if let Ok(mut s) = state.lock()
            && let Some(d) = s.displays.iter_mut().find(|d| d.id == id)
        {
            d.percent = Some(percent);
            d.estimated = false;
        }
    };
    loop {
        let command = if pending.is_empty() {
            match rx.recv() {
                Ok(command) => Some(command),
                Err(_) => return,
            }
        } else {
            match rx.recv_timeout(Duration::from_millis(30)) {
                Ok(command) => Some(command),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            }
        };
        match command {
            Some(Command::Refresh) => {
                let displays = device.as_mut().map(|d| d.list()).unwrap_or_default();
                if device.is_none() {
                    tracing::info!(target: "mouseshare::ui", "亮度：本平台未提供亮度接口");
                }
                if let Ok(mut s) = state.lock() {
                    s.displays = displays;
                    s.loading = false;
                }
                changed();
            }
            Some(Command::Drag { id, percent }) => {
                pending.insert(id, percent);
            }
            Some(Command::Release { id, percent }) => {
                pending.remove(&id);
                let value = throttles.entry(id.clone()).or_default().release(percent);
                if let Some(d) = device.as_mut() {
                    match d.set(&id, value) {
                        Ok(()) => {
                            tracing::info!(target: "mouseshare::ui", %id, percent = value, "亮度：已设置");
                            update(&id, value);
                        }
                        Err(error) => {
                            tracing::warn!(target: "mouseshare::ui", %id, %error, "亮度：设置失败");
                        }
                    }
                }
                changed();
                continue;
            }
            None => {}
        }
        // 写出被节流挡下的拖动值（每块显示器只写最新一个）。
        let now = Instant::now();
        let ids: Vec<String> = pending.keys().cloned().collect();
        for id in ids {
            let Some(&percent) = pending.get(&id) else {
                continue;
            };
            if let Some(value) = throttles.entry(id.clone()).or_default().offer(now, percent) {
                pending.remove(&id);
                if let Some(d) = device.as_mut() {
                    match d.set(&id, value) {
                        Ok(()) => update(&id, value),
                        Err(error) => {
                            tracing::warn!(target: "mouseshare::ui", %id, %error, "亮度：拖动中设置失败");
                        }
                    }
                }
            } else if throttles
                .get(&id)
                .is_some_and(|t| t.last_value == Some(percent))
            {
                pending.remove(&id);
            }
        }
    }
}

/// 由托盘图标位置推出工作区：图标离显示器哪条边最近，任务栏就在哪边，工作区到图标为止。
/// （winit 只给整块显示器的范围，不给任务栏；这样不必调平台接口。）
pub fn work_area_from_icon(monitor: Rect, icon: Rect) -> Rect {
    const GAP: f32 = 2.0;
    let c = icon.center();
    let distances = [
        c.y - monitor.min.y,
        monitor.max.y - c.y,
        c.x - monitor.min.x,
        monitor.max.x - c.x,
    ];
    let nearest = (0..4)
        .min_by(|a, b| distances[*a].total_cmp(&distances[*b]))
        .unwrap_or(1);
    let mut work = monitor;
    match nearest {
        0 => work.min.y = icon.max.y + GAP,
        1 => work.max.y = icon.min.y - GAP,
        2 => work.min.x = icon.max.x + GAP,
        _ => work.max.x = icon.min.x - GAP,
    }
    work
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Fake {
        writes: Arc<Mutex<Vec<(String, u8)>>>,
    }

    impl ms_platform::brightness::Brightness for Fake {
        fn list(&mut self) -> Vec<ms_platform::brightness::DisplayBrightness> {
            vec![ms_platform::brightness::DisplayBrightness {
                id: "a".into(),
                name: "外接显示器".into(),
                percent: Some(70),
                estimated: false,
                unsupported: None,
            }]
        }
        fn set(&mut self, id: &str, percent: u8) -> ms_platform::Result<()> {
            self.writes.lock().unwrap().push((id.to_string(), percent));
            Ok(())
        }
    }

    fn wait(mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !done() {
            assert!(Instant::now() < deadline, "后台服务超时");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn 服务刷新得到列表_拖动节流_松手必写最终值() {
        let fake = Fake::default();
        let writes = fake.writes.clone();
        let service = BrightnessService::spawn(move || Some(Box::new(fake)), || {});
        service.refresh();
        wait(|| service.snapshot().displays.len() == 1);
        assert_eq!(service.snapshot().displays[0].percent, Some(70));
        for p in [10, 11, 12, 13, 14] {
            service.drag("a", p);
        }
        service.release("a", 40);
        wait(|| writes.lock().unwrap().last() == Some(&("a".to_string(), 40)));
        let all = writes.lock().unwrap().clone();
        assert!(all.len() <= 3, "快速拖动被节流：{all:?}");
        assert_eq!(
            service.snapshot().displays[0].percent,
            Some(40),
            "界面状态跟着更新"
        );
    }

    #[test]
    fn 平台不支持时列表为空且不崩() {
        let service = BrightnessService::spawn(|| None, || {});
        service.refresh();
        wait(|| !service.snapshot().loading);
        assert!(service.snapshot().displays.is_empty());
    }

    #[test]
    fn 由图标位置推出工作区() {
        let monitor = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(1920.0, 1080.0));
        let bottom = Rect::from_min_size(Pos2::new(1700.0, 1048.0), Vec2::new(24.0, 24.0));
        assert_eq!(work_area_from_icon(monitor, bottom).max.y, 1046.0);
        let top = Rect::from_min_size(Pos2::new(1300.0, 2.0), Vec2::new(22.0, 22.0));
        assert_eq!(work_area_from_icon(monitor, top).min.y, 26.0);
        let left = Rect::from_min_size(Pos2::new(18.0, 500.0), Vec2::new(24.0, 24.0));
        assert_eq!(work_area_from_icon(monitor, left).min.x, 44.0);
        let right = Rect::from_min_size(Pos2::new(1878.0, 500.0), Vec2::new(24.0, 24.0));
        assert_eq!(work_area_from_icon(monitor, right).max.x, 1876.0);
        // 推出的工作区配合 panel_origin：任务栏在下时面板在图标上方。
        let p = panel_origin(
            bottom,
            work_area_from_icon(monitor, bottom),
            Vec2::new(300.0, 200.0),
        );
        assert_eq!(p.y, 1046.0 - 200.0 - 8.0);
    }

    #[test]
    fn 节流只写最新值且间隔足够_松手必写() {
        let t0 = Instant::now();
        let mut throttle = Throttle::default();
        assert_eq!(throttle.offer(t0, 10), Some(10), "第一次立即写");
        assert_eq!(throttle.offer(t0 + Duration::from_millis(50), 20), None);
        assert_eq!(throttle.offer(t0 + Duration::from_millis(100), 30), None);
        assert_eq!(
            throttle.offer(t0 + Duration::from_millis(150), 40),
            Some(40),
            "到间隔写最新值"
        );
        assert_eq!(throttle.offer(t0 + Duration::from_millis(160), 40), None);
        assert_eq!(throttle.release(55), 55, "松手立即写最终值");
        assert_eq!(
            throttle.offer(t0 + Duration::from_millis(170), 60),
            Some(60),
            "松手后重新开始"
        );
        assert_eq!(
            throttle.offer(t0 + Duration::from_millis(400), 60),
            None,
            "值没变不重复写"
        );
    }

    fn work() -> Rect {
        Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1920.0, 1040.0))
    }

    #[test]
    fn 任务栏在下_面板在图标上方() {
        let icon = Rect::from_min_size(Pos2::new(1700.0, 1048.0), Vec2::new(24.0, 24.0));
        let p = panel_origin(icon, work(), Vec2::new(300.0, 200.0));
        assert_eq!(p.y, 1040.0 - 200.0 - 8.0);
        assert!(p.x + 300.0 <= 1920.0 && p.x >= 0.0);
    }

    #[test]
    fn 菜单栏在上_面板在图标下方() {
        let work = Rect::from_min_max(Pos2::new(0.0, 25.0), Pos2::new(1512.0, 982.0));
        let icon = Rect::from_min_size(Pos2::new(1300.0, 2.0), Vec2::new(22.0, 22.0));
        let p = panel_origin(icon, work, Vec2::new(300.0, 200.0));
        assert_eq!(p.y, 25.0 + 8.0);
        assert!((p.x - (1311.0 - 150.0)).abs() < 0.01, "水平居中对准图标");
    }

    #[test]
    fn 任务栏在左右_面板在图标侧边且不出界() {
        let left_work = Rect::from_min_max(Pos2::new(60.0, 0.0), Pos2::new(1920.0, 1080.0));
        let icon = Rect::from_min_size(Pos2::new(18.0, 1050.0), Vec2::new(24.0, 24.0));
        let p = panel_origin(icon, left_work, Vec2::new(300.0, 200.0));
        assert_eq!(p.x, 60.0 + 8.0);
        assert_eq!(p.y, 1080.0 - 200.0 - 8.0, "贴底角时夹回工作区");
        let right_work = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1860.0, 1080.0));
        let icon = Rect::from_min_size(Pos2::new(1878.0, 500.0), Vec2::new(24.0, 24.0));
        let p = panel_origin(icon, right_work, Vec2::new(300.0, 200.0));
        assert_eq!(p.x, 1860.0 - 300.0 - 8.0);
    }
}
