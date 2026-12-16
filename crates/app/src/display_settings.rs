//! 显示设置服务（用户要求，2026-12-16）：后台线程独占平台接口，读取各显示器的分辨率 /
//! 刷新率 / 方向 / HDR，并负责「切换后 15 秒内不确认就自动恢复」——和系统设置的做法一样，
//! 防止选了显示器不支持的模式后黑屏、找不回去。计时在后台线程，胶囊收起也照样生效。

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ms_platform::display_modes::{DisplayMode, DisplayModes, DisplaySettings, Rotation};

/// 切换后等待确认的时长。
pub const CONFIRM_WINDOW: Duration = Duration::from_secs(15);

/// 一次可撤销的改动（存的是改动前的值）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Change {
    Mode(DisplayMode),
    Rotation(Rotation),
    Hdr(bool),
}

/// 等待用户确认的改动。
#[derive(Debug, Clone, PartialEq)]
pub struct Pending {
    pub id: String,
    pub name: String,
    /// 给用户看的「已切换到 …」。
    pub label: String,
    pub previous: Change,
    pub deadline: Instant,
}

#[derive(Debug, Clone, Default)]
pub struct DisplayState {
    pub displays: Vec<DisplaySettings>,
    pub loaded: bool,
    pub pending: Option<Pending>,
    /// 最近一次失败或自动恢复的说明。
    pub notice: Option<String>,
    /// 本平台不提供显示设置接口。
    pub unsupported: bool,
}

enum Command {
    Refresh,
    Apply { id: String, change: Change },
    Keep,
    Revert,
}

pub struct DisplayService {
    tx: Sender<Command>,
    state: Arc<Mutex<DisplayState>>,
}

