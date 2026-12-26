//! 真实 QUIC 会话驱动假平台，验证 capture 启动后的错误、撤权、暂停与屏幕变化。
//! 不调用系统捕获、注入、剪贴板，也不初始化日志或持久化配置。

#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use crate::auto_lock::Cause;
use ms_platform::{
    Autostart, Button, EventSink, HidKey, PlatformError, ScreenInfo, SecureStore, VirtualScreen,
};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

struct FakeState {
    calls: Mutex<Vec<&'static str>>,
    pointer: Mutex<Vec<PointerCall>>,
    sink: Mutex<Option<EventSink>>,
    started: AtomicBool,
    health_failed: AtomicBool,
    permission: AtomicBool,
    fail_key: AtomicBool,
    screen_width: AtomicU64,
}

#[derive(Debug, Clone, PartialEq)]
enum PointerCall {
    Move(f64, f64),
    Warp(f64, f64),
    Button(bool),
}

impl FakeState {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::new(Vec::new()),
            pointer: Mutex::new(Vec::new()),
            sink: Mutex::new(None),
            started: AtomicBool::new(false),
            health_failed: AtomicBool::new(false),
            permission: AtomicBool::new(true),
            fail_key: AtomicBool::new(false),
            screen_width: AtomicU64::new(800),
        })
    }

    fn record(&self, call: &'static str) {
        self.calls.lock().unwrap().push(call);
    }
}

struct FakeCapture(Arc<FakeState>);

impl InputCapture for FakeCapture {
    fn start(&mut self, sink: EventSink, grab: bool) -> ms_platform::Result<()> {
        assert!(!grab, "初始捕获不可直接拦截输入");
        self.0.record("start");
        *self.0.sink.lock().unwrap() = Some(sink);
        self.0.started.store(true, Ordering::Release);
        Ok(())
    }

    fn check_health(&self) -> ms_platform::Result<()> {
        if self.0.health_failed.load(Ordering::Acquire) {
            Err(PlatformError::Api("fake capture lost".into()))
        } else {
            Ok(())
        }
    }

    fn set_grab(&mut self, on: bool) -> ms_platform::Result<()> {
        self.0.record(if on { "grab" } else { "ungrab" });
        Ok(())
    }

    fn confine_cursor(&mut self, on: bool) -> ms_platform::Result<()> {
        self.0.record(if on { "confine" } else { "unconfine" });
        Ok(())
    }

    fn stop(&mut self) -> ms_platform::Result<()> {
        self.0.record("stop");
        self.0.sink.lock().unwrap().take();
        Ok(())
    }
}

struct FakeInject(Arc<FakeState>);

impl InputInject for FakeInject {
    fn key(&mut self, _: HidKey, _: bool) -> ms_platform::Result<()> {
        self.0.record("key");
        if self.0.fail_key.load(Ordering::Acquire) {
            Err(PlatformError::Api("fake injection failed".into()))
        } else {
            Ok(())
        }
    }

    fn mouse_move_to(&mut self, x: f64, y: f64) -> ms_platform::Result<()> {
        self.0.record("move");
        self.0.pointer.lock().unwrap().push(PointerCall::Move(x, y));
        Ok(())
    }

    fn mouse_warp_to(&mut self, x: f64, y: f64) -> ms_platform::Result<()> {
        self.0.record("move");
        self.0.pointer.lock().unwrap().push(PointerCall::Warp(x, y));
        Ok(())
    }

    fn mouse_button(&mut self, _: Button, down: bool) -> ms_platform::Result<()> {
        self.0
            .pointer
            .lock()
            .unwrap()
            .push(PointerCall::Button(down));
        Ok(())
    }

    fn scroll(&mut self, _: f64, _: f64, _: bool) -> ms_platform::Result<()> {
        Ok(())
    }

    fn release_all(&mut self) -> ms_platform::Result<()> {
        self.0.record("release");
        Ok(())
    }
}

