//! 手机屏组件的启动、停止与状态（F-1095、F-1125）。
//!
//! Mac 上组件是包里的 `Contents/Helpers/PhoneScreen.app`，源码在 `helpers/phone-screen`。它由本进程直接启动：
//! 这样 macOS 把它的辅助功能权限算在本软件头上，不用再授权一次；换成 `open` 启动，它就成了另一个要单独授权的 App。
//! Windows 上组件是带着 [`HELPER`] 再启动的一份自己（`phone_helper`）。
//!
//! 来往都是一行一条 JSON：它往标准输出写状态，本进程往它的标准输入写命令（格式见
//! `helpers/phone-screen/Core/BridgeMessages.swift`，改字段两边一起改）。标准输入一断——关了开关、本进程退出或崩溃——
//! 它就把窗口放回原处、撤掉屏再退出。所以本进程退出时不用等它。
//!
//! 组件的一切都由一条后台线程管：界面只发消息、读快照，不会被组件卡住。

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::json;

/// Windows：带着它启动的本程序就是组件，不开窗口。
#[cfg(target_os = "windows")]
pub const HELPER: &str = "--phone-screen-helper";
/// Windows：带着它和 `install`、`uninstall` 启动，就只装卸手机屏的驱动。
pub const DRIVER: &str = "--phone-display";
/// 虚拟屏和界面用到的系统接口从 macOS 14 起才有。
#[cfg(target_os = "macos")]
const MIN_OS: u32 = 14;
/// 组件让位给别的 App 时的退出码（HelperDelegate.yieldCode）：马上再启动一份等着，不算出错。
const YIELD_CODE: i32 = 10;
/// 这段时间内退出太多次就不再重启。
const RESTART_WINDOW: Duration = Duration::from_secs(120);

/// 等多久的规矩；测试里换成极短或极长的，结果就不看运气。
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// 第 1、2、3 次意外退出后各等多久再启动；第 4 次就不再试
    restart: [Duration; 3],
    /// 让组件退出后最多等这么久：它自己最多收尾 15 秒，还不走就结束它（窗口由下一次启动放回）
    quit: Duration,
    /// `--settings` 最多等这么久，平时约 25 毫秒
    answer: Duration,
    /// 按了「强制关闭」「打开 UU远程」最多等这么久；还没办成就把按钮还回来，好再按一次
    patience: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            restart: [2, 5, 10].map(Duration::from_secs),
            quit: Duration::from_secs(20),
            answer: Duration::from_secs(5),
            patience: Duration::from_secs(15),
        }
    }
}

/// 组件此刻的状态，界面照着写一行字。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Phase {
    /// 开关关着
    #[default]
    Off,
    /// 系统版本太旧
    Unsupported,
    Starting,
    /// Mac：本软件还没有辅助功能权限；Windows：还没装驱动
    NeedsPermission,
    /// Windows：正在装驱动，等用户在系统的窗口里点
    Installing,
    /// 正在关掉不能一起运行的 App（名字）
    Clearing(String),
    /// 它关不掉
    Conflict(String),
    /// 等手机连入
    Waiting,
    Connected,
    /// 刚断开，短时间内重新连入屏还在
    Reconnecting,
    /// 起不来，附给人看的原因
    Failed(String),
}

/// 「手机屏」页上的设置，每一项的意思见 `helpers/phone-screen/Core/PhoneSettings.swift`。
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// 型号，如「iPhone 17 Pro Max」
    pub device: String,
    /// 文字放大几级
    pub zoom: u8,
    pub resolution: Option<Resolution>,
    pub gestures: bool,
    pub screenshot: bool,
    /// 截图要的录屏权限给了没有；开着截图时才准
    pub recording_allowed: bool,
    /// 给远控的工具栏留位置；有的机型用不着，就没有这一项
    pub toolbar_room: Option<bool>,
    pub dock_off: bool,
    /// Windows：装着手机屏的驱动，能卸掉
    pub driver: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Resolution {
    /// 现在用的宽度（点）
    pub width: u32,
    /// 能选的各档（宽，高），从默认的排到装得最多的
    pub stops: Vec<(u32, u32)>,
    /// 和手机屏幕一样清晰的那一档
    #[serde(default)]
    pub sharpest: Option<u32>,
}

/// 能开关的几项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toggle {
    Gestures,
    Screenshot,
    ToolbarRoom,
    DockOff,
}

impl Toggle {
    /// 命令里的名字，和组件的 `Command.Option` 一致。
    fn name(self) -> &'static str {
        match self {
            Self::Gestures => "gestures",
            Self::Screenshot => "screenshot",
            Self::ToolbarRoom => "toolbarRoom",
            Self::DockOff => "dockOff",
        }
    }
}

/// 手机靠哪家远控连进来，它此刻在不在。
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
pub struct Host {
    pub name: String,
    pub state: HostState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HostState {
    #[default]
    Running,
    /// 装了，没打开
    Closed,
    /// 一家都没装
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Snapshot {
    /// 在 Windows 上：说法和能调的都不一样
    pub windows: bool,
    pub phase: Phase,
    /// 还没问到就是 `None`；关掉以后留着最后的样子
    pub settings: Option<Settings>,
    pub host: Host,
    /// 上次手机连进来的时间（Unix 秒）
    pub last_connected: Option<u64>,
    /// 手机从哪家远控连进来的
    pub remote: Option<String>,
    /// 正在建屏，或正在把画面从主屏带过去：用户等着就好
    pub entering: bool,
    /// 手机此刻看的就是手机屏
    pub watching: bool,
    /// 这次连接看不到手机屏，要重新连一次
    pub unseen: bool,
    /// 手机连着，或手机屏还没撤掉：这段时间 Mac 不向外穿屏
    pub occupied: bool,
    /// 按了「强制关闭」「打开 UU远程」「卸载」，正在办
    pub asked: bool,
}

impl Snapshot {
    pub fn new() -> Self {
        Self {
            windows: cfg!(target_os = "windows"),
            ..Self::default()
        }
    }
}

/// 组件在哪、文件放哪。
#[derive(Debug, Clone)]
pub struct Spec {
    /// 组件的可执行文件；`None` 表示不在 App 包里运行（开发时直接跑二进制）
    pub helper: Option<PathBuf>,
    /// 每次都带着的参数
    pub args: &'static [&'static str],
    pub data: PathBuf,
    pub log: PathBuf,
    /// 系统够不够新
    pub supported: bool,
    pub timing: Timing,
}

impl Spec {
    /// 按本进程所在的 App 包和日志目录定。
    pub fn current(log_dir: Option<PathBuf>) -> Option<Self> {
        let exe = std::env::current_exe().ok();
        #[cfg(target_os = "windows")]
        let (helper, args): (_, &[&str]) = (exe, &[HELPER]);
        #[cfg(not(target_os = "windows"))]
        let (helper, args): (_, &[&str]) = (exe.and_then(|exe| helper_in_bundle(&exe)), &[]);
        Some(Self {
            helper,
            args,
            data: crate::config::config_path()?.parent()?.join("phone-screen"),
            log: log_dir
                .or_else(crate::logging::default_log_dir)?
                .join("phone-screen.log"),
            supported: supported(),
            timing: Timing::default(),
        })
    }

    fn command(&self, helper: &Path) -> Command {
        let mut command = self.bare_command(helper);
        command.args(self.args);
        command
    }

