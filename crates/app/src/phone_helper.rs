//! Windows 的手机屏组件（F-1125）：主程序带着 [`crate::phone_screen::HELPER`] 再启动的一份自己，和 Mac 的组件说一样的话
//! （一行一条 JSON，见 `phone_screen`）。标准输入一断——关了开关、主程序退出或崩溃——就断开手机屏再退出。
//!
//! 试用版还认不出手机连没连进来：开关开着，屏就在。

use std::path::{Path, PathBuf};

use ms_platform_windows::phone_display::{self, DriverState, Phone};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::phone_models::Models;

/// 文字最多放大几级，和界面一致。每级是 Windows 缩放的一档，从 100% 起。
const MAX_ZOOM: u8 = 4;

/// 用户存下来的选择。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    /// 「品牌 型号」
    model: String,
    /// 文字放大几级
    zoom: u8,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            model: "Apple iPhone 17 Pro Max".into(),
            // 手机屏小，先给最大的
            zoom: MAX_ZOOM,
        }
    }
}

impl Saved {
    fn load(file: &Path) -> Self {
        std::fs::read(file)
            .ok()
            .and_then(|json| serde_json::from_slice(&json).ok())
            .unwrap_or_default()
    }

    /// 先写完整再替换，中途断电也不留半个文件。
    fn store(&self, file: &Path) -> std::io::Result<()> {
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let whole = file.with_extension("tmp");
        std::fs::write(&whole, serde_json::to_vec(self)?)?;
        std::fs::rename(whole, file)
    }

    /// 照命令改；别的命令、名单里没有的型号都不理会。
    fn change(&mut self, command: &Value, models: &Models) {
        match command["command"].as_str() {
            Some("setDevice") => {
                if let Some(model) = command["model"].as_str().and_then(|m| models.named(m)) {
                    self.model.clone_from(&model.full);
                }
            }
            Some("setZoom") => {
                if let Some(zoom) = command["value"].as_u64() {
                    self.zoom = u8::try_from(zoom).map_or(MAX_ZOOM, |zoom| zoom.min(MAX_ZOOM));
                }
            }
            _ => {}
        }
    }

    /// 手机屏该用多大（像素）。
    fn size(&self, models: &Models) -> (u32, u32) {
        // 名单里没有这一台了，就按没写大小的算，出来的是默认尺寸
        let unknown = Phone {
            screen: (0, 0),
            points: None,
            native_ratio: false,
        };
        phone_display::size(&models.named(&self.model).map_or(unknown, |m| m.phone))
    }

    fn percent(&self) -> u32 {
        100 + 25 * u32::from(self.zoom.min(MAX_ZOOM))
    }

    /// 报给界面的样子（`phone_screen::Settings`）。
    fn report(&self, models: &Models, driver: DriverState) -> Value {
        json!({
            "device": models.named(&self.model).map_or("", |m| m.title()),
            "zoom": self.zoom,
            "driver": !matches!(driver, DriverState::Missing | DriverState::Foreign),
        })
    }
}

/// 组件要请 Windows 做的事；测试里换成假的。
trait System {
    fn driver(&self) -> DriverState;
    /// 屏接着，摆的地方也对
    fn in_place(&self) -> bool;
    /// 接上手机屏，设成这么大（像素）；已经接着就换大小、摆好
    fn attach(&mut self, size: (u32, u32)) -> Result<(), String>;
    /// 屏上的字放到百分之几
    fn scale(&mut self, percent: u32) -> Result<(), String>;
}

struct Component<S> {
    system: S,
    models: Models,
    saved: Saved,
    file: PathBuf,
    /// 正在装驱动，等用户在 Windows 的窗口里点
    installing: bool,
    /// 屏接上了
    shown: bool,
    problem: Option<String>,
}

impl<S: System> Component<S> {
    fn new(system: S, file: PathBuf) -> Self {
        Self {
            system,
            models: Models::bundled(),
            saved: Saved::load(&file),
            file,
            installing: false,
            shown: false,
            problem: None,
        }
    }

    /// 驱动好了就接上屏。已经接着、摆得也对就不动，除非 `anew`。
    fn show(&mut self, anew: bool) {
        self.problem = None;
        match self.system.driver() {
            DriverState::Ready if !anew && self.shown && self.system.in_place() => {}
            DriverState::Ready => {
                let attached = self.system.attach(self.saved.size(&self.models));
                self.shown = attached.is_ok();
                self.problem = attached.err();
                self.scale();
            }
            state => {
                self.shown = false;
                self.problem = match state {
                    DriverState::Foreign => Some(
                        "这台电脑上已经装了别的虚拟显示器（Virtual Display Driver），先卸掉它，再打开手机屏"
                            .into(),
                    ),
                    // 设备管理器里的「需要重启」
                    DriverState::Stopped(14) => Some("驱动装好了，重启电脑以后就能用".into()),
                    _ => None,
                };
            }
        }
    }