struct FakeScreen(Arc<FakeState>);

impl ScreenInfo for FakeScreen {
    fn virtual_screen(&mut self) -> ms_platform::Result<VirtualScreen> {
        Ok(VirtualScreen {
            rect: Rect {
                x: 0.0,
                y: 0.0,
                w: self.0.screen_width.load(Ordering::Acquire) as f64,
                h: 600.0,
            },
            scale: 1.0,
        })
    }

    fn keyboard_layout(&mut self) -> ms_platform::Result<String> {
        Ok("test-layout".into())
    }
}

#[derive(Clone)]
struct FakePlatform(Arc<FakeState>);

impl Platform for FakePlatform {
    fn name(&self) -> &'static str {
        "test"
    }
    fn input_capture(&self) -> ms_platform::Result<Box<dyn InputCapture>> {
        Ok(Box::new(FakeCapture(self.0.clone())))
    }
    fn input_inject(&self) -> ms_platform::Result<Box<dyn InputInject>> {
        Ok(Box::new(FakeInject(self.0.clone())))
    }
    fn clipboard(&self) -> ms_platform::Result<Box<dyn ClipboardAccess>> {
        panic!("no_clipboard 会话不可访问系统剪贴板")
    }
    fn screen_info(&self) -> ms_platform::Result<Box<dyn ScreenInfo>> {
        Ok(Box::new(FakeScreen(self.0.clone())))
    }
    fn autostart(&self) -> ms_platform::Result<Box<dyn Autostart>> {
        Err(PlatformError::Unimplemented("test autostart"))
    }
    fn secure_store(&self) -> ms_platform::Result<Box<dyn SecureStore>> {
        Err(PlatformError::Unimplemented("test secure store"))
    }
    fn has_input_permission(&self) -> bool {
        self.0.permission.load(Ordering::Acquire)
    }
}

async fn until(mut ready: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while !ready() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("假平台会话应在2秒内进入预期状态");
}

struct Session {
    _own_ep: Endpoint,
    _peer_ep: Endpoint,
    own: Conn,
    peer: Conn,
    state: Arc<FakeState>,
    status: Arc<ConnStatus>,
    config: Arc<Mutex<Config>>,
    running: Arc<AtomicBool>,
    commands: mpsc::UnboundedSender<Msg>,
    task: JoinHandle<Result<(), String>>,
    peer_task: JoinHandle<()>,
    /// 假对端从可靠流收到的消息编号，按到达顺序。
    peer_received: Arc<Mutex<Vec<u8>>>,
}

impl Session {
    /// 对端为旧版（ALPN v1）：全部输入走可靠流、每轮序号从 1 开始。
    async fn start() -> Self {
        Self::start_with(false).await
    }

    /// `datagrams`：对端为新版，协商移动数据报（序号跨轮次连续）。
    async fn start_with(datagrams: bool) -> Self {
        Self::start_on(Arc::new(ConnStatus::new()), datagrams, |_| {}).await
    }