    /// 不带 `args`：不是让它当组件，而是去装卸驱动。
    fn bare_command(&self, helper: &Path) -> Command {
        let mut command = Command::new(helper);
        command
            .env("FESILENT_PHONE_DATA", &self.data)
            .env("FESILENT_PHONE_LOG", &self.log);
        command
    }
}

/// 开关关着、组件也没在运行时叫一声：组件崩溃、断电，来不及收尾，那块屏就会留在 Windows 上，替它断开。
/// Mac 上屏跟着组件走，不会留下。
pub fn clear_leftover() {
    #[cfg(target_os = "windows")]
    if let Err(error) = ms_platform_windows::phone_display::detach() {
        tracing::warn!(target: "mouseshare::phone", %error, "上次留下的手机屏没能断开");
    }
}

/// 这台电脑的系统够不够新。Windows 上不看版本：驱动装不装得上，装了才知道。
pub fn supported() -> bool {
    #[cfg(target_os = "macos")]
    return ms_platform_macos::os_major_version() >= MIN_OS;
    #[cfg(not(target_os = "macos"))]
    true
}

/// `…/Contents/MacOS/fesilent-mouse` 旁边的组件。
#[cfg(not(target_os = "windows"))]
fn helper_in_bundle(exe: &Path) -> Option<PathBuf> {
    let helper = exe
        .parent()?
        .parent()?
        .join("Helpers/PhoneScreen.app/Contents/MacOS/fesilent-phone-screen");
    helper.is_file().then_some(helper)
}

enum Event {
    Enable(bool),
    /// 给组件的一条命令；它没在运行就没人收，不攒着
    Tell(serde_json::Value),
    /// 请组件去办一件要等几秒的事：办成之前，按钮写着正在办
    Ask(serde_json::Value),
    /// 改一项设置；它没在运行也要存下来
    Change(serde_json::Value),
    /// 卸掉 Windows 的驱动
    RemoveDriver,
    /// 卸完了（或没卸成），附现在的设置
    DriverRemoved(Option<SettingsLine>),
    /// 第几份组件说的一行
    Line(u64, String),
    Peeked(SettingsLine),
    /// 第几份组件的输出断了，也就是它退出了
    Closed(u64),
    Shutdown,
}

pub struct PhoneScreen {
    events: Sender<Event>,
    snapshot: Arc<Mutex<Snapshot>>,
    spec: Spec,
    /// 已经去问过现在的设置
    asked: AtomicBool,
}

impl PhoneScreen {
    /// `notify` 在状态变化后带着新状态调用（后台线程上）。
    pub fn new(spec: Spec, notify: impl Fn(&Snapshot) + Send + 'static) -> Self {
        let snapshot = Arc::new(Mutex::new(Snapshot::new()));
        let (events, inbox) = mpsc::channel();
        let supervisor = Supervisor {
            spec: spec.clone(),
            events: events.clone(),
            snapshot: Arc::clone(&snapshot),
            notify: Box::new(notify),
            enabled: false,
            running: None,
            exits: Vec::new(),
            restart_at: None,
            started: 0,
            spare: false,
            asked_until: None,
        };
        let spawned = std::thread::Builder::new()
            .name("phone-screen".into())
            .spawn(move || supervisor.run(inbox));
        if let Err(error) = spawned {
            tracing::error!(target: "mouseshare::phone", %error, "手机屏的后台线程起不来");
        }
        Self {
            events,
            snapshot,
            spec,
            asked: AtomicBool::new(false),
        }
    }

    /// 开关关着时组件没在运行，页面上要显示的设置就另跑一次问来。
    /// 每画一帧都可以来说一声，只会问一次。
    pub fn peek(&self) {
        if self.asked.swap(true, Ordering::Relaxed) {
            return;
        }
        let (spec, events) = (self.spec.clone(), self.events.clone());
        let ask = move || {
            if let Some(settings) = ask_settings(&spec, None) {
                let _ = events.send(Event::Peeked(settings));
            }
        };
        if let Err(error) = std::thread::Builder::new()
            .name("phone-screen-peek".into())
            .spawn(ask)
        {
            tracing::warn!(target: "mouseshare::phone", %error, "读手机屏设置的线程起不来");
        }
    }

    pub fn set_enabled(&self, on: bool) {
        let _ = self.events.send(Event::Enable(on));
    }

    /// 不能一起运行的 App 请不走，强制关闭它。
    pub fn force_quit_conflict(&self) {
        self.ask(json!({"command": "forceQuitConflict"}));
    }

    /// 文字放大几级（0…4）。
    pub fn set_zoom(&self, steps: u8) {
        self.change(json!({"command": "setZoom", "value": steps}));
    }

    /// 换型号，`full` 是「品牌 型号」（见 `phone_models`）。
    pub fn set_model(&self, full: &str) {
        self.change(json!({"command": "setDevice", "model": full}));
    }

    /// 分辨率：`width` 是 `Resolution::stops` 里的一档。
    pub fn set_resolution(&self, width: u32) {
        self.change(json!({"command": "setResolution", "value": width}));
    }

    pub fn set_option(&self, option: Toggle, on: bool) {
        self.change(json!({"command": "setOption", "option": option.name(), "on": on}));
    }

    /// 打开手机要用的远控。
    pub fn open_host(&self) {
        self.ask(json!({"command": "openHost"}));
    }

    /// 去要截图用的录屏权限（系统会弹窗或打开设置）。
    pub fn allow_recording(&self) {
        self.tell(json!({"command": "allowRecording"}));
    }

    /// Windows：装驱动，系统会问用户两次。
    pub fn install_driver(&self) {
        self.tell(json!({"command": "installDriver"}));
    }

    /// Windows：卸驱动，系统会问用户一次。开关关着才卸。
    pub fn remove_driver(&self) {
        let _ = self.events.send(Event::RemoveDriver);
    }

    fn tell(&self, command: serde_json::Value) {
        let _ = self.events.send(Event::Tell(command));
    }

    fn ask(&self, command: serde_json::Value) {
        let _ = self.events.send(Event::Ask(command));
    }

    fn change(&self, command: serde_json::Value) {
        let _ = self.events.send(Event::Change(command));
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snapshot.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

impl Drop for PhoneScreen {
    fn drop(&mut self) {
        let _ = self.events.send(Event::Shutdown);
    }
}

/// 正在运行（或正在收尾）的那份组件。
struct Running {
    id: u64,
    child: Child,
    /// 关掉它就是让组件退出
    stdin: Option<ChildStdin>,
    /// 到这时还没退出就结束它
    kill_at: Option<Instant>,
}

struct Supervisor {
    spec: Spec,
    events: Sender<Event>,
    snapshot: Arc<Mutex<Snapshot>>,
    notify: Box<dyn Fn(&Snapshot) + Send>,
    enabled: bool,
    running: Option<Running>,
    /// 近来意外退出的时刻
    exits: Vec<Instant>,
    restart_at: Option<Instant>,
    /// 一共启动过几份，用来认出是哪一份说的话
    started: u64,
    /// 眼下这块屏是提前备好的，还没人用过
    spare: bool,
    /// 请它办的事等到什么时候
    asked_until: Option<Instant>,
}

impl Supervisor {
    fn run(mut self, inbox: Receiver<Event>) {
        loop {
            let event = match self.next_deadline() {
                None => inbox.recv().ok(),
                Some(at) => {
                    match inbox.recv_timeout(at.saturating_duration_since(Instant::now())) {
                        Ok(event) => Some(event),
                        Err(RecvTimeoutError::Timeout) => {
                            self.deadline_passed();
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => None,
                    }
                }
            };
            match event {
                Some(Event::Enable(on)) => self.enable(on),
                Some(Event::Tell(command)) => {
                    self.send_command(&command);
                }
                Some(Event::Ask(command)) => self.ask(&command),
                Some(Event::Change(command)) => self.change(&command),
                Some(Event::RemoveDriver) => self.remove_driver(),
                Some(Event::DriverRemoved(now)) => self.store(|s| {
                    s.asked = false;
                    if let Some(now) = now {
                        s.settings = Some(now.settings);
                    }
                }),
                Some(Event::Line(id, line)) => self.line(id, &line),
                Some(Event::Peeked(settings)) => self.peeked(settings),
                Some(Event::Closed(id)) => self.closed(id),
                // 丢下 running 就关了它的标准输入，它自己收尾，这里不等
                Some(Event::Shutdown) | None => return,
            }
        }
    }

    fn next_deadline(&self) -> Option<Instant> {
        let kill_at = self.running.as_ref().and_then(|r| r.kill_at);
        [self.restart_at, kill_at, self.asked_until]
            .into_iter()
            .flatten()
            .min()
    }

    fn deadline_passed(&mut self) {
        let now = Instant::now();
        if self.asked_until.take_if(|at| *at <= now).is_some() && self.now().asked {
            tracing::warn!(target: "mouseshare::phone", waited = ?self.spec.timing.patience, "请别的软件退出或打开，等了这么久还没办成");
            self.store(|s| s.asked = false);
        }
        if self.restart_at.is_some_and(|at| at <= now) {
            self.restart_at = None;
            self.start();
        }
        if let Some(running) = &mut self.running
            && running.kill_at.is_some_and(|at| at <= now)
        {
            running.kill_at = None;
            tracing::warn!(target: "mouseshare::phone", pid = running.child.id(), "手机屏组件没有按时退出，结束它");
            if let Err(error) = running.child.kill() {
                tracing::warn!(target: "mouseshare::phone", %error, "结束手机屏组件失败");
            }
        }
    }

    fn enable(&mut self, on: bool) {
        // 每次保存设置都会来一遍，没变就不动；失败后想重试，关掉再打开就行
        if on == self.enabled {
            return;
        }
        self.enabled = on;
        self.exits.clear();
        self.restart_at = None;
        if on {
            // 上一份还在收尾就等它退出，closed 里会接着启动
            if self.running.is_none() {
                self.start();
            } else {
                self.publish(Phase::Starting);
            }
            return;
        }
        self.publish(Phase::Off);
        if let Some(running) = &mut self.running {
            running.stdin = None;
            running.kill_at = Some(Instant::now() + self.spec.timing.quit);
        }
    }

    fn start(&mut self) {
        if !self.spec.supported {
            return self.publish(Phase::Unsupported);
        }
        let Some(helper) = self.spec.helper.clone() else {
            tracing::warn!(target: "mouseshare::phone", "安装包里没有手机屏组件");
            return self.fail("安装包里缺少手机屏组件，请重新安装本软件");
        };
        self.publish(Phase::Starting);
        let spawned = self
            .spec
            .command(&helper)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(error) => {
                tracing::error!(target: "mouseshare::phone", %error, helper = %helper.display(), "手机屏组件启动失败");
                return self.fail(&format!("手机屏组件启动失败：{error}"));
            }
        };
        self.started += 1;
        let id = self.started;
        tracing::info!(target: "mouseshare::phone", pid = child.id(), log = %self.spec.log.display(), "已启动手机屏组件");
        if let Some(stdout) = child.stdout.take() {
            let events = self.events.clone();
            let reader = move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if events.send(Event::Line(id, line)).is_err() {
                        return;
                    }
                }
                let _ = events.send(Event::Closed(id));
            };
            if let Err(error) = std::thread::Builder::new()
                .name("phone-screen-read".into())
                .spawn(reader)
            {
                tracing::error!(target: "mouseshare::phone", %error, "读手机屏组件状态的线程起不来");
            }
        }
        self.running = Some(Running {
            id,
            stdin: child.stdin.take(),
            child,
            kill_at: None,
        });
    }

