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
                    is_external: true,
                    contrast: Some(72),
                    volume: Some(45),
                    input_source: Some(0x1B),
                },
                ms_platform::brightness::DisplayBrightness {
                    id: "b".into(),
                    name: "笔记本屏幕".into(),
                    percent: Some(80),
                    estimated: false,
                    unsupported: None,
                    is_external: false,
                    contrast: None,
                    volume: None,
                    input_source: None,
                },
                ms_platform::brightness::DisplayBrightness {
                    id: "c".into(),
                    name: "外接显示器".into(),
                    percent: None,
                    estimated: false,
                    unsupported: Some("显示器没有响应 DDC/CI（可能未在显示器菜单里开启）".into()),
                    is_external: true,
                    contrast: None,
                    volume: None,
                    input_source: None,
                },
            ]
        }
        fn set(&mut self, _: &str, _: u8) -> ms_platform::Result<()> {
            Ok(())
        }
        fn set_contrast(&mut self, _: &str, _: u8) -> ms_platform::Result<()> {
            Ok(())
        }
        fn set_volume(&mut self, _: &str, _: u8) -> ms_platform::Result<()> {
            Ok(())
        }
        fn set_input_source(&mut self, _: &str, _: u16) -> ms_platform::Result<()> {
            Ok(())
        }
    }
    Box::new(Preview)
}