    /// `status` 接着上一轮会话的用；`tune` 改这一轮的设置。
    async fn start_on(
        status: Arc<ConnStatus>,
        datagrams: bool,
        tune: impl FnOnce(&mut Config),
    ) -> Self {
        let own_ep = Endpoint::new(
            "127.0.0.1:0".parse().unwrap(),
            &Identity::generate().unwrap(),
        )
        .unwrap();
        let peer_identity = Identity::generate().unwrap();
        let peer_ep = if datagrams {
            Endpoint::new("127.0.0.1:0".parse().unwrap(), &peer_identity)
        } else {
            Endpoint::new_legacy_v1("127.0.0.1:0".parse().unwrap(), &peer_identity)
        }
        .unwrap();
        let (own, peer) = tokio::join!(
            own_ep.connect(peer_ep.local_addr().unwrap()),
            peer_ep.accept()
        );
        let own = own.unwrap();
        let peer = peer.unwrap().unwrap();
        let (commands, mut messages) = mpsc::unbounded_channel::<Msg>();
        let responding = commands.clone();
        let peer_connection = peer.clone();
        let peer_received = Arc::new(Mutex::new(Vec::new()));
        let received_log = peer_received.clone();
        let peer_task = tokio::spawn(async move {
            let mut sender = peer_connection.open_msg_stream().await.unwrap();
            sender
                .send(&Msg::ScreenInfo(ms_proto::ScreenInfo {
                    virtual_rect: ms_proto::Rect {
                        x: 0.0,
                        y: 0.0,
                        w: 800.0,
                        h: 600.0,
                    },
                    scale: 1.0,
                }))
                .await
                .unwrap();
            let mut receiver = peer_connection.accept_msg_stream().await.unwrap();
            // 独立读任务持有 recv future，不因测试命令或心跳定时器取消半帧读取。
            let reader = tokio::spawn(async move {
                while let Ok(Some(message)) = receiver.recv().await {
                    received_log.lock().unwrap().push(message.msg_type());
                    if let Msg::Ping(ping) = message {
                        let _ = responding.send(Msg::Pong(Pong {
                            seq: ping.seq,
                            t0: ping.t0,
                        }));
                    }
                }
            });
            loop {
                tokio::select! {
                    _ = peer_connection.wait_closed() => break,
                    Some(message) = messages.recv() => {
                        if sender.send(&message).await.is_err() { break; }
                    }
                }
            }
            reader.abort();
            let _ = reader.await;
        });
        let state = FakeState::new();
        let running = Arc::new(AtomicBool::new(true));
        let args = Args {
            no_tray: true,
            no_clipboard: true,
            screen: (800.0, 600.0),
            peer_screen: (800.0, 600.0),
            side: "right".into(),
            ..Args::default()
        };
        let mut config = Config::from_args(&args);
        config.mac_control = true;
        config.shortcuts_enabled = false;
        // 前台应用是问系统要的：跑测试的人正开着全屏窗口，也不能影响结果
        config.auto_lock_fullscreen = false;
        tune(&mut config);
        let config = Arc::new(Mutex::new(config));
        let task = {
            let conn = own.clone();
            let ep = own_ep.clone();
            let state = state.clone();
            let status = status.clone();
            let running = running.clone();
            let config = config.clone();
            tokio::spawn(async move {
                let files_link = Arc::new(crate::xfer::FileLink::new(conn.clone(), None));
                run_session(
                    &conn,
                    &ep,
                    &files_link,
                    &FakePlatform(state),
                    &args,
                    &config,
                    &running,
                    &status,
                    true,
                )
                .await
            })
        };
        until(|| state.started.load(Ordering::Acquire) && status.connected()).await;
        Self {
            _own_ep: own_ep,
            _peer_ep: peer_ep,
            own,
            peer,
            state,
            status,
            config,
            running,
            commands,
            task,
            peer_task,
            peer_received,
        }
    }

    /// 本机的键鼠动了。
    fn local(&self, event: InputEvent) {
        self.state.sink.lock().unwrap().as_mut().unwrap()(event);
    }

    /// 朝对端那条边使劲推一下。
    fn push(&self) {
        self.local(InputEvent::MouseMove {
            dx: 200.0,
            dy: 0.0,
            ax: 799.0,
            ay: 300.0,
        });
    }