    /// 返回组件收没收到；没在运行、正在收尾就没人收。
    fn send_command(&mut self, command: &serde_json::Value) -> bool {
        let Some(stdin) = self.running.as_mut().and_then(|r| r.stdin.as_mut()) else {
            return false;
        };
        match writeln!(stdin, "{command}") {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!(target: "mouseshare::phone", %error, %command, "给手机屏组件发命令失败");
                false
            }
        }
    }

    /// 真发到了才算在办。
    fn ask(&mut self, command: &serde_json::Value) {
        if self.send_command(command) {
            self.asked_until = Some(Instant::now() + self.spec.timing.patience);
            self.store(|s| s.asked = true);
        }
    }

    /// 没人收就另跑一次存下来。约 25 毫秒，就在这条线程上等：紧接着打开的话，组件启动时读到的已经是改过的。
    fn change(&mut self, command: &serde_json::Value) {
        if self.send_command(command) {
            return;
        }
        if let Some(saved) = ask_settings(&self.spec, Some(command)) {
            self.store(|s| {
                s.settings = Some(saved.settings);
                s.last_connected = saved.last_connected;
            });
        }
    }

    /// 等用户在系统的窗口里点，可能很久，另开一条线程等。
    fn remove_driver(&mut self) {
        let Some(helper) = self.spec.helper.clone().filter(|_| !self.enabled) else {
            return;
        };
        self.store(|s| s.asked = true);
        let (spec, events) = (self.spec.clone(), self.events.clone());
        std::thread::spawn(move || {
            let mut remove = spec.bare_command(&helper);
            let removed = remove.args([DRIVER, "uninstall"]).status();
            tracing::info!(target: "mouseshare::phone", ?removed, "卸手机屏的驱动");
            let _ = events.send(Event::DriverRemoved(ask_settings(&spec, None)));
        });
    }

    fn line(&mut self, id: u64, line: &str) {
        // 已经让它退出的那份还会说几句，不理会
        if !self.enabled || self.running.as_ref().is_none_or(|r| r.id != id) {
            return;
        }
        match serde_json::from_str::<StateLine>(line) {
            Ok(state) if state.kind == "state" => self.publish_state(state),
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(target: "mouseshare::phone", %error, "手机屏组件的一行状态读不懂");
            }
        }
    }

    fn peeked(&self, peeked: SettingsLine) {
        self.store(|s| {
            // 这期间打开了开关或改过设置，那边报的更新
            if s.settings.is_none() {
                s.settings = Some(peeked.settings);
                s.last_connected = peeked.last_connected;
            }
        });
    }

    fn closed(&mut self, id: u64) {
        let Some(mut running) = self.running.take_if(|r| r.id == id) else {
            return;
        };
        // 它一退出，屏就跟着没了
        self.store(|s| s.occupied = false);
        // 输入已经断了，就是我们让它退出的
        let asked = running.stdin.take().is_none();
        let code = match running.child.wait() {
            Ok(status) => {
                tracing::info!(target: "mouseshare::phone", %status, "手机屏组件已退出");
                status.code()
            }
            Err(error) => {
                tracing::warn!(target: "mouseshare::phone", %error, "读不到手机屏组件的退出状态");
                None
            }
        };
        if !self.enabled {
            return clear_leftover();
        }
        // 关了又马上打开：上一份是按要求退出的，接着启动新的
        if code == Some(YIELD_CODE) || asked {
            return self.start();
        }
        let now = Instant::now();
        self.exits.push(now);
        match restart_after(&self.exits, now, &self.spec.timing.restart) {
            Some(delay) => {
                tracing::warn!(target: "mouseshare::phone", ?delay, "手机屏组件意外退出，稍后重启");
                self.publish(Phase::Starting);
                self.restart_at = Some(now + delay);
            }
            None => {
                tracing::error!(target: "mouseshare::phone", "手机屏组件反复退出，不再重启");
                self.fail(match code {
                    Some(3) => "手机屏的设置文件写不进去，请检查磁盘空间",
                    Some(4) => "上一份手机屏组件没有退出，请重启电脑再试",
                    _ => "手机屏组件反复退出，请到「关于与诊断」导出诊断包",
                });
            }
        }
    }

    fn fail(&self, reason: &str) {
        self.publish(Phase::Failed(reason.to_owned()));
    }

    /// 只换阶段：设置留着，手机的情况清掉。手机占没占着不动：关了开关，屏也要等它收完尾才撤。
    fn publish(&self, phase: Phase) {
        self.store(|s| {
            s.phase = phase;
            s.remote = None;
            s.entering = false;
            s.watching = false;
            s.unseen = false;
            s.asked = false;
        });
    }

    fn publish_state(&mut self, state: StateLine) {
        let connected = matches!(state.phase.as_str(), "connected" | "reconnecting");
        let present = matches!(state.screen.as_str(), "preparing" | "ready");
        // 备着的屏撤掉时，组件先说不备了，屏过一会儿才没：这一会儿也没人在用
        self.spare = present && !connected && (state.prepared || self.spare);
        let occupied = connected || present && !self.spare;
        let phase = match (&state.conflict, state.trusted, state.phase.as_str()) {
            (Some(name), ..) if state.closing => Phase::Clearing(name.clone()),
            (Some(name), ..) => Phase::Conflict(name.clone()),
            _ if state.installing => Phase::Installing,
            _ if state.problem.is_some() => Phase::Failed(state.problem.unwrap_or_default()),
            (None, false, _) => Phase::NeedsPermission,
            (None, true, _) if state.screen == "failed" => {
                Phase::Failed("手机屏没有建成，请断开手机后重新连入".into())
            }
            (None, true, "connected") => Phase::Connected,
            (None, true, "reconnecting") => Phase::Reconnecting,
            (None, true, _) => Phase::Waiting,
        };
        self.store(|s| {
            // 它说了别的不算，原来那件事变了才是办完了
            let asked = s.asked && s.phase == phase && s.host.state == state.host.state;
            *s = Snapshot {
                windows: s.windows,
                phase,
                settings: Some(state.settings),
                host: state.host,
                last_connected: state.last_connected,
                remote: state.remote,
                entering: state.entering || state.screen == "preparing",
                watching: state.watching,
                unseen: state.unseen,
                occupied,
                asked,
            }
        });
    }

    fn now(&self) -> Snapshot {
        self.snapshot.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// 真的变了才通知。
    fn store(&self, change: impl FnOnce(&mut Snapshot)) {
        let changed = self.snapshot.lock().ok().and_then(|mut shared| {
            let before = shared.clone();
            change(&mut shared);
            (*shared != before).then(|| shared.clone())
        });
        if let Some(snapshot) = changed {
            (self.notify)(&snapshot);
        }
    }
}