/// 预览用外设电量（不碰硬件）：覆盖正常、低电量、电压估算、有线、上次读数几种情况。
pub fn preview_batteries() -> Box<dyn ms_platform::battery::Batteries> {
    struct Preview;
    impl ms_platform::battery::Batteries for Preview {
        fn read(&mut self) -> Vec<ms_platform::battery::Peripheral> {
            let p = |name: &str, percent: Option<u8>, estimated, wired, stale| {
                ms_platform::battery::Peripheral {
                    id: name.into(),
                    name: name.into(),
                    percent,
                    estimated,
                    wired,
                    stale,
                }
            };
            vec![
                p("AirPods Pro", Some(64), false, false, false),
                p("G316", None, false, true, false),
                p("MX Keys Keyboard", Some(15), false, false, false),
                p("MX Master 3S Mouse", Some(82), true, false, false),
                p("Xbox Wireless Controller", Some(40), false, false, true),
            ]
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
    /// 外设电量（F-1068 二期）；刷新期间保留上次读数。
    pub peripherals: Vec<ms_platform::battery::Peripheral>,
    /// 正在读取外设电量。
    pub batteries_loading: bool,
    /// 已至少读过一次外设电量。
    pub batteries_read: bool,
    #[cfg(windows)]
    pub local_read: Option<Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum VcpProp {
    Brightness,
    Contrast,
    Volume,
}

enum Command {
    Refresh,
    Drag {
        id: String,
        prop: VcpProp,
        percent: u8,
    },
    Release {
        id: String,
        prop: VcpProp,
        percent: u8,
    },
    SetInputSource {
        id: String,
        code: u16,
    },
}

/// 后台亮度服务：独占平台亮度接口，界面只发命令、读快照，不等硬件。
pub struct BrightnessService {
    tx: std::sync::mpsc::Sender<Command>,
    /// 外设电量线程（读取慢，与亮度分开，不挡拖动）。
    battery_tx: std::sync::mpsc::Sender<()>,
    state: std::sync::Arc<std::sync::Mutex<PanelState>>,
}

impl BrightnessService {
    /// 启动后台线程。`make` / `make_batteries` 在各自线程内创建平台接口（None = 平台不支持）；
    /// `changed` 在状态变化后调用（请求重画）。
    pub fn spawn(
        make: impl FnOnce() -> Option<Box<dyn ms_platform::brightness::Brightness>> + Send + 'static,
        make_batteries: impl FnOnce() -> Option<Box<dyn ms_platform::battery::Batteries>>
        + Send
        + 'static,
        changed: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<Command>();
        let (battery_tx, battery_rx) = std::sync::mpsc::channel::<()>();
        let state = std::sync::Arc::new(std::sync::Mutex::new(PanelState::default()));
        let changed = std::sync::Arc::new(changed);
        let shared = std::sync::Arc::clone(&state);
        let notify = std::sync::Arc::clone(&changed);
        std::thread::Builder::new()
            .name("ms-brightness".into())
            .spawn(move || worker(make(), &rx, &shared, &*notify))
            .ok();
        let shared = std::sync::Arc::clone(&state);
        std::thread::Builder::new()
            .name("ms-battery".into())
            .spawn(move || battery_worker(make_batteries(), &battery_rx, &shared, &*changed))
            .ok();
        Self {
            tx,
            battery_tx,
            state,
        }
    }

    /// 重新读亮度与外设电量。
    pub fn refresh(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.loading = true;
            state.batteries_loading = true;
        }
        let _ = self.tx.send(Command::Refresh);
        let _ = self.battery_tx.send(());
    }
    #[cfg(windows)]
    pub fn refresh_batteries(&self, force: bool) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if state.batteries_loading
            || (!force
                && state
                    .local_read
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(60)))
        {
            return;
        }
        state.batteries_loading = self.battery_tx.send(()).is_ok();
    }
    /// 拖动中：节流写入亮度。
    pub fn drag(&self, id: &str, percent: u8) {
        let _ = self.tx.send(Command::Drag {
            id: id.to_string(),
            prop: VcpProp::Brightness,
            percent,
        });
    }

    /// 松手：立即写最终亮度值。
    pub fn release(&self, id: &str, percent: u8) {
        let _ = self.tx.send(Command::Release {
            id: id.to_string(),
            prop: VcpProp::Brightness,
            percent,
        });
    }

    /// 拖动中：节流写入外接显示器对比度（VCP 0x12）。
    pub fn drag_contrast(&self, id: &str, percent: u8) {
        let pct = percent.min(100);
        if let Ok(mut s) = self.state.lock()
            && let Some(d) = s.displays.iter_mut().find(|d| d.id == id)
        {
            d.contrast = Some(pct);
        }
        let _ = self.tx.send(Command::Drag {
            id: id.to_string(),
            prop: VcpProp::Contrast,
            percent: pct,
        });
    }

    /// 设置外接显示器对比度最终值（0..=100，VCP 0x12）。
    pub fn set_contrast(&self, id: &str, percent: u8) {
        let pct = percent.min(100);
        if let Ok(mut s) = self.state.lock()
            && let Some(d) = s.displays.iter_mut().find(|d| d.id == id)
        {
            d.contrast = Some(pct);
        }
        let _ = self.tx.send(Command::Release {
            id: id.to_string(),
            prop: VcpProp::Contrast,
            percent: pct,
        });
    }

    /// 拖动中：节流写入外接显示器音量（VCP 0x62）。
    pub fn drag_volume(&self, id: &str, percent: u8) {
        let pct = percent.min(100);
        if let Ok(mut s) = self.state.lock()
            && let Some(d) = s.displays.iter_mut().find(|d| d.id == id)
        {
            d.volume = Some(pct);
        }
        let _ = self.tx.send(Command::Drag {
            id: id.to_string(),
            prop: VcpProp::Volume,
            percent: pct,
        });
    }

    /// 设置外接显示器音量最终值（0..=100，VCP 0x62）。
    pub fn set_volume(&self, id: &str, percent: u8) {
        let pct = percent.min(100);
        if let Ok(mut s) = self.state.lock()
            && let Some(d) = s.displays.iter_mut().find(|d| d.id == id)
        {
            d.volume = Some(pct);
        }
        let _ = self.tx.send(Command::Release {
            id: id.to_string(),
            prop: VcpProp::Volume,
            percent: pct,
        });
    }

    /// 切换外接显示器输入信号源（VCP 0x60）。
    pub fn set_input_source(&self, id: &str, code: u16) {
        if let Ok(mut s) = self.state.lock()
            && let Some(d) = s.displays.iter_mut().find(|d| d.id == id)
        {
            d.input_source = Some(code);
        }
        let _ = self.tx.send(Command::SetInputSource {
            id: id.to_string(),
            code,
        });
    }

    pub fn snapshot(&self) -> PanelState {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

/// 切换本机「保持亮屏防休眠」状态；返回当前实际生效状态。
pub fn set_keep_awake(enabled: bool) -> bool {
    #[cfg(target_os = "macos")]
    {
        ms_platform_macos::power_monitor::set_keep_awake(enabled)
    }
    #[cfg(target_os = "windows")]
    {
        ms_platform_windows::system_info::set_keep_awake(enabled)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = enabled;
        false
    }
}

/// 立即令本机显示器进入息屏省电态（不影响后台互控连接）。
pub fn sleep_display() {
    #[cfg(target_os = "macos")]
    {
        ms_platform_macos::power_monitor::sleep_display();
    }
    #[cfg(target_os = "windows")]
    {
        ms_platform_windows::system_info::sleep_display();
    }
}

/// 外设电量线程：每次刷新读一遍（连续多次刷新只读一次）。
fn battery_worker(
    mut device: Option<Box<dyn ms_platform::battery::Batteries>>,
    rx: &std::sync::mpsc::Receiver<()>,
    state: &std::sync::Mutex<PanelState>,
    changed: &dyn Fn(),
) {
    if device.is_none() {
        tracing::info!(target: "mouseshare::ui", "电量：本平台未提供外设电量接口");
    }
    while rx.recv().is_ok() {
        while rx.try_recv().is_ok() {}
        let started = Instant::now();
        let peripherals = device.as_mut().map(|d| d.read()).unwrap_or_default();
        tracing::info!(
            target: "mouseshare::ui",
            count = peripherals.len(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "电量：已刷新"
        );
        if let Ok(mut s) = state.lock() {
            crate::battery::update_local_peripherals(&peripherals);
            s.peripherals = peripherals;
            s.batteries_loading = false;
            s.batteries_read = true;
            #[cfg(windows)]
            {
                s.local_read = Some(Instant::now());
            }
        }
        changed();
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
    let mut throttles: HashMap<(String, VcpProp), Throttle> = HashMap::new();
    let mut pending: HashMap<(String, VcpProp), u8> = HashMap::new();
    let update = |id: &str, prop: VcpProp, percent: u8| {
        if let Ok(mut s) = state.lock()
            && let Some(d) = s.displays.iter_mut().find(|d| d.id == id)
        {
            match prop {
                VcpProp::Brightness => {
                    d.percent = Some(percent);
                    d.estimated = false;
                }
                VcpProp::Contrast => d.contrast = Some(percent),
                VcpProp::Volume => d.volume = Some(percent),
            }
        }
    };
    let apply_vcp =
        |d: &mut dyn ms_platform::brightness::Brightness, id: &str, prop: VcpProp, value: u8| {
            match prop {
                VcpProp::Brightness => d.set(id, value),
                VcpProp::Contrast => d.set_contrast(id, value),
                VcpProp::Volume => d.set_volume(id, value),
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
            Some(Command::Drag { id, prop, percent }) => {
                pending.insert((id, prop), percent);
            }
            Some(Command::Release { id, prop, percent }) => {
                let key = (id.clone(), prop);
                pending.remove(&key);
                let value = throttles.entry(key).or_default().release(percent);
                if let Some(d) = device.as_mut() {
                    match apply_vcp(&mut **d, &id, prop, value) {
                        Ok(()) => {
                            tracing::info!(target: "mouseshare::ui", %id, ?prop, percent = value, "显示器参数：已设置");
                            update(&id, prop, value);
                        }
                        Err(error) => {
                            tracing::warn!(target: "mouseshare::ui", %id, ?prop, %error, "显示器参数：设置失败");
                        }
                    }
                }
                changed();
                continue;
            }
            Some(Command::SetInputSource { id, code }) => {
                if let Some(d) = device.as_mut() {
                    match d.set_input_source(&id, code) {
                        Ok(()) => {
                            tracing::info!(target: "mouseshare::ui", %id, code, "显示器信号源：已切换");
                        }
                        Err(error) => {
                            tracing::warn!(target: "mouseshare::ui", %id, %error, "显示器信号源：切换失败");
                        }
                    }
                }
                changed();
                continue;
            }
            None => {}
        }
        // 写出被节流挡下的拖动值（每块显示器每项参数只写最新一个）。
        let now = Instant::now();
        let keys: Vec<(String, VcpProp)> = pending.keys().cloned().collect();
        for key in keys {
            let Some(&percent) = pending.get(&key) else {
                continue;
            };
            if let Some(value) = throttles
                .entry(key.clone())
                .or_default()
                .offer(now, percent)
            {
                pending.remove(&key);
                if let Some(d) = device.as_mut() {
                    match apply_vcp(&mut **d, &key.0, key.1, value) {
                        Ok(()) => update(&key.0, key.1, value),
                        Err(error) => {
                            tracing::warn!(target: "mouseshare::ui", id = %key.0, prop = ?key.1, %error, "显示器参数：拖动中设置失败");
                        }
                    }
                }
            } else if throttles
                .get(&key)
                .is_some_and(|t| t.last_value == Some(percent))
            {
                pending.remove(&key);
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
                is_external: true,
                contrast: Some(50),
                volume: Some(40),
                input_source: Some(0x11),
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
        let service = BrightnessService::spawn(move || Some(Box::new(fake)), || None, || {});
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

    struct FakeBatteries(Arc<Mutex<u32>>);

    impl ms_platform::battery::Batteries for FakeBatteries {
        fn read(&mut self) -> Vec<ms_platform::battery::Peripheral> {
            *self.0.lock().unwrap() += 1;
            vec![ms_platform::battery::Peripheral {
                id: "m".into(),
                name: "MX Master 3S".into(),
                percent: Some(82),
                estimated: false,
                wired: false,
                stale: false,
            }]
        }
    }

    #[cfg(windows)]
    #[test]
    fn battery_refresh_is_on_demand_and_independent_of_display_reads() {
        let reads = Arc::new(Mutex::new(0));
        let counter = reads.clone();
        let service = BrightnessService::spawn(
            || Some(Box::new(Fake::default())),
            move || Some(Box::new(FakeBatteries(counter))),
            || {},
        );
        service.refresh_batteries(false);
        wait(|| service.snapshot().local_read.is_some());
        service.refresh_batteries(false);
        assert!(!service.snapshot().batteries_loading);
        assert_eq!(*reads.lock().unwrap(), 1);
        service.refresh_batteries(true);
        wait(|| *reads.lock().unwrap() == 2);
        assert!(service.snapshot().displays.is_empty());
    }
    #[test]
    fn 刷新同时读外设电量_不阻塞亮度() {
        let reads = Arc::new(Mutex::new(0));
        let counter = reads.clone();
        let service = BrightnessService::spawn(
            || Some(Box::new(Fake::default())),
            move || Some(Box::new(FakeBatteries(counter))),
            || {},
        );
        service.refresh();
        wait(|| !service.snapshot().peripherals.is_empty());
        let state = service.snapshot();
        assert_eq!(state.peripherals[0].name, "MX Master 3S");
        assert!(!state.batteries_loading);
        service.refresh();
        wait(|| *reads.lock().unwrap() == 2);
    }

    #[test]
    fn 平台不支持时列表为空且不崩() {
        let service = BrightnessService::spawn(|| None, || None, || {});
        service.refresh();
        wait(|| !service.snapshot().loading && !service.snapshot().batteries_loading);
        assert!(service.snapshot().displays.is_empty());
        assert!(service.snapshot().peripherals.is_empty());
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