    /// 推几下都穿不过去。
    async fn assert_stays(&self, why: &str) {
        for _ in 0..3 {
            self.push();
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(
            self.status.control_state(),
            ms_core::control::ControlState::Local,
            "{why}"
        );
    }

    async fn stop(self) {
        self.running.store(false, Ordering::Release);
        self.finish(None).await;
    }

    async fn grab(&self) {
        self.push();
        until(|| self.status.control_state() == ms_core::control::ControlState::Remote).await;
        assert!(self.state.calls.lock().unwrap().contains(&"grab"));
    }

    async fn finish(self, error: Option<&str>) {
        let result = tokio::time::timeout(Duration::from_secs(3), self.task)
            .await
            .expect("捕获启动后的回退必须有界返回")
            .unwrap();
        match error {
            Some(expected) => assert!(
                result
                    .as_ref()
                    .is_err_and(|message| message.contains(expected)),
                "预期 {expected}，得到 {result:?}"
            ),
            None => assert_eq!(result, Ok(())),
        }
        let calls = self.state.calls.lock().unwrap().clone();
        assert_eq!(calls.first(), Some(&"start"));
        assert!(
            calls.ends_with(&["ungrab", "release", "unconfine", "stop"]),
            "安全清理顺序错误：{calls:?}"
        );
        assert!(
            self.state.sink.lock().unwrap().is_none(),
            "捕获回调必须释放"
        );
        assert!(!self.status.connected());
        assert_eq!(
            self.status.control_state(),
            ms_core::control::ControlState::Local
        );
        tokio::time::timeout(Duration::from_secs(1), self.own.wait_closed())
            .await
            .expect("本端连接应关闭");
        tokio::time::timeout(Duration::from_secs(1), self.peer.wait_closed())
            .await
            .expect("对端也应观察到连接关闭");
        tokio::time::timeout(Duration::from_secs(1), self.peer_task)
            .await
            .expect("假对端任务应退出")
            .unwrap();
    }
}

#[tokio::test]
async fn 会话_真实对端键盘注入失败仍按固定顺序释放并关闭连接() {
    let session = Session::start().await;
    session
        .commands
        .send(Msg::EnterScreen(ms_proto::EnterScreen {
            entry_edge: Edge::Left,
            ratio: 0.5,
        }))
        .unwrap();
    until(|| session.status.control_state() == ms_core::control::ControlState::Controlled).await;
    session.state.fail_key.store(true, Ordering::Release);
    session
        .commands
        .send(Msg::KeyEvent(ms_proto::KeyEvent {
            hid: 0x04,
            down: true,
            shadow: (100.0, 100.0),
        }))
        .unwrap();
    session.finish(Some("输入注入失败")).await;
}

#[tokio::test]
async fn 会话_捕获故障撤权和暂停都解除已生效的grab() {
    for reason in ["capture", "permission", "stop"] {
        let session = Session::start().await;
        session.grab().await;
        let error = match reason {
            "capture" => {
                session.state.health_failed.store(true, Ordering::Release);
                Some("捕获已停止")
            }
            "permission" => {
                session.state.permission.store(false, Ordering::Release);
                Some("权限已撤销")
            }
            _ => {
                session.running.store(false, Ordering::Release);
                None
            }
        };
        session.finish(error).await;
    }
}

#[tokio::test]
async fn 会话_显示器变化时退出旧坐标会话并释放输入() {
    let session = Session::start().await;
    session.grab().await;
    session.state.screen_width.store(1024, Ordering::Release);
    // 手机连入时屏幕会连着变几次，先等它稳定
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(session.status.connected(), "刚变就断开了");
    tokio::time::timeout(Duration::from_secs(8), async {
        while !session.task.is_finished() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("稳定后应当重连");
    assert!(
        session.status.screen_changed_at().is_some(),
        "下一轮会话要知道屏幕刚变过"
    );
    session.finish(Some("显示器排列或分辨率已变化")).await;
}

#[tokio::test]
async fn 会话_屏幕刚变过又变_多等一会儿再断开() {
    let status = Arc::new(ConnStatus::new());
    // 上一轮会话刚因为屏幕变化断开
    status.set_screen_changed_at(Some(std::time::Instant::now()));
    let session = Session::start_on(status.clone(), false, |_| {}).await;
    session.state.screen_width.store(1024, Ordering::Release);
    tokio::time::sleep(Duration::from_millis(3700)).await;
    assert!(status.connected(), "多半还会再变，不该这么快又断开");
    session.stop().await;
}

#[tokio::test]
async fn 会话_手机连入时收回控制并暂停穿屏_断开后恢复() {
    let session = Session::start().await;
    session.grab().await;
    session.status.set_phone_remote(true);
    until(|| session.status.local_locked()).await;
    assert_eq!(
        session.status.control_state(),
        ms_core::control::ControlState::Local,
        "正控制对端就先收回来"
    );
    assert_eq!(session.status.auto_lock_cause(), Some(Cause::Phone));
    let release = Msg::ReleaseAll(ms_proto::ReleaseAll {}).msg_type();
    until(|| session.peer_received.lock().unwrap().contains(&release)).await;
    // 手机屏排在主屏旁边，在它上面怎么滑都不算往外推；真在主屏边上推才说明原因
    for _ in 0..10 {
        session.local(InputEvent::MouseMove {
            dx: 50.0,
            dy: 0.0,
            ax: 1000.0,
            ay: 300.0,
        });
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(session.status.take_blocked_crossing(), None);
    session.assert_stays("手机连着").await;
    assert_eq!(
        session.status.take_blocked_crossing(),
        Some(ms_core::engine::BlockedCrossing::Locked)
    );
    session.status.set_phone_remote(false);
    until(|| !session.status.local_locked()).await;
    assert_eq!(session.status.auto_lock_cause(), None);
    session.grab().await;
    session.stop().await;
}

#[tokio::test]
async fn 会话_手机连着时用户解锁_重连后仍不锁() {
    let status = Arc::new(ConnStatus::new());
    status.set_phone_remote(true);
    let start = || Session::start_on(status.clone(), false, |_| {});
    // 没解锁过：手机连着时换一轮会话，要接着锁
    for _ in 0..2 {
        let session = start().await;
        until(|| status.local_locked()).await;
        session.stop().await;
    }
    let session = start().await;
    until(|| status.local_locked()).await;
    status.request_local_lock(false);
    until(|| !status.local_locked()).await;
    session.grab().await;
    session.stop().await;
    let session = start().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!status.local_locked(), "用户已经说了不要锁");
    session.grab().await;
    // 手机走了再来，是新的一次
    status.set_phone_remote(false);
    tokio::time::sleep(Duration::from_millis(200)).await;
    status.set_phone_remote(true);
    until(|| status.local_locked()).await;
    session.stop().await;
}

#[tokio::test]
async fn 会话_手机连着时按快捷键解锁_同样算数() {
    let status = Arc::new(ConnStatus::new());
    status.set_phone_remote(true);
    let session = Session::start_on(status.clone(), false, |c| c.shortcuts_enabled = true).await;
    until(|| status.local_locked()).await;
    let lock = session.config.lock().unwrap().lock_shortcut.binding();
    let modifiers = [
        (lock.ctrl, 0xE0),
        (lock.shift, 0xE1),
        (lock.alt, 0xE2),
        (lock.meta, 0xE3),
    ];
    let keys: Vec<u16> = modifiers
        .into_iter()
        .filter_map(|(used, hid)| used.then_some(hid))
        .chain([lock.key])
        .collect();
    for down in [true, false] {
        for &key in &keys {
            session.local(InputEvent::Key {
                key: HidKey(key),
                down,
            });
        }
    }
    until(|| !status.local_locked()).await;
    session.stop().await;
    let session = Session::start_on(status.clone(), false, |_| {}).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!status.local_locked(), "重连后不能又锁上");
    session.grab().await;
    session.stop().await;
}

#[tokio::test]
async fn 会话_用户自己锁上的_手机走了也不解开() {
    let session = Session::start().await;
    let status = session.status.clone();
    status.request_local_lock(true);
    until(|| status.local_locked()).await;
    status.set_phone_remote(true);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        status.auto_lock_cause(),
        None,
        "说成「手机断开后自动恢复」就不对了"
    );
    status.set_phone_remote(false);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(status.local_locked());
    session.assert_stays("还锁着").await;
    session.stop().await;
}

#[tokio::test]
async fn 会话_手机连着时改设置_仍锁着且不算手动锁定() {
    let status = Arc::new(ConnStatus::new());
    status.set_phone_remote(true);
    let session = Session::start_on(status.clone(), false, |_| {}).await;
    until(|| status.local_locked()).await;
    session.config.lock().unwrap().display_offset = 0.25;
    // 设置每秒看一次
    tokio::time::sleep(Duration::from_millis(1300)).await;
    session.assert_stays("手机连着").await;
    assert_eq!(status.auto_lock_cause(), Some(Cause::Phone));
    status.set_phone_remote(false);
    until(|| !status.local_locked()).await;
    session.grab().await;
    session.stop().await;
}

#[tokio::test]
async fn 会话_移动洪流保持点击落点且不穿越离开与重入边界() {
    let session = Session::start().await;
    let enter = Msg::EnterScreen(ms_proto::EnterScreen {
        entry_edge: Edge::Left,
        ratio: 0.5,
    });
    session.commands.send(enter.clone()).unwrap();
    until(|| session.status.control_state() == ms_core::control::ControlState::Controlled).await;
    for seq in 1..=130 {
        session
            .commands
            .send(Msg::MouseMove(ms_proto::MouseMove {
                seq,
                x: seq as f32,
                y: 40.0,
            }))
            .unwrap();
    }
    session
        .commands
        .send(Msg::MouseButton(ms_proto::MouseButton {
            btn: 0,
            down: true,
            shadow: (130.0, 40.0),
        }))
        .unwrap();
    session
        .commands
        .send(Msg::MouseButton(ms_proto::MouseButton {
            btn: 0,
            down: false,
            shadow: (130.0, 40.0),
        }))
        .unwrap();
    session
        .commands
        .send(Msg::LeaveScreen(ms_proto::LeaveScreen {}))
        .unwrap();
    session
        .commands
        .send(Msg::MouseMove(ms_proto::MouseMove {
            seq: 131,
            x: 700.0,
            y: 40.0,
        }))
        .unwrap();
    session.commands.send(enter).unwrap();
    session
        .commands
        .send(Msg::MouseMove(ms_proto::MouseMove {
            seq: 1,
            x: 33.0,
            y: 10.0,
        }))
        .unwrap();
    until(|| session.state.pointer.lock().unwrap().last() == Some(&PointerCall::Move(33.0, 10.0)))
        .await;
    let calls = session.state.pointer.lock().unwrap().clone();
    let down = calls
        .iter()
        .position(|call| *call == PointerCall::Button(true))
        .unwrap();
    assert_eq!(
        calls[down - 1],
        PointerCall::Move(130.0, 40.0),
        "按下前必须位于最后影子位置"
    );
    assert!(
        !calls.contains(&PointerCall::Move(700.0, 40.0)),
        "Leave之后的旧移动不得注入"
    );
    assert_eq!(
        calls
            .iter()
            .filter(|call| matches!(call, PointerCall::Warp(..)))
            .count(),
        2,
        "每次入屏保持显式定位"
    );
    session.running.store(false, Ordering::Release);
    session.finish(None).await;
}

#[tokio::test]
async fn 会话_新版对端移动走数据报_点击落点正确且迟到旧帧被丢弃() {
    let session = Session::start_with(true).await;
    assert!(session.own.motion_datagrams() && session.peer.motion_datagrams());
    let enter = Msg::EnterScreen(ms_proto::EnterScreen {
        entry_edge: Edge::Left,
        ratio: 0.5,
    });
    session.commands.send(enter.clone()).unwrap();
    until(|| session.status.control_state() == ms_core::control::ControlState::Controlled).await;
    let datagram = |seq: u32, x: f32, y: f32| {
        session
            .peer
            .send_datagram(&Msg::MouseMove(ms_proto::MouseMove { seq, x, y }))
            .unwrap();
    };
    for seq in 1..=40 {
        datagram(seq, seq as f32, 40.0);
    }
    until(|| session.state.pointer.lock().unwrap().last() == Some(&PointerCall::Move(40.0, 40.0)))
        .await;
    // 点击经可靠流到达：注入前先移到影子位置。
    for down in [true, false] {
        session
            .commands
            .send(Msg::MouseButton(ms_proto::MouseButton {
                btn: 0,
                down,
                shadow: (55.0, 41.0),
            }))
            .unwrap();
    }
    session
        .commands
        .send(Msg::LeaveScreen(ms_proto::LeaveScreen {}))
        .unwrap();
    session.commands.send(enter).unwrap();
    // 等第二次入屏定位真正执行（数据报可能先于可靠流上的 EnterScreen 到达而被忽略）。
    until(|| {
        session
            .state
            .pointer
            .lock()
            .unwrap()
            .iter()
            .filter(|call| matches!(call, PointerCall::Warp(..)))
            .count()
            == 2
    })
    .await;
    // 新一轮序号延续（41 起）；随后迟到的上一轮旧帧必须丢弃。
    datagram(41, 300.0, 300.0);
    until(|| {
        session.state.pointer.lock().unwrap().last() == Some(&PointerCall::Move(300.0, 300.0))
    })
    .await;
    datagram(39, 700.0, 40.0);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let calls = session.state.pointer.lock().unwrap().clone();
    let down = calls
        .iter()
        .position(|call| *call == PointerCall::Button(true))
        .unwrap();
    assert_eq!(calls[down - 1], PointerCall::Move(55.0, 41.0));
    assert!(
        !calls.contains(&PointerCall::Move(700.0, 40.0)),
        "迟到的上一轮数据报不得把光标拉回"
    );
    session.running.store(false, Ordering::Release);
    session.finish(None).await;
}

#[tokio::test]
async fn 会话_v10对端带时间戳的移动经数据报和可靠流都能注入() {
    let session = Session::start_with(true).await;
    assert!(session.own.move_stamps() && session.peer.move_stamps());
    session
        .commands
        .send(Msg::EnterScreen(ms_proto::EnterScreen {
            entry_edge: Edge::Left,
            ratio: 0.5,
        }))
        .unwrap();
    until(|| session.status.control_state() == ms_core::control::ControlState::Controlled).await;
    let stamped = |seq: u32, x: f32| {
        Msg::from(ms_proto::MouseMoveStamped {
            seq,
            x,
            y: 40.0,
            sent_us: seq * 1_000,
        })
    };
    for seq in 1..=20 {
        session
            .peer
            .send_datagram(&stamped(seq, seq as f32))
            .unwrap();
    }
    until(|| session.state.pointer.lock().unwrap().last() == Some(&PointerCall::Move(20.0, 40.0)))
        .await;
    // 可靠流上的带时间戳移动（拖动或兜底路径）同样还原为普通移动。
    session.commands.send(stamped(21, 300.0)).unwrap();
    until(|| session.state.pointer.lock().unwrap().last() == Some(&PointerCall::Move(300.0, 40.0)))
        .await;
    session.running.store(false, Ordering::Release);
    session.finish(None).await;
}

#[tokio::test]
async fn 会话_v3对端互发机型_本端记录对端机型() {
    let session = Session::start_with(true).await;
    assert!(session.own.protocol_version() >= 3, "新版之间至少协商到 v3");
    assert!(session.own.device_info() && session.peer.device_info());
    until(|| {
        session.peer_received.lock().unwrap().contains(
            &Msg::from(ms_proto::DeviceInfo {
                form: 0,
                model: String::new(),
            })
            .msg_type(),
        )
    })
    .await;
    let peer_fp = session.own.peer_fingerprint().expect("双向证书");
    session
        .commands
        .send(Msg::DeviceInfo(ms_proto::DeviceInfo {
            form: 1,
            model: "ThinkPad X1 Carbon".into(),
        }))
        .unwrap();
    until(|| session.status.peer_model(peer_fp).is_some()).await;
    let model = session.status.peer_model(peer_fp).unwrap();
    assert_eq!(model.name, "ThinkPad X1 Carbon");
    assert_eq!(model.form, crate::device_model::DeviceForm::Laptop);
    assert!(
        session.status.peer_model([0; 32]).is_none(),
        "机型只对应发来它的设备"
    );
    session.running.store(false, Ordering::Release);
    session.finish(None).await;
}

#[tokio::test]
async fn 会话_v1对端不会收到机型消息() {
    let session = Session::start().await;
    assert_eq!(session.own.protocol_version(), 1);
    assert!(!session.own.device_info());
    // 心跳 Ping 到达说明握手后的消息已开始流动，此时仍不应出现 DeviceInfo。
    until(|| {
        session
            .peer_received
            .lock()
            .unwrap()
            .contains(&Msg::from(Ping { seq: 0, t0: 0 }).msg_type())
    })
    .await;
    let device_info = Msg::from(ms_proto::DeviceInfo {
        form: 0,
        model: String::new(),
    })
    .msg_type();
    assert!(!session.peer_received.lock().unwrap().contains(&device_info));
    let device_name = Msg::from(ms_proto::DeviceName {
        name: String::new(),
        yours: false,
    })
    .msg_type();
    assert!(!session.peer_received.lock().unwrap().contains(&device_name));
    session.running.store(false, Ordering::Release);
    session.finish(None).await;
}

#[tokio::test]
async fn 会话_v4对端互通名称_连接时报名_收到改名交给界面_排队的改名随心跳发出() {
    let session = Session::start_with(true).await;
    assert!(session.own.name_sync() && session.peer.name_sync());
    let name_code = Msg::from(ms_proto::DeviceName {
        name: String::new(),
        yours: false,
    })
    .msg_type();
    let count_names = || {
        session
            .peer_received
            .lock()
            .unwrap()
            .iter()
            .filter(|code| **code == name_code)
            .count()
    };
    // 连接时报上本机名字。
    until(|| count_names() >= 1).await;
    let peer_fp = session.own.peer_fingerprint().expect("双向证书");
    // 对方报来自己的名字（含控制字符与超长部分会被清洗）。
    session
        .commands
        .send(Msg::DeviceName(ms_proto::DeviceName {
            name: format!("游戏本\u{7}{}", "x".repeat(80)),
            yours: false,
        }))
        .unwrap();
    // 对方给本机改名。
    session
        .commands
        .send(Msg::DeviceName(ms_proto::DeviceName {
            name: "书房 Mac".into(),
            yours: true,
        }))
        .unwrap();
    let mut reported = None;
    let mut renamed = None;
    tokio::time::timeout(Duration::from_secs(3), async {
        while reported.is_none() || renamed.is_none() {
            if let Some(value) = session.status.take_peer_reported_name() {
                reported = Some(value);
            }
            if let Some(value) = session.status.take_local_rename() {
                renamed = Some(value);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("名称同步应在 3 秒内送达界面");
    let (fp, name) = reported.unwrap();
    assert_eq!(fp, peer_fp);
    assert!(name.starts_with("游戏本x"));
    assert_eq!(name.chars().count(), crate::devices::DEVICE_NAME_MAX);
    assert_eq!(renamed.as_deref(), Some("书房 Mac"));
    // 界面排队的改名随下一次心跳发出。
    session.status.queue_name(ms_proto::DeviceName {
        name: "客厅电脑".into(),
        yours: true,
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        while count_names() < 2 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("排队的改名应随心跳发出");
    session.running.store(false, Ordering::Release);
    session.finish(None).await;
}