/// 组件写来的一行状态。多出来的字段忽略，少了的按默认：两边版本差一点也能用。
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct StateLine {
    kind: String,
    trusted: bool,
    phase: String,
    settings: Settings,
    host: Host,
    last_connected: Option<u64>,
    remote: Option<String>,
    screen: String,
    entering: bool,
    watching: bool,
    conflict: Option<String>,
    closing: bool,
    /// 屏是提前备好的，没人在用也在
    prepared: bool,
    unseen: bool,
    /// Windows：正在装驱动
    installing: bool,
    /// Windows：手机屏开不起来的原因
    problem: Option<String>,
}

/// `--settings` 印的一行。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsLine {
    settings: Settings,
    #[serde(default)]
    last_connected: Option<u64>,
}

/// 组件没在运行时另跑一次，问它现在的设置；带上命令就先改一项存好，报的是改好以后的。
fn ask_settings(spec: &Spec, command: Option<&serde_json::Value>) -> Option<SettingsLine> {
    let helper = spec.helper.as_ref().filter(|_| spec.supported)?;
    let answer = spec
        .command(helper)
        .arg("--settings")
        .args(command.map(ToString::to_string))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .and_then(|child| output_within(child, spec.timing.answer))
        .and_then(|line| Ok(serde_json::from_str(&line)?));
    answer
        .inspect_err(|error| {
            let change = command.map(ToString::to_string).unwrap_or_default();
            tracing::warn!(target: "mouseshare::phone", %error, change, "手机屏没在运行，设置没读到或没存上");
        })
        .ok()
}

/// 等它退出，返回它印的东西；超过 `limit` 就结束它。印的东西很短，塞得进管道，不用边等边读。
fn output_within(mut child: Child, limit: Duration) -> std::io::Result<String> {
    let deadline = Instant::now() + limit;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            child.kill()?;
            child.wait()?;
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    if !status.success() {
        return Err(std::io::Error::other(status.to_string()));
    }
    let mut printed = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        stdout.read_to_string(&mut printed)?;
    }
    Ok(printed)
}

/// 意外退出后隔多久重启；近两分钟内退出了四次就返回 `None`，不再试。
fn restart_after(exits: &[Instant], now: Instant, delays: &[Duration]) -> Option<Duration> {
    let recent = exits
        .iter()
        .filter(|at| now.saturating_duration_since(**at) < RESTART_WINDOW)
        .count();
    delays.get(recent.saturating_sub(1)).copied()
}

/// `--phone-screen-check`：让组件报一次它有没有权限，原样打印。返回是否已授权。
#[cfg(target_os = "macos")]
pub fn run_check(spec: &Spec) -> bool {
    let Some(helper) = &spec.helper else {
        eprintln!("安装包里没有手机屏组件（要从 App 包里运行）");
        return false;
    };
    match spec
        .command(helper)
        .arg("--check")
        .stdin(Stdio::null())
        .output()
    {
        Ok(output) => {
            println!("{}", String::from_utf8_lossy(&output.stdout).trim_end());
            output.status.success()
        }
        Err(error) => {
            eprintln!("手机屏组件启动失败：{error}");
            false
        }
    }
}

/// `--phone-screen-preview`：不等手机连入，把屏建出来放 `hold` 这么久再撤掉，组件报的状态原样打印。
/// 手机上看不到屏时，用它分清是建不出屏，还是没认出手机连入。设置放在临时目录，不碰用户的。
/// 返回屏建成了、组件也正常退出。
#[cfg(target_os = "macos")]
pub fn run_preview(spec: &Spec, hold: Duration) -> bool {
    let Some(helper) = &spec.helper else {
        eprintln!("安装包里没有手机屏组件（要从 App 包里运行）");
        return false;
    };
    let scratch = Spec {
        data: std::env::temp_dir().join(format!("fesilent-phone-preview-{}", std::process::id())),
        ..spec.clone()
    };
    let spawned = scratch
        .command(helper)
        .arg("--preview-screens")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            eprintln!("手机屏组件启动失败：{error}");
            return false;
        }
    };
    let stdin = child.stdin.take();
    let timer = std::thread::spawn(move || {
        std::thread::sleep(hold);
        drop(stdin);
    });
    let mut built = false;
    if let Some(stdout) = child.stdout.take() {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            built |= serde_json::from_str::<StateLine>(&line).is_ok_and(|s| s.screen == "ready");
            println!("{line}");
        }
    }
    let _ = timer.join();
    let exit = child.wait();
    let _ = std::fs::remove_dir_all(&scratch.data);
    println!("屏建成了：{built}，组件退出：{exit:?}");
    built && exit.is_ok_and(|status| status.success())
}