    /// 字的大小没设成，屏照样能用，只记下来。
    fn scale(&mut self) {
        if self.shown
            && let Err(error) = self.system.scale(self.saved.percent())
        {
            tracing::warn!(target: "mouseshare::phone", %error, "手机屏的文字大小没设成");
        }
    }

    /// 隔一会儿看一眼：插拔显示器以后屏可能没了，或者挤到了别的屏边上。上次没接上就不再一直试。
    fn look(&mut self) {
        if !self.installing && self.problem.is_none() {
            self.show(false);
        }
    }

    /// 返回要不要去装驱动。
    fn command(&mut self, command: &Value) -> bool {
        if command["command"] == "installDriver" {
            return !std::mem::replace(&mut self.installing, true);
        }
        let before = self.saved.clone();
        self.saved.change(command, &self.models);
        if self.saved != before
            && let Err(error) = self.saved.store(&self.file)
        {
            tracing::warn!(target: "mouseshare::phone", %error, "手机屏的设置没存上");
        }
        if self.shown {
            if self.saved.size(&self.models) != before.size(&self.models) {
                self.show(true);
            } else if self.saved.zoom != before.zoom {
                self.scale();
            }
        }
        false
    }

    /// 装完了：装上了、用户没同意，或者没装上的原因。
    fn installed(&mut self, result: Result<bool, String>) {
        self.installing = false;
        match result {
            Ok(true) => self.show(true),
            Ok(false) => {}
            Err(reason) => self.problem = Some(reason),
        }
    }

    fn state(&self) -> Value {
        let driver = self.system.driver();
        json!({
            "kind": "state",
            "phase": "waiting",
            "trusted": driver == DriverState::Ready,
            "installing": self.installing,
            "problem": self.problem,
            "screen": if self.shown { "ready" } else { "off" },
            // 还分不出有没有人在用，都算没有，这样两台电脑之间照样能穿屏
            "prepared": true,
            "host": {"name": "UU远程", "state": "running"},
            "settings": self.saved.report(&self.models, driver),
        })
    }
}

#[cfg(target_os = "windows")]
pub use on_windows::{change_driver, run};

#[cfg(target_os = "windows")]
mod on_windows {
    use std::io::{BufRead, Write};
    use std::process::ExitCode;
    use std::sync::mpsc::{self, RecvTimeoutError, Sender};
    use std::time::Duration;

    use super::*;
    use crate::phone_screen::DRIVER;

    /// 隔多久看一眼屏还在不在。
    const LOOK: Duration = Duration::from_secs(3);
    /// 用户在授权框里点了「否」。
    const REFUSED: u8 = 2;

    struct Windows;

    impl System for Windows {
        fn driver(&self) -> DriverState {
            phone_display::state()
        }

        fn in_place(&self) -> bool {
            phone_display::in_place()
        }

        fn attach(&mut self, size: (u32, u32)) -> Result<(), String> {
            let other_on_right = crate::config::load().side == "right";
            let attached = phone_display::attach(size, other_on_right);
            attached.map(drop).map_err(|error| error.to_string())
        }

        fn scale(&mut self, percent: u32) -> Result<(), String> {
            let scaled = phone_display::set_scale(percent);
            scaled.map(drop).map_err(|error| error.to_string())
        }
    }

    enum Event {
        Command(Value),
        Installed(Result<bool, String>),
        End,
    }

    /// 组件本身；带 `--settings` 时只印一次现在的设置，后面跟着命令就先照它改好。
    pub fn run(arguments: &[String]) -> ExitCode {
        let Some(folder) = std::env::var_os("FESILENT_PHONE_DATA").map(PathBuf::from) else {
            return ExitCode::FAILURE;
        };
        keep_log();
        let mut component = Component::new(Windows, folder.join("phone-screen.json"));
        if arguments.first().is_some_and(|first| first == "--settings") {
            if let Some(command) = arguments.get(1).and_then(|c| serde_json::from_str(c).ok()) {
                component.command(&command);
            }
            println!("{}", json!({"settings": component.state()["settings"]}));
            return ExitCode::SUCCESS;
        }
        let (events, inbox) = mpsc::channel();
        read_commands(events.clone());
        let mut said = Value::Null;
        component.show(false);
        loop {
            let state = component.state();
            if state != said {
                // 主程序不在了就写不出去，读命令的线程会说结束
                let _ = writeln!(std::io::stdout(), "{state}");
                said = state;
            }
            match inbox.recv_timeout(LOOK) {
                Ok(Event::Command(command)) => {
                    if component.command(&command) {
                        install(events.clone());
                    }
                }
                Ok(Event::Installed(result)) => component.installed(result),
                Err(RecvTimeoutError::Timeout) => component.look(),
                Ok(Event::End) | Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        match phone_display::detach() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                tracing::warn!(target: "mouseshare::phone", %error, "退出时没能断开手机屏");
                ExitCode::FAILURE
            }
        }
    }