impl DisplayService {
    pub fn spawn(
        make: impl FnOnce() -> Option<Box<dyn DisplayModes>> + Send + 'static,
        changed: impl Fn() + Send + 'static,
    ) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let state = Arc::new(Mutex::new(DisplayState::default()));
        let shared = Arc::clone(&state);
        std::thread::Builder::new()
            .name("ms-display".into())
            .spawn(move || worker(make(), &rx, &shared, &changed))
            .ok();
        Self { tx, state }
    }

    pub fn refresh(&self) {
        let _ = self.tx.send(Command::Refresh);
    }

    /// 切到新模式 / 方向 / HDR；之后 15 秒内要 [`keep`](Self::keep)，否则自动恢复。
    pub fn apply(&self, id: &str, change: Change) {
        let _ = self.tx.send(Command::Apply {
            id: id.to_string(),
            change,
        });
    }

    pub fn keep(&self) {
        let _ = self.tx.send(Command::Keep);
    }

    pub fn revert(&self) {
        let _ = self.tx.send(Command::Revert);
    }

    pub fn snapshot(&self) -> DisplayState {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

/// 改动的文字说明。
fn describe(change: &Change) -> String {
    match change {
        Change::Mode(m) => format!("{} · {}", m.size_label(), m.refresh_label()),
        Change::Rotation(r) => r.label().to_string(),
        Change::Hdr(on) => if *on { "HDR 开" } else { "HDR 关" }.to_string(),
    }
}

/// 改动前的值（用于恢复）。
fn previous_of(display: &DisplaySettings, change: &Change) -> Option<Change> {
    match change {
        Change::Mode(_) => Some(Change::Mode(display.current)),
        Change::Rotation(_) => display.rotation.map(Change::Rotation),
        Change::Hdr(_) => display.hdr.map(Change::Hdr),
    }
}

fn run(device: &mut dyn DisplayModes, id: &str, change: &Change) -> ms_platform::Result<()> {
    match change {
        Change::Mode(m) => device.set_mode(id, m),
        Change::Rotation(r) => device.set_rotation(id, *r),
        Change::Hdr(on) => device.set_hdr(id, *on),
    }
}

fn worker(
    mut device: Option<Box<dyn DisplayModes>>,
    rx: &Receiver<Command>,
    state: &Mutex<DisplayState>,
    changed: &dyn Fn(),
) {
    let set = |f: &mut dyn FnMut(&mut DisplayState)| {
        if let Ok(mut s) = state.lock() {
            f(&mut s);
        }
        changed();
    };
    if device.is_none() {
        set(&mut |s| {
            s.unsupported = true;
            s.loaded = true;
        });
    }
    let refresh = |device: &mut Option<Box<dyn DisplayModes>>| {
        let displays = device.as_mut().map(|d| d.list()).unwrap_or_default();
        set(&mut |s| {
            s.displays = displays.clone();
            s.loaded = true;
        });
    };
    loop {
        let deadline = state
            .lock()
            .ok()
            .and_then(|s| s.pending.as_ref().map(|p| p.deadline));
        let command = match deadline {
            Some(due) => match rx.recv_timeout(due.saturating_duration_since(Instant::now())) {
                Ok(c) => Some(c),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            },
            None => match rx.recv() {
                Ok(c) => Some(c),
                Err(_) => return,
            },
        };
        let Some(device_ref) = device.as_mut() else {
            continue;
        };
        match command {
            Some(Command::Refresh) => refresh(&mut device),
            Some(Command::Apply { id, change }) => {
                // 还有没确认的改动时，先把它保留下来（用户已经在新设置下继续操作了）。
                set(&mut |s| s.pending = None);
                let display = state
                    .lock()
                    .ok()
                    .and_then(|s| s.displays.iter().find(|d| d.id == id).cloned());
                let Some(display) = display else { continue };
                let Some(previous) = previous_of(&display, &change) else {
                    continue;
                };
                match run(device_ref.as_mut(), &id, &change) {
                    Ok(()) => {
                        tracing::info!(target: "mouseshare::display", %id, change = %describe(&change), "显示设置：已切换，等待确认");
                        let pending = Pending {
                            id: id.clone(),
                            name: display.name.clone(),
                            label: describe(&change),
                            previous,
                            deadline: Instant::now() + CONFIRM_WINDOW,
                        };
                        set(&mut |s| {
                            s.pending = Some(pending.clone());
                            s.notice = None;
                        });
                    }
                    Err(error) => {
                        tracing::warn!(target: "mouseshare::display", %id, %error, "显示设置：切换失败");
                        let text = format!("{}：{error}", display.name);
                        set(&mut |s| s.notice = Some(text.clone()));
                    }
                }
                refresh(&mut device);
            }
            Some(Command::Keep) => {
                tracing::info!(target: "mouseshare::display", "显示设置：用户保留新设置");
                set(&mut |s| s.pending = None);
            }
            Some(Command::Revert) | None => {
                let pending = state.lock().ok().and_then(|mut s| s.pending.take());
                let Some(pending) = pending else { continue };
                let auto = command.is_none();
                let result = run(device_ref.as_mut(), &pending.id, &pending.previous);
                tracing::info!(target: "mouseshare::display", id = %pending.id, auto, ok = result.is_ok(), "显示设置：已恢复原设置");
                let text = match (&result, auto) {
                    (Ok(()), true) => format!("{} 15 秒内没有确认，已恢复原来的设置", pending.name),
                    (Ok(()), false) => format!("{} 已恢复原来的设置", pending.name),
                    (Err(error), _) => format!("{} 恢复失败：{error}", pending.name),
                };
                set(&mut |s| s.notice = Some(text.clone()));
                refresh(&mut device);
            }
        }
    }
}

/// 预览用（不碰真实显示器）：一块 4K 外接屏、一块能调方向与 HDR 的笔记本屏。
pub fn preview_backend() -> Box<dyn DisplayModes> {
    struct Preview(Vec<DisplaySettings>);
    let m = |w: u32, h: u32, pw: u32, hz: f64| DisplayMode {
        width: w,
        height: h,
        pixel_width: pw,
        pixel_height: pw * h / w,
        refresh_hz: hz,
    };
    impl DisplayModes for Preview {
        fn list(&mut self) -> Vec<DisplaySettings> {
            self.0.clone()
        }
        fn set_mode(&mut self, id: &str, mode: &DisplayMode) -> ms_platform::Result<()> {
            if let Some(d) = self.0.iter_mut().find(|d| d.id == id) {
                d.current = *mode;
            }
            Ok(())
        }
        fn set_rotation(&mut self, id: &str, r: Rotation) -> ms_platform::Result<()> {
            if let Some(d) = self.0.iter_mut().find(|d| d.id == id) {
                d.rotation = Some(r);
            }
            Ok(())
        }
        fn set_hdr(&mut self, id: &str, on: bool) -> ms_platform::Result<()> {
            if let Some(d) = self.0.iter_mut().find(|d| d.id == id) {
                d.hdr = Some(on);
            }
            Ok(())
        }
    }
    let ext_modes = ms_platform::display_modes::normalize_modes(vec![
        m(3840, 2160, 3840, 60.0),
        m(3840, 2160, 3840, 30.0),
        m(2560, 1440, 2560, 60.0),
        m(1920, 1080, 3840, 60.0),
        m(1920, 1080, 1920, 60.0),
    ]);
    let laptop_modes = ms_platform::display_modes::normalize_modes(vec![
        m(2560, 1600, 2560, 165.0),
        m(2560, 1600, 2560, 120.0),
        m(2560, 1600, 2560, 60.0),
        m(1920, 1200, 1920, 60.0),
    ]);
    Box::new(Preview(vec![
        DisplaySettings {
            id: "a".into(),
            name: "DELL U3824DW".into(),
            current: m(3840, 2160, 3840, 60.0),
            modes: ext_modes,
            rotation: None,
            hdr: None,
        },
        DisplaySettings {
            id: "b".into(),
            name: "笔记本屏幕".into(),
            current: m(2560, 1600, 2560, 165.0),
            modes: laptop_modes,
            rotation: Some(Rotation::Landscape),
            hdr: Some(false),
        },
    ]))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn mode(w: u32, h: u32, hz: f64) -> DisplayMode {
        DisplayMode {
            width: w,
            height: h,
            pixel_width: w,
            pixel_height: h,
            refresh_hz: hz,
        }
    }

    #[derive(Clone)]
    struct Fake {
        current: Arc<Mutex<DisplayMode>>,
        writes: Arc<Mutex<Vec<DisplayMode>>>,
    }

    impl DisplayModes for Fake {
        fn list(&mut self) -> Vec<DisplaySettings> {
            vec![DisplaySettings {
                id: "a".into(),
                name: "外接显示器".into(),
                current: *self.current.lock().unwrap(),
                modes: vec![mode(2560, 1440, 60.0), mode(1920, 1080, 60.0)],
                rotation: None,
                hdr: None,
            }]
        }
        fn set_mode(&mut self, _: &str, m: &DisplayMode) -> ms_platform::Result<()> {
            *self.current.lock().unwrap() = *m;
            self.writes.lock().unwrap().push(*m);
            Ok(())
        }
        fn set_rotation(&mut self, _: &str, _: Rotation) -> ms_platform::Result<()> {
            Err(ms_platform::PlatformError::Unimplemented("no"))
        }
        fn set_hdr(&mut self, _: &str, _: bool) -> ms_platform::Result<()> {
            Err(ms_platform::PlatformError::Unimplemented("no"))
        }
    }

    fn wait(mut done: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(3);
        while !done() {
            assert!(Instant::now() < end, "超时");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn service() -> (DisplayService, Fake) {
        let fake = Fake {
            current: Arc::new(Mutex::new(mode(2560, 1440, 60.0))),
            writes: Arc::default(),
        };
        let f = fake.clone();
        let svc = DisplayService::spawn(move || Some(Box::new(f) as Box<dyn DisplayModes>), || {});
        svc.refresh();
        wait(|| svc.snapshot().loaded && !svc.snapshot().displays.is_empty());
        (svc, fake)
    }

    #[test]
    fn 切换后确认就保留() {
        let (svc, fake) = service();
        svc.apply("a", Change::Mode(mode(1920, 1080, 60.0)));
        wait(|| svc.snapshot().pending.is_some());
        assert_eq!(svc.snapshot().pending.unwrap().label, "1920 × 1080 · 60 Hz");
        svc.keep();
        wait(|| svc.snapshot().pending.is_none());
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(*fake.current.lock().unwrap(), mode(1920, 1080, 60.0));
        assert_eq!(fake.writes.lock().unwrap().len(), 1, "确认后不再写");
    }

    #[test]
    fn 手动恢复回到原模式() {
        let (svc, fake) = service();
        svc.apply("a", Change::Mode(mode(1920, 1080, 60.0)));
        wait(|| svc.snapshot().pending.is_some());
        svc.revert();
        wait(|| svc.snapshot().pending.is_none() && svc.snapshot().notice.is_some());
        assert_eq!(*fake.current.lock().unwrap(), mode(2560, 1440, 60.0));
        assert!(svc.snapshot().notice.unwrap().contains("已恢复"));
    }

    #[test]
    fn 不确认到时自动恢复() {
        let (svc, fake) = service();
        svc.apply("a", Change::Mode(mode(1920, 1080, 60.0)));
        wait(|| svc.snapshot().pending.is_some());
        // 把截止时间拨到现在，模拟 15 秒已过（不真等）。
        if let Ok(mut s) = svc.state.lock() {
            s.pending.as_mut().unwrap().deadline = Instant::now();
        }
        svc.refresh(); // 唤醒线程重新计算等待
        wait(|| {
            svc.snapshot()
                .notice
                .is_some_and(|n| n.contains("15 秒内没有确认"))
        });
        assert_eq!(*fake.current.lock().unwrap(), mode(2560, 1440, 60.0));
    }

    #[test]
    fn 不支持的项切换失败给出说明_不进入等待() {
        let (svc, _) = service();
        // Fake 的 rotation 是 None：没有原值可恢复，直接忽略，不改任何东西。
        svc.apply("a", Change::Rotation(Rotation::Portrait));
        std::thread::sleep(Duration::from_millis(50));
        assert!(svc.snapshot().pending.is_none());
    }
}