// 假组件是一段 shell
#[cfg(all(test, target_os = "macos"))]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use std::sync::atomic::AtomicUsize;

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    /// 假组件，照各测试目录里的 `script` 办（为什么共用一个，见文件里的说明）。
    const HELPER: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/phone-helper.sh"
    );

    /// 算成出错就要等一小时才重启，测试必然等不到。
    const NEVER: Timing = Timing {
        restart: [Duration::from_secs(3600); 3],
        quit: Duration::from_secs(3600),
        answer: Duration::from_secs(3600),
        patience: Duration::from_secs(3600),
    };
    const SOON: Timing = Timing {
        restart: [Duration::from_millis(10); 3],
        quit: Duration::from_millis(100),
        answer: Duration::from_millis(100),
        patience: Duration::from_millis(100),
    };

    /// 用一段 shell 冒充组件。
    struct Fake {
        dir: PathBuf,
        phone: PhoneScreen,
        notified: Arc<AtomicUsize>,
        /// 最近一次通知带来的状态
        told: Arc<Mutex<Snapshot>>,
    }

    impl Fake {
        fn new(script: &str) -> Self {
            Self::with(script, true, NEVER)
        }

        fn with(script: &str, supported: bool, timing: Timing) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "fm-phone-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("script"), format!("echo x >> started\n{script}\n")).unwrap();
            let notified = Arc::new(AtomicUsize::new(0));
            let count = Arc::clone(&notified);
            let told = Arc::new(Mutex::new(Snapshot::default()));
            let latest = Arc::clone(&told);
            let phone = PhoneScreen::new(
                Spec {
                    helper: Some(HELPER.into()),
                    args: &[],
                    data: dir.join("data"),
                    log: dir.join("phone-screen.log"),
                    supported,
                    timing,
                },
                move |snapshot| {
                    *latest.lock().unwrap() = snapshot.clone();
                    count.fetch_add(1, Ordering::Relaxed);
                },
            );
            Self {
                dir,
                phone,
                notified,
                told,
            }
        }

        fn lines(&self, name: &str) -> usize {
            std::fs::read_to_string(self.dir.join(name))
                .map(|s| s.lines().count())
                .unwrap_or(0)
        }

        #[track_caller]
        fn wait(&self, what: &str, ready: impl Fn(&Self) -> bool) {
            let deadline = Instant::now() + Duration::from_secs(8);
            while !ready(self) {
                assert!(
                    Instant::now() < deadline,
                    "等不到：{what}；此刻 {:?}",
                    self.phone.snapshot()
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    const WAITING: &str = r#"echo '{"kind":"state","trusted":true,"phase":"waiting","settings":{"device":"iPhone 17 Pro Max","zoom":4},"controllers":[],"screen":"off","watching":false}'"#;

    fn device(phone: &PhoneScreen) -> Option<String> {
        phone.snapshot().settings.map(|s| s.device)
    }

    /// 漏过一次：每跑一遍测试就留下几个空转的 shell，几天攒了九十多个，把电脑拖慢了。
    #[test]
    fn 测试结束时还在等的假组件自己退出() {
        let fake = Fake::new("echo $$ > pid\nhold never");
        fake.phone.set_enabled(true);
        fake.wait("启动", |f| f.lines("pid") == 1);
        let pid = std::fs::read_to_string(fake.dir.join("pid")).unwrap();
        drop(fake);
        let gone = || {
            let asked = Command::new("/bin/ps")
                .args(["-o", "stat=", "-p", pid.trim()])
                .output();
            let stat = asked.unwrap().stdout;
            // 退出了、还没人收尸的是 Z
            stat.is_empty() || stat.starts_with(b"Z")
        };
        let deadline = Instant::now() + Duration::from_secs(3);
        while !gone() {
            assert!(Instant::now() < deadline, "假组件还在跑");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn 状态行更新快照并通知界面() {
        let fake = Fake::new(&format!(
            r#"{WAITING}
hold next
echo '{{"kind":"state","trusted":true,"phase":"connected","settings":{{"device":"iPhone 17 Pro Max"}},"remote":"UU远程","screen":"ready","watching":true}}'
cat > /dev/null"#
        ));
        assert_eq!(fake.phone.snapshot().phase, Phase::Off, "没打开就不启动");
        assert_eq!(fake.lines("started"), 0);
        fake.phone.set_enabled(true);
        fake.wait("等手机连入", |f| {
            f.phone.snapshot().phase == Phase::Waiting
        });
        assert_eq!(device(&fake.phone).as_deref(), Some("iPhone 17 Pro Max"));
        let before = fake.notified.load(Ordering::Relaxed);
        std::fs::write(fake.dir.join("next"), "").unwrap();
        fake.wait("手机连入", |f| {
            f.phone.snapshot().phase == Phase::Connected
        });
        let snapshot = fake.phone.snapshot();
        assert_eq!(snapshot.remote.as_deref(), Some("UU远程"));
        assert!(snapshot.watching);
        assert!(fake.notified.load(Ordering::Relaxed) > before);
    }

    #[test]
    fn 正在建屏和正在切过去都算准备中() {
        let fake = Fake::new(&format!(
            r#"{WAITING}
say() {{ hold "$1"; echo "{{\"kind\":\"state\",\"trusted\":true,\"phase\":\"connected\",$2}}"; }}
say 1 '"screen":"preparing"'
say 2 '"screen":"ready","entering":true'
say 3 '"screen":"ready","watching":true'
say 4 '"screen":"ready"'
cat > /dev/null"#
        ));
        fake.phone.set_enabled(true);
        fake.wait("等手机连入", |f| {
            f.phone.snapshot().phase == Phase::Waiting
        });
        let mut seen = vec![fake.phone.snapshot().entering];
        for step in ["1", "2", "3", "4"] {
            let before = fake.phone.snapshot();
            std::fs::write(fake.dir.join(step), "").unwrap();
            // 第 2 步和第 1 步在界面上看是一回事，不会通知，等组件写完那一行就好
            if step == "2" {
                std::thread::sleep(Duration::from_millis(200));
            } else {
                fake.wait(step, |f| f.phone.snapshot() != before);
            }
            seen.push(fake.phone.snapshot().entering);
        }
        assert_eq!(seen, [false, true, true, false, false]);
    }

    /// 组件真的会写的一整份（由 `--settings` 打印出来的删短而成）
    const SETTINGS: &str = r#"{"device":"iPhone 17 Pro Max","dockOff":true,"gestures":true,"recordingAllowed":false,"resolution":{"sharpest":660,"stops":[[540,950],[660,1161],[1080,1900]],"width":660},"screenshot":true,"toolbarRoom":false,"zoom":2}"#;

    #[test]
    fn 设置远控和上次连接都读得出来() {
        let fake = Fake::new(&format!(
            r#"echo '{{"kind":"state","trusted":true,"phase":"waiting","settings":{SETTINGS},"host":{{"name":"UU远程","state":"closed"}},"lastConnected":1798200389}}'
cat > /dev/null"#
        ));
        fake.phone.set_enabled(true);
        fake.wait("等手机连入", |f| {
            f.phone.snapshot().phase == Phase::Waiting
        });
        let snapshot = fake.phone.snapshot();
        assert_eq!(
            snapshot.settings,
            Some(Settings {
                device: "iPhone 17 Pro Max".into(),
                zoom: 2,
                resolution: Some(Resolution {
                    width: 660,
                    stops: vec![(540, 950), (660, 1161), (1080, 1900)],
                    sharpest: Some(660),
                }),
                gestures: true,
                screenshot: true,
                recording_allowed: false,
                toolbar_room: Some(false),
                dock_off: true,
                driver: false,
            })
        );
        assert_eq!(
            snapshot.host,
            Host {
                name: "UU远程".into(),
                state: HostState::Closed
            }
        );
        assert_eq!(snapshot.last_connected, Some(1_798_200_389));
        fake.phone.set_enabled(false);
        fake.wait("开关关上", |f| f.phone.snapshot().phase == Phase::Off);
        assert_eq!(
            fake.phone.snapshot().settings,
            snapshot.settings,
            "关掉以后页面上还要看得到设置"
        );
    }

    /// 冒充 `--settings`：印一行就退出，并记下被问过几次
    fn answering(settings: &str) -> String {
        format!(
            r#"if [ "$1" = --settings ]; then echo x >> asked; echo '{{"kind":"settings","settings":{settings},"lastConnected":7}}'; exit; fi"#
        )
    }

    #[test]
    fn 开关关着也读得到设置_只问一次() {
        let fake = Fake::new(&format!(
            "{}\n{WAITING}\ncat > /dev/null",
            answering(SETTINGS)
        ));
        assert_eq!(fake.phone.snapshot().settings, None);
        fake.phone.peek();
        fake.phone.peek();
        fake.wait("设置", |f| f.phone.snapshot().settings.is_some());
        let snapshot = fake.phone.snapshot();
        assert_eq!(snapshot.settings.unwrap().zoom, 2);
        assert_eq!(snapshot.last_connected, Some(7));
        assert_eq!(snapshot.phase, Phase::Off, "看一眼不等于打开");
        fake.phone.peek();
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(fake.lines("asked"), 1, "页面每画一帧都会问");
        fake.phone.set_enabled(true);
        fake.wait("打开后以组件说的为准", |f| {
            f.phone
                .snapshot()
                .settings
                .is_some_and(|s| s.zoom == 4 && f.phone.snapshot().phase == Phase::Waiting)
        });
    }

    #[test]
    fn 问得慢了不盖掉组件说的() {
        let fake = Fake::new(&format!(
            "[ \"$1\" = --settings ] && hold answer\n{}\n{WAITING}\ncat > /dev/null",
            answering(SETTINGS)
        ));
        fake.phone.peek();
        fake.phone.set_enabled(true);
        fake.wait("打开", |f| f.phone.snapshot().phase == Phase::Waiting);
        std::fs::write(fake.dir.join("answer"), "").unwrap();
        fake.wait("问到了", |f| f.lines("asked") == 1);
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(fake.phone.snapshot().settings.unwrap().zoom, 4);
    }

    #[test]
    fn 旧系统上不去问() {
        let fake = Fake::with(&answering(SETTINGS), false, NEVER);
        fake.phone.peek();
        fake.phone.set_zoom(3);
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(fake.lines("asked"), 0);
    }

    /// 冒充 `--settings <命令>`：命令一条一行记进 `saved`，再说改成了什么
    fn saving() -> String {
        format!(
            r#"if [ "$1" = --settings ]; then
[ -e slow ] && sleep 0.3
[ -n "$2" ] && printf '%s\n' "$2" >> saved
echo '{{"kind":"settings","settings":{SETTINGS},"lastConnected":7}}'
exit
fi"#
        )
    }

    fn commands(fake: &Fake, name: &str) -> Vec<serde_json::Value> {
        std::fs::read_to_string(fake.dir.join(name))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    #[test]
    fn 开关关着时改设置_另跑一次存好() {
        let fake = Fake::new(&saving());
        fake.phone.set_zoom(3);
        fake.wait("改好的设置", |f| f.phone.snapshot().settings.is_some());
        let snapshot = fake.phone.snapshot();
        assert_eq!(snapshot.settings.unwrap().zoom, 2, "以组件报的为准");
        assert_eq!(snapshot.last_connected, Some(7));
        assert_eq!(snapshot.phase, Phase::Off, "改设置不等于打开");
        assert!(
            fake.notified.load(Ordering::Relaxed) > 0,
            "胶囊、主窗口都要跟着变"
        );
        fake.phone.set_model("华为 Mate 70 Pro");
        fake.phone.set_resolution(660);
        fake.phone.set_option(Toggle::Screenshot, true);
        fake.wait("四条都存了", |f| f.lines("saved") == 4);
        assert_eq!(
            commands(&fake, "saved"),
            [
                serde_json::json!({"command": "setZoom", "value": 3}),
                serde_json::json!({"command": "setDevice", "model": "华为 Mate 70 Pro"}),
                serde_json::json!({"command": "setResolution", "value": 660}),
                serde_json::json!({"command": "setOption", "option": "screenshot", "on": true}),
            ]
        );
    }

    #[test]
    fn 开关关着时_不是改设置的命令没人收() {
        let fake = Fake::new(&saving());
        fake.phone.open_host();
        fake.phone.allow_recording();
        fake.phone.force_quit_conflict();
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(fake.lines("started"), 0);
        assert!(!fake.phone.snapshot().asked, "没人在办");
    }

    #[test]
    fn 改完马上打开_等存好了再启动() {
        let fake = Fake::new(&format!(
            "{}\n[ -e saved ] && echo x > after\n{WAITING}\ncat > /dev/null",
            saving()
        ));
        std::fs::write(fake.dir.join("slow"), "").unwrap();
        fake.phone.set_zoom(3);
        fake.phone.set_enabled(true);
        fake.wait("打开", |f| f.phone.snapshot().phase == Phase::Waiting);
        assert_eq!(fake.lines("after"), 1, "启动时读到的要是改过的");
    }

    #[test]
    fn 正在收尾的那份不收命令_也另外存() {
        let fake = Fake::new(&format!(
            "{}\n{WAITING}\ncat > /dev/null\nhold bye",
            saving()
        ));
        fake.phone.set_enabled(true);
        fake.wait("打开", |f| f.phone.snapshot().phase == Phase::Waiting);
        fake.phone.set_enabled(false);
        fake.phone.set_zoom(3);
        fake.wait("存好", |f| f.lines("saved") == 1);
        std::fs::write(fake.dir.join("bye"), "").unwrap();
    }

    #[test]
    fn 存设置卡住了就不等_开关照样管用() {
        let fake = Fake::with(
            &format!("[ \"$1\" = --settings ] && exec sleep 30\n{WAITING}\ncat > /dev/null"),
            true,
            SOON,
        );
        fake.phone.set_zoom(3);
        fake.phone.set_enabled(true);
        fake.wait("打开", |f| f.phone.snapshot().phase == Phase::Waiting);
    }

    #[test]
    fn 存不进去就还是原来的() {
        let fake = Fake::new(
            "if [ -z \"$2\" ]; then echo '{\"kind\":\"settings\",\"settings\":{\"zoom\":1}}'; exit; fi; echo x >> tried; exit 3",
        );
        fake.phone.peek();
        fake.wait("设置", |f| f.phone.snapshot().settings.is_some());
        fake.phone.set_zoom(3);
        fake.wait("试过了", |f| f.lines("tried") == 1);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(fake.phone.snapshot().settings.unwrap().zoom, 1);
    }

    #[test]
    fn 手机连着或屏还没撤_都算占着() {
        let states = [
            ("waiting", "off", false),
            ("connected", "off", true),
            ("connected", "failed", true),
            ("waiting", "failed", false),
            ("waiting", "preparing", true),
            ("reconnecting", "ready", true),
            ("waiting", "ready", true),
            ("waiting", "off", false),
        ];
        let script: String = states
            .iter()
            .enumerate()
            .map(|(i, (phase, screen, _))| {
                format!(
                    "hold {i}\necho '{{\"kind\":\"state\",\"trusted\":true,\"phase\":\"{phase}\",\"settings\":{{\"device\":\"第 {i} 条\"}},\"screen\":\"{screen}\"}}'\n"
                )
            })
            .collect();
        let fake = Fake::new(&format!("{script}cat > /dev/null"));
        fake.phone.set_enabled(true);
        for (i, (phase, screen, expected)) in states.iter().enumerate() {
            std::fs::write(fake.dir.join(i.to_string()), "").unwrap();
            fake.wait("下一条状态", |f| {
                device(&f.phone) == Some(format!("第 {i} 条"))
            });
            assert_eq!(
                fake.phone.snapshot().occupied,
                *expected,
                "{phase} {screen}"
            );
        }
    }

    #[test]
    fn 组件退出后不再算手机连着() {
        const CONNECTED: &str =
            r#"echo '{"kind":"state","trusted":true,"phase":"connected","screen":"ready"}'"#;
        let occupied = |f: &Fake| f.told.lock().unwrap().occupied;

        // 关了开关：收尾那几秒窗口还在往回放、屏还在，退出了才算
        let fake = Fake::new(&format!("{CONNECTED}\ncat > /dev/null\nhold cleaned"));
        fake.phone.set_enabled(true);
        fake.wait("手机连入", occupied);
        fake.phone.set_enabled(false);
        fake.wait("开关关上", |f| f.phone.snapshot().phase == Phase::Off);
        std::thread::sleep(Duration::from_millis(100));
        assert!(occupied(&fake), "屏还没撤");
        std::fs::write(fake.dir.join("cleaned"), "").unwrap();
        fake.wait("收尾完", |f| !occupied(f));

        // 崩溃：屏跟着没了，等重启的时候不能一直锁着
        let fake = Fake::new(&format!("{CONNECTED}\nhold crash\nexit 1"));
        fake.phone.set_enabled(true);
        fake.wait("手机连入", occupied);
        std::fs::write(fake.dir.join("crash"), "").unwrap();
        fake.wait("崩溃", |f| !occupied(f));
        assert_eq!(fake.phone.snapshot().phase, Phase::Starting);
    }

    #[test]
    fn 提前备好的屏不算手机连着() {
        let at = |phase: &str, screen: &str| {
            let state = format!(
                r#"{{"kind":"state","trusted":true,"phase":"{phase}","screen":"{screen}","prepared":true}}"#
            );
            let fake = Fake::new(&format!("echo '{state}'\ncat > /dev/null"));
            fake.phone.set_enabled(true);
            let spoke =
                |f: &Fake| !matches!(f.phone.snapshot().phase, Phase::Off | Phase::Starting);
            fake.wait(&state, spoke);
            fake.phone.snapshot().occupied
        };
        assert!(!at("waiting", "ready"), "没人在用，Mac 照样能穿到另一台");
        assert!(!at("waiting", "preparing"));
        assert!(at("connected", "ready"));
        assert!(at("reconnecting", "ready"));
    }

    /// 2026-12-25 17:29:50 装机实测：CrossDesk 退出，备着的屏正在撤，主程序以为「手机连入」。
    /// 那一刻 Mac 正控制着另一台的话，鼠标会被抢回来。
    #[test]
    fn 备着的屏撤掉时也不算手机连着_用过的才算() {
        let steps = [
            ("waiting", "ready", true, false),
            ("waiting", "ready", false, false), // 远控退出了，屏还没撤完
            ("waiting", "off", false, false),
            ("waiting", "ready", true, false),
            ("connected", "ready", true, true), // 手机用上了备着的屏
            ("connected", "ready", false, true), // 连着的时候另一家退出
            ("waiting", "ready", false, true),  // 手机断开，窗口正放回去
            ("waiting", "off", false, false),
        ];
        let script: String = steps
            .iter()
            .enumerate()
            .map(|(i, (phase, screen, prepared, _))| {
                format!(
                    "hold {i}\necho '{{\"kind\":\"state\",\"trusted\":true,\"phase\":\"{phase}\",\"settings\":{{\"device\":\"第 {i} 条\"}},\"screen\":\"{screen}\",\"prepared\":{prepared}}}'\n"
                )
            })
            .collect();
        let fake = Fake::new(&format!("{script}cat > /dev/null"));
        fake.phone.set_enabled(true);
        for (i, (phase, screen, prepared, expected)) in steps.iter().enumerate() {
            std::fs::write(fake.dir.join(i.to_string()), "").unwrap();
            fake.wait("下一条状态", |f| {
                device(&f.phone) == Some(format!("第 {i} 条"))
            });
            let occupied = fake.phone.snapshot().occupied;
            assert_eq!(
                occupied, *expected,
                "第 {i} 条：{phase} {screen} {prepared}"
            );
        }
    }

    #[test]
    fn 每项设置写成一条命令() {
        let fake = Fake::new(&format!(
            "[ \"$1\" = --settings ] && exit\n{WAITING}\nwhile read -r line; do printf '%s\\n' \"$line\" >> got; done"
        ));
        fake.phone.set_zoom(1);
        fake.phone.set_enabled(true);
        fake.wait("启动", |f| f.phone.snapshot().phase == Phase::Waiting);
        fake.phone.set_zoom(3);
        fake.phone.set_model("品牌 \"引号\" 型号");
        fake.phone.set_resolution(660);
        fake.phone.set_option(Toggle::Gestures, false);
        fake.phone.set_option(Toggle::Screenshot, true);
        fake.phone.set_option(Toggle::ToolbarRoom, true);
        fake.phone.set_option(Toggle::DockOff, true);
        fake.phone.open_host();
        fake.phone.allow_recording();
        fake.wait("九条命令", |f| f.lines("got") == 9);
        assert_eq!(
            commands(&fake, "got"),
            [
                serde_json::json!({"command": "setZoom", "value": 3}),
                serde_json::json!({"command": "setDevice", "model": "品牌 \"引号\" 型号"}),
                serde_json::json!({"command": "setResolution", "value": 660}),
                serde_json::json!({"command": "setOption", "option": "gestures", "on": false}),
                serde_json::json!({"command": "setOption", "option": "screenshot", "on": true}),
                serde_json::json!({"command": "setOption", "option": "toolbarRoom", "on": true}),
                serde_json::json!({"command": "setOption", "option": "dockOff", "on": true}),
                serde_json::json!({"command": "openHost"}),
                serde_json::json!({"command": "allowRecording"}),
            ],
            "组件启动前改的那条已经另外存了，不能再说一遍"
        );
    }

    #[test]
    fn 冲突和缺授权优先于连接状态() {
        for (line, expected) in [
            (
                r#"{"kind":"state","trusted":false,"phase":"waiting","conflict":"Snug"}"#,
                Phase::Conflict("Snug".into()),
            ),
            (
                r#"{"kind":"state","trusted":false,"phase":"connected","conflict":"Snug","closing":true}"#,
                Phase::Clearing("Snug".into()),
            ),
            (
                r#"{"kind":"state","trusted":false,"phase":"connected"}"#,
                Phase::NeedsPermission,
            ),
        ] {
            let fake = Fake::new(&format!("echo '{line}'\ncat > /dev/null"));
            fake.phone.set_enabled(true);
            fake.wait(&format!("{expected:?}"), |f| {
                f.phone.snapshot().phase == expected
            });
        }
    }

    #[test]
    fn 装驱动时说正在装_开不起来就说原因() {
        let fake = Fake::new(
            r#"say() { hold "$1"; echo "{\"kind\":\"state\",\"phase\":\"waiting\",$2}"; }
say 1 '"trusted":false'
say 2 '"trusted":false,"installing":true'
say 3 '"trusted":false,"problem":"重启电脑以后就能用"'
say 4 '"trusted":true,"screen":"ready","prepared":true,"settings":{"driver":true}'
cat > /dev/null"#,
        );
        fake.phone.set_enabled(true);
        for (step, phase) in [
            ("1", Phase::NeedsPermission),
            ("2", Phase::Installing),
            ("3", Phase::Failed("重启电脑以后就能用".into())),
            ("4", Phase::Waiting),
        ] {
            std::fs::write(fake.dir.join(step), "").unwrap();
            fake.wait(step, |f| f.phone.snapshot().phase == phase);
        }
        let snapshot = fake.phone.snapshot();
        assert!(snapshot.settings.unwrap().driver);
        assert!(!snapshot.occupied, "屏在、没人用，两台之间照样穿屏");
    }

    #[test]
    fn 开关关着才能卸驱动_卸完重新问设置() {
        let fake = Fake::new(
            r#"case "$1" in
--phone-display) echo "$2" >> removed; hold agreed;;
--settings) echo '{"settings":{"driver":false}}';;
*) echo '{"kind":"state","trusted":true,"phase":"waiting"}'; cat > /dev/null;;
esac"#,
        );
        fake.phone.set_enabled(true);
        fake.wait("打开", |f| f.phone.snapshot().phase == Phase::Waiting);
        fake.phone.remove_driver();
        fake.phone.set_enabled(false);
        fake.wait("关掉", |f| f.phone.snapshot().phase == Phase::Off);
        assert_eq!(fake.lines("removed"), 0, "正在用的不卸");
        fake.phone.remove_driver();
        fake.wait("正在卸", |f| {
            f.phone.snapshot().asked && f.lines("removed") == 1
        });
        std::fs::write(fake.dir.join("agreed"), "").unwrap();
        fake.wait("卸完", |f| {
            let now = f.phone.snapshot();
            !now.asked && now.settings.is_some_and(|s| !s.driver)
        });
    }

    #[test]
    fn 坏行和不认识的消息不影响后续() {
        let fake = Fake::new(&format!(
            "echo '不是 JSON'\necho '{{\"kind\":\"later\"}}'\necho ''\n{WAITING}\ncat > /dev/null"
        ));
        fake.phone.set_enabled(true);
        fake.wait("等手机连入", |f| {
            f.phone.snapshot().phase == Phase::Waiting
        });
    }

    #[test]
    fn 关开关就断开输入_组件收尾后退出() {
        // 收尾时它还会说话，那时开关已经关了
        let fake = Fake::new(&format!(
            "{WAITING}\ncat > /dev/null\n{WAITING}\necho x >> cleaned"
        ));
        fake.phone.set_enabled(true);
        fake.wait("启动", |f| f.phone.snapshot().phase == Phase::Waiting);
        fake.phone.set_enabled(false);
        fake.wait("收尾", |f| f.lines("cleaned") == 1);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(fake.phone.snapshot().phase, Phase::Off);
        assert_eq!(fake.lines("started"), 1, "关掉以后不能再启动");
    }

    #[test]
    fn 让它退出却一直不走的就结束掉() {
        let fake = Fake::with(
            &format!("{WAITING}\necho $$ > pid\nwhile :; do sleep 0.05; done"),
            true,
            SOON,
        );
        fake.phone.set_enabled(true);
        fake.wait("启动", |f| f.lines("pid") == 1);
        let pid = std::fs::read_to_string(fake.dir.join("pid")).unwrap();
        let alive = || {
            Command::new("/bin/kill")
                .args(["-0", pid.trim()])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        };
        assert!(alive());
        fake.phone.set_enabled(false);
        fake.wait("被结束", |_| !alive());
    }

    #[test]
    fn 关了马上又打开_等上一份收完尾再启动且不算出错() {
        let fake = Fake::new(&format!(
            "{WAITING}\ncat > /dev/null\nsleep 0.3\necho x >> cleaned"
        ));
        fake.phone.set_enabled(true);
        fake.wait("启动", |f| f.phone.snapshot().phase == Phase::Waiting);
        fake.phone.set_enabled(false);
        fake.phone.set_enabled(true);
        fake.wait("第二份启动", |f| f.lines("started") == 2);
        assert_eq!(fake.lines("cleaned"), 1, "两份不能同时在");
        fake.wait("恢复", |f| f.phone.snapshot().phase == Phase::Waiting);
    }

    #[test]
    fn 本软件退出时组件自己收尾() {
        let fake = Fake::new(&format!("{WAITING}\ncat > /dev/null\necho x >> cleaned"));
        fake.phone.set_enabled(true);
        fake.wait("启动", |f| f.phone.snapshot().phase == Phase::Waiting);
        let _ = fake.phone.events.send(Event::Shutdown);
        fake.wait("收尾", |f| f.lines("cleaned") == 1);
    }

    #[test]
    fn 让位退出马上再启动一份等着() {
        let fake = Fake::new(&format!(
            "[ $(wc -l < started) -ge 4 ] || exit 10\n{WAITING}\ncat > /dev/null"
        ));
        fake.phone.set_enabled(true);
        fake.wait("第四份", |f| f.phone.snapshot().phase == Phase::Waiting);
    }

    /// 报一行「Snug 关不掉」
    fn conflict(zoom: u8) -> String {
        format!(
            r#"echo '{{"kind":"state","trusted":true,"conflict":"Snug","settings":{{"zoom":{zoom}}}}}'"#
        )
    }

    #[test]
    fn 强制关闭冲突的app_它真退了才算办完() {
        let fake = Fake::new(&format!(
            "{}\nread line\necho \"$line\" > got\n{}\nhold gone\n{WAITING}\ncat > /dev/null",
            conflict(1),
            conflict(3)
        ));
        fake.phone.set_enabled(true);
        fake.wait("冲突", |f| {
            f.phone.snapshot().phase == Phase::Conflict("Snug".into())
        });
        assert!(!fake.phone.snapshot().asked, "还没按");
        fake.phone.force_quit_conflict();
        fake.wait("正在办", |f| f.told.lock().unwrap().asked);
        fake.wait("它又说了一句别的", |f| {
            f.phone.snapshot().settings.is_some_and(|s| s.zoom == 3)
        });
        assert!(fake.phone.snapshot().asked, "Snug 还在，就还没办完");
        std::fs::write(fake.dir.join("gone"), "").unwrap();
        fake.wait("冲突解除", |f| {
            f.phone.snapshot().phase == Phase::Waiting
        });
        assert!(!fake.phone.snapshot().asked);
        assert_eq!(
            commands(&fake, "got"),
            [serde_json::json!({"command": "forceQuitConflict"})]
        );
    }

    #[test]
    fn 打开远控_它真开了才算办完() {
        let host = |state| {
            format!(
                r#"echo '{{"kind":"state","trusted":true,"phase":"waiting","host":{{"name":"UU远程","state":"{state}"}}}}'"#
            )
        };
        let fake = Fake::new(&format!(
            "{}\nread line\nhold up\n{}\ncat > /dev/null",
            host("closed"),
            host("running")
        ));
        fake.phone.set_enabled(true);
        fake.wait("没打开", |f| {
            f.phone.snapshot().host.state == HostState::Closed
        });
        fake.phone.open_host();
        fake.wait("正在办", |f| f.phone.snapshot().asked);
        std::fs::write(fake.dir.join("up"), "").unwrap();
        fake.wait("打开了", |f| {
            f.phone.snapshot().host.state == HostState::Running
        });
        assert!(!fake.phone.snapshot().asked);
    }

    #[test]
    fn 一直没办成就能再按一次() {
        let fake = Fake::with(&format!("{}\ncat >> got", conflict(1)), true, SOON);
        fake.phone.set_enabled(true);
        fake.wait("冲突", |f| {
            f.phone.snapshot().phase == Phase::Conflict("Snug".into())
        });
        for _ in 0..2 {
            let before = fake.notified.load(Ordering::Relaxed);
            fake.phone.force_quit_conflict();
            // 说一次「正在办」，到点再说一次「没办成」
            fake.wait("说了两次", |f| {
                f.notified.load(Ordering::Relaxed) >= before + 2
            });
            assert!(!fake.phone.snapshot().asked);
            assert_eq!(
                fake.phone.snapshot().phase,
                Phase::Conflict("Snug".into()),
                "它还在"
            );
        }
        fake.wait("两次都发到了", |f| f.lines("got") == 2);
    }

    #[test]
    fn 要录屏权限_关掉再打开_都不算正在办() {
        let fake = Fake::new(&format!(
            "{}\nwhile read -r line; do echo x >> got; done",
            conflict(1)
        ));
        let blocked = |f: &Fake| f.phone.snapshot().phase == Phase::Conflict("Snug".into());
        fake.phone.set_enabled(true);
        fake.wait("冲突", blocked);
        fake.phone.allow_recording();
        fake.phone.set_zoom(1);
        fake.wait("两条都收到了", |f| f.lines("got") == 2);
        assert!(!fake.phone.snapshot().asked, "那个按钮不是它");
        fake.phone.force_quit_conflict();
        fake.wait("正在办", |f| f.phone.snapshot().asked);
        fake.phone.set_enabled(false);
        fake.wait("关了", |f| f.phone.snapshot().phase == Phase::Off);
        assert!(!fake.phone.snapshot().asked, "关了就不用办了");
        fake.phone.set_enabled(true);
        fake.wait("又冲突", |f| f.lines("started") == 2 && blocked(f));
        assert!(!fake.phone.snapshot().asked, "重新来过，要能再按");
    }

    #[test]
    fn 意外退出后会重启() {
        let fake = Fake::with(
            &format!("[ $(wc -l < started) -ge 2 ] || exit 1\n{WAITING}\ncat > /dev/null"),
            true,
            SOON,
        );
        fake.phone.set_enabled(true);
        fake.wait("重启后恢复", |f| {
            f.phone.snapshot().phase == Phase::Waiting
        });
        assert_eq!(fake.lines("started"), 2);
    }

    #[test]
    fn 反复退出就停下说明原因_关了再开重新来过() {
        let fake = Fake::with("[ -e fixed ] || exit 1\ncat > /dev/null", true, SOON);
        fake.phone.set_enabled(true);
        let failed = |f: &Fake| matches!(f.phone.snapshot().phase, Phase::Failed(_));
        fake.wait("放弃", failed);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(fake.lines("started"), 4, "第一次加三次重启");
        std::fs::write(fake.dir.join("fixed"), "").unwrap();
        fake.phone.set_enabled(true);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(fake.lines("started"), 4, "保存别的设置不能让它又试一遍");
        fake.phone.set_enabled(false);
        fake.phone.set_enabled(true);
        fake.wait("重新启动", |f| f.lines("started") == 5);
    }

    #[test]
    fn 两分钟内连续退出三次以内才重启() {
        let start = Instant::now();
        let restart_after =
            |exits: &[Instant], now| super::restart_after(exits, now, &Timing::default().restart);
        let at = |s: u64| start + Duration::from_secs(s);
        assert_eq!(restart_after(&[at(0)], at(0)), Some(Duration::from_secs(2)));
        assert_eq!(
            restart_after(&[at(0), at(3)], at(3)),
            Some(Duration::from_secs(5))
        );
        assert_eq!(
            restart_after(&[at(0), at(3), at(9)], at(9)),
            Some(Duration::from_secs(10))
        );
        assert_eq!(restart_after(&[at(0), at(3), at(9), at(20)], at(20)), None);
        assert_eq!(
            restart_after(&[at(0), at(3), at(9), at(200)], at(200)),
            Some(Duration::from_secs(2)),
            "隔了很久的那几次不算"
        );
    }

    #[test]
    fn 旧系统不启动() {
        let fake = Fake::with(WAITING, false, NEVER);
        fake.phone.set_enabled(true);
        fake.wait("提示版本", |f| {
            f.phone.snapshot().phase == Phase::Unsupported
        });
        assert_eq!(fake.lines("started"), 0);
    }

    #[test]
    fn 缺组件时说清原因() {
        let phone = PhoneScreen::new(
            Spec {
                helper: None,
                args: &[],
                data: "/nonexistent".into(),
                log: "/nonexistent.log".into(),
                supported: true,
                timing: NEVER,
            },
            |_| {},
        );
        phone.set_enabled(true);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !matches!(phone.snapshot().phase, Phase::Failed(_)) {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            matches!(phone.snapshot().phase, Phase::Failed(reason) if reason.contains("重新安装"))
        );
    }

    #[test]
    fn 自测建屏_到点就让它收尾_没建成要如实说() {
        for (screen, cleanup, expected) in [
            ("ready", 0, true),
            ("failed", 0, false),
            ("ready", 1, false),
        ] {
            let dir = std::env::temp_dir().join(format!(
                "fm-phone-preview-{}-{screen}-{cleanup}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let script = format!(
                r#"echo "$1" > arg
echo "$FESILENT_PHONE_DATA" > data
echo '{{"kind":"state","trusted":true,"screen":"preparing"}}'
echo '{{"kind":"state","trusted":true,"screen":"{screen}"}}'
cat > /dev/null
exit {cleanup}
"#
            );
            std::fs::write(dir.join("script"), script).unwrap();
            let spec = Spec {
                helper: Some(HELPER.into()),
                args: &[],
                data: dir.join("user-data"),
                log: dir.join("phone-screen.log"),
                supported: true,
                timing: NEVER,
            };
            let begun = Instant::now();
            assert_eq!(
                run_preview(&spec, Duration::from_millis(300)),
                expected,
                "屏 {screen}，退出码 {cleanup}"
            );
            assert!(begun.elapsed() >= Duration::from_millis(300), "要放够时间");
            let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
            assert_eq!(read("arg").trim(), "--preview-screens");
            let used = PathBuf::from(read("data").trim());
            assert_ne!(used, spec.data, "不能动用户的设置");
            assert!(!used.exists(), "临时目录用完要清掉");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn 组件在包里的位置() {
        let root = std::env::temp_dir().join(format!("fm-phone-bundle-{}", std::process::id()));
        let exe = root.join("Contents/MacOS/fesilent-mouse");
        let helper =
            root.join("Contents/Helpers/PhoneScreen.app/Contents/MacOS/fesilent-phone-screen");
        assert_eq!(helper_in_bundle(&exe), None, "没有就说没有");
        std::fs::create_dir_all(helper.parent().unwrap()).unwrap();
        std::fs::write(&helper, "").unwrap();
        assert_eq!(helper_in_bundle(&exe), Some(helper.clone()));
        let _ = std::fs::remove_dir_all(&root);
    }
}