    fn read_commands(events: Sender<Event>) {
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                match serde_json::from_str(&line) {
                    Ok(command) => {
                        let _ = events.send(Event::Command(command));
                    }
                    Err(error) => {
                        tracing::warn!(target: "mouseshare::phone", %error, "看不懂主程序的命令");
                    }
                }
            }
            let _ = events.send(Event::End);
        });
    }

    /// 要等用户点两次，另开一条线程等。
    fn install(events: Sender<Event>) {
        std::thread::spawn(move || {
            let result = match phone_display::run_as_admin(&format!("{DRIVER} install")) {
                Ok(Some(0)) => Ok(true),
                Ok(None) => Ok(false),
                Ok(Some(_)) => {
                    let log = phone_display::install_log().unwrap_or_default();
                    tracing::warn!(target: "mouseshare::phone", log, "手机屏的驱动没装上");
                    let last = log.lines().rfind(|line| !line.is_empty());
                    Err(last.unwrap_or("驱动没装上").to_owned())
                }
                Err(error) => Err(error.to_string()),
            };
            let _ = events.send(Event::Installed(result));
        });
    }

    /// `--phone-display install` 或 `uninstall`。不是管理员就先请 Windows 问用户，再以管理员身份做一遍。
    pub fn change_driver(what: &str) -> ExitCode {
        let absent = matches!(
            phone_display::state(),
            DriverState::Missing | DriverState::Foreign
        );
        keep_log();
        if what == "uninstall" && absent {
            return ExitCode::SUCCESS;
        }
        if !phone_display::is_admin() {
            return match phone_display::run_as_admin(&format!("{DRIVER} {what}")) {
                Ok(Some(0)) => ExitCode::SUCCESS,
                Ok(None) => ExitCode::from(REFUSED),
                other => {
                    let log = phone_display::install_log().unwrap_or_default();
                    tracing::warn!(target: "mouseshare::phone", what, ?other, log, "手机屏的驱动没装卸成");
                    ExitCode::FAILURE
                }
            };
        }
        let done = match what {
            "install" => phone_display::install(),
            "uninstall" => phone_display::uninstall(),
            _ => return ExitCode::FAILURE,
        };
        if done.is_ok() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }
    }

    /// 记到主程序指定的文件里；太大了就从头来。
    fn keep_log() {
        let Some(path) = std::env::var_os("FESILENT_PHONE_LOG").map(PathBuf::from) else {
            return;
        };
        let full = std::fs::metadata(&path).is_ok_and(|file| file.len() > 1 << 20);
        let file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(!full)
            .truncate(full)
            .open(path);
        if let Ok(file) = file {
            let _ = tracing_subscriber::fmt()
                .with_env_filter(crate::logging::filter())
                .with_ansi(false)
                .with_writer(std::sync::Mutex::new(file))
                .try_init();
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    struct Fake {
        driver: DriverState,
        in_place: bool,
        refuse: bool,
        attached: Vec<(u32, u32)>,
        scaled: Vec<u32>,
    }

    impl System for Fake {
        fn driver(&self) -> DriverState {
            self.driver
        }

        fn in_place(&self) -> bool {
            self.in_place
        }

        fn attach(&mut self, size: (u32, u32)) -> Result<(), String> {
            if self.refuse {
                return Err("Windows 不接受".into());
            }
            self.in_place = true;
            self.attached.push(size);
            Ok(())
        }

        fn scale(&mut self, percent: u32) -> Result<(), String> {
            self.scaled.push(percent);
            Ok(())
        }
    }

    fn fake(driver: DriverState) -> Fake {
        Fake {
            driver,
            in_place: false,
            refuse: false,
            attached: Vec::new(),
            scaled: Vec::new(),
        }
    }

    fn component(name: &str, driver: DriverState) -> Component<Fake> {
        let file = format!("fm-phone-helper-{}-{name}.json", std::process::id());
        let file = std::env::temp_dir().join(file);
        let _ = std::fs::remove_file(&file);
        Component::new(fake(driver), file)
    }

    #[test]
    fn 打开就接上_默认是_pro_max_字最大() {
        let mut phone = component("open", DriverState::Ready);
        phone.show(false);
        assert_eq!(phone.system.attached, [(1200, 2112)]);
        assert_eq!(phone.system.scaled, [200]);
        let state = phone.state();
        assert_eq!(state["trusted"], true);
        assert_eq!(state["screen"], "ready");
        assert_eq!(
            state["settings"],
            json!({"device": "iPhone 17 Pro Max", "zoom": 4, "driver": true})
        );
        phone.look();
        assert_eq!(phone.system.attached.len(), 1, "好好的就不动它");
    }

    #[test]
    fn 换型号换字号马上生效_下次打开还记得() {
        let mut phone = component("change", DriverState::Ready);
        phone.show(false);
        phone.command(&json!({"command": "setZoom", "value": 1}));
        assert_eq!(phone.system.scaled, [200, 125]);
        assert_eq!(phone.system.attached.len(), 1, "只换字号，屏不用重接");
        phone.command(&json!({"command": "setDevice", "model": "Apple iPhone Duo 内屏"}));
        assert_eq!(phone.state()["settings"]["device"], "iPhone Duo 内屏");
        assert_eq!(phone.system.attached.len(), 2);
        assert_ne!(phone.system.attached[1], phone.system.attached[0]);
        assert_eq!(phone.system.scaled, [200, 125, 125], "换了大小，字号照旧");
        phone.command(&json!({"command": "setDevice", "model": "没有这一台"}));
        phone.command(&json!({"command": "setZoom", "value": 1}));
        phone.command(&json!({"command": "没听过"}));
        assert_eq!(phone.system.attached.len(), 2, "没改什么就不动屏");
        assert_eq!(phone.system.scaled.len(), 3);
        let again = Component::new(fake(DriverState::Missing), phone.file.clone());
        assert_eq!(again.saved, phone.saved);
        phone.command(&json!({"command": "setZoom", "value": 99}));
        assert_eq!(phone.saved.percent(), 200, "超出范围就用最大的");
        let _ = std::fs::remove_file(&phone.file);
    }

    #[test]
    fn 没装驱动时等用户点_装好了自己接上() {
        let mut phone = component("install", DriverState::Missing);
        phone.show(false);
        assert_eq!(phone.state()["trusted"], false);
        assert_eq!(phone.state()["problem"], Value::Null);
        assert_eq!(phone.state()["settings"]["driver"], false);
        let install = json!({"command": "installDriver"});
        assert!(phone.command(&install));
        assert!(!phone.command(&install), "正在装就不再弹一次");
        assert_eq!(phone.state()["installing"], true);

        phone.installed(Ok(false));
        assert_eq!(phone.state()["installing"], false);
        assert_eq!(phone.state()["problem"], Value::Null, "没同意不算出错");

        assert!(phone.command(&install), "还能再点一次");
        phone.system.driver = DriverState::Ready;
        phone.installed(Ok(true));
        assert_eq!(phone.system.attached.len(), 1);
        assert_eq!(phone.state()["screen"], "ready");
    }

    #[test]
    fn 出了问题说清楚_不一直重试() {
        let mut phone = component("problem", DriverState::Missing);
        assert!(phone.command(&json!({"command": "installDriver"})));
        phone.installed(Err("安装失败：原因".into()));
        assert_eq!(phone.state()["problem"], "安装失败：原因");
        for (driver, word) in [
            (DriverState::Foreign, "卸掉它"),
            (DriverState::Stopped(14), "重启电脑"),
        ] {
            phone.system.driver = driver;
            phone.show(false);
            assert!(phone.problem.as_ref().unwrap().contains(word));
        }
        phone.system.driver = DriverState::Ready;
        phone.system.refuse = true;
        phone.show(false);
        assert_eq!(phone.state()["problem"], "Windows 不接受");
        phone.system.refuse = false;
        phone.look();
        assert!(phone.system.attached.is_empty(), "关掉再打开才重来");
    }

    #[test]
    fn 插拔显示器挤乱了就重新摆() {
        let mut phone = component("moved", DriverState::Ready);
        phone.show(false);
        phone.system.in_place = false;
        phone.look();
        assert_eq!(phone.system.attached.len(), 2);
    }

    #[test]
    fn 关着的时候改设置只存下来() {
        let mut phone = component("closed", DriverState::Ready);
        phone.command(&json!({"command": "setZoom", "value": 2}));
        assert!(phone.system.attached.is_empty() && phone.system.scaled.is_empty());
        assert_eq!(phone.state()["settings"]["zoom"], 2);
        let _ = std::fs::remove_file(&phone.file);
    }
}
