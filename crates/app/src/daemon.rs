//! 守护进程主循环（DEVELOPMENT.md §5.1）：发现/连接 → 配对 → 捕获→engine→网络→注入。
//!
//! 身份与信任列表持久化到配置目录文件（cert.der/key.der/trust.json，私钥设 0600）；
//! 已信任对端免核对配对码；图形界面首次配对需人工确认，headless 保留 TOFU。
//! 已配对后陌生指纹拒连（验收标准 6，T-703）；可从界面解除配对。屏幕尺寸经 CLI/配置。

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use ms_core::engine::{EdgeConfig, Engine, EngineOut};
use ms_core::input_map::{ModifierMode, Shortcut};
use ms_net::quic::{Conn, MsgSendStream};
use ms_net::{
    Backoff, DisconnectReason, Endpoint, FilesEndpoint, HeartbeatTracker, Identity, TrustStore,
};
use ms_platform::{ClipboardAccess, InputCapture, InputEvent, InputInject, Platform, Rect};
use ms_proto::{Edge, Layout, Msg, Ping, Pong};

use crate::cli::Args;
use crate::clip;
use crate::config::{Config, DEFAULT_PEER_PORT, normalize_peer_address};
use crate::input_metrics::{LatencyHistogram, MotionGaps, OneWayDelay};
use crate::input_transport::{InputReceiver, split_stamp};
use crate::session_safety;
use crate::status::{ConnStatus, ConnectionPhase, PairingRequest};
use crate::transfers;
use crate::xfer;

/// 引擎相关的「可实时调整」设置（设置界面改动后无需重启互控即生效）。
#[derive(Clone, Copy, PartialEq, Debug)]
struct LiveSettings {
    side: Edge,
    no_takeover: bool,
    invert_scroll: bool,
    scroll_speed: f64,
    swap_modifiers: bool,
    smooth_scroll: bool,
    edge_push: f64,
    return_push: f64,
    shortcuts: Option<(Shortcut, Shortcut)>,
    capsule_shortcut: Option<Shortcut>,
    display_offset: f64,
    physical_align: bool,
    physical_align_pos: f64,
}

/// 本机操作系统（线路编号 ms_proto::OS_*）。
pub const LOCAL_OS: u8 = if cfg!(target_os = "macos") {
    ms_proto::OS_MACOS
} else if cfg!(target_os = "windows") {
    ms_proto::OS_WINDOWS
} else {
    ms_proto::OS_LINUX
};

impl LiveSettings {
    /// 从共享配置取一份快照（方位非法时回退 Right）。`peer_os` 为对端报告的系统
    /// （v9+；未知为 None，行为与旧版一致）。
    fn from_config(cfg: &Arc<Mutex<Config>>, peer_os: Option<u8>) -> Self {
        let c = cfg.lock().unwrap_or_else(|e| e.into_inner());
        let same_os = peer_os == Some(LOCAL_OS);
        Self {
            side: parse_side(&c.side).unwrap_or(Edge::Right),
            // Mac 与 Windows 搭配时保持旧默认（Mac 从属，用户显式打开 mac_control 才能发起）；
            // 两台 Mac 互连时没有 Windows 作主控，两端都可发起。
            no_takeover: (cfg!(target_os = "macos") && !c.mac_control && !same_os) || c.no_takeover,
            invert_scroll: c.invert_scroll,
            scroll_speed: crate::config::normalize_scroll_speed(c.scroll_speed),
            // 按功能交换 Ctrl/Command 只对跨系统有意义；同系统时两端键位本就一致。
            swap_modifiers: c.swap_modifiers && !same_os,
            smooth_scroll: c.smooth_scroll,
            edge_push: c.edge_push,
            return_push: c.return_push,
            shortcuts: c
                .shortcuts_enabled
                .then_some((c.switch_shortcut.binding(), c.lock_shortcut.binding())),
            capsule_shortcut: (c.shortcuts_enabled
                && c.capsule_mode != crate::config::CapsuleMode::Off)
                .then_some(c.capsule_shortcut.binding()),
            display_offset: c.display_offset,
            physical_align: c.physical_align,
            physical_align_pos: ms_core::physical::normalize_align(c.physical_align_pos),
        }
    }

    /// 应用到引擎（方位/从属/滚轮/修饰键映射）。
    fn apply(&self, engine: &mut Engine) {
        engine.set_shortcuts(self.shortcuts);
        engine.set_display_offset(self.display_offset);
        engine.set_physical_align(self.physical_align);
        engine.set_physical_align_pos(self.physical_align_pos);
        engine.set_layout(Layout {
            peer_position: self.side,
        });
        engine.set_can_initiate(!self.no_takeover);
        engine.set_invert_scroll(self.invert_scroll);
        engine.set_scroll_speed(self.scroll_speed);
        engine.set_edge_push(self.edge_push);
        engine.set_return_push(self.return_push);
        engine.set_modifier_mode(if self.swap_modifiers {
            ModifierMode::SwapCtrlGui
        } else {
            ModifierMode::Position
        });
    }
}

/// 读本机各显示器的像素矩形与毫米尺寸并逐块记日志（F-1067）。读不到的显示器毫米为 0。
fn own_physical_monitors<P: Platform>(platform: &P) -> Vec<ms_core::physical::Monitor> {
    let monitors = platform
        .screen_info()
        .map(|mut screen| screen.monitors_physical())
        .unwrap_or_default();
    if monitors.is_empty() {
        tracing::info!(target: "mouseshare::app", "本机未提供显示器物理尺寸，穿屏按比例换算");
    }
    monitors
        .into_iter()
        .map(|m| {
            let plausible =
                ms_core::physical::plausible_mm(m.rect.w, m.rect.h, m.width_mm, m.height_mm);
            tracing::info!(
                target: "mouseshare::app",
                rect = ?m.rect, width_mm = m.width_mm, height_mm = m.height_mm,
                source = %m.source, plausible,
                "本机显示器物理尺寸"
            );
            ms_core::physical::Monitor {
                rect: m.rect,
                width_mm: m.width_mm,
                height_mm: m.height_mm,
            }
        })
        .collect()
}

/// 穿屏换算方式变化时更新界面状态并记一行日志（F-1067）。对端版本不支持时单独标明。
fn report_crossing_mode(
    engine: &Engine,
    conn: &Conn,
    status: &ConnStatus,
    shown: &mut Option<ms_core::physical::CrossingMode>,
) {
    use ms_core::physical::CrossingMode;
    let mode = match engine.crossing_mode() {
        CrossingMode::Ratio {
            reason: "对端尺寸未知",
        } if !conn.display_physical() => CrossingMode::Ratio {
            reason: "对端版本较旧",
        },
        mode => mode,
    };
    if *shown != Some(mode) {
        tracing::info!(target: "mouseshare::app", ?mode, "穿屏换算");
        status.set_crossing_mode(Some(mode));
        *shown = Some(mode);
    }
    // 空间排列按比例画与参考线用的几何（方位等设置变化时也经此刷新）。
    status.set_physical_layout(engine.layout_snapshot().map(|s| (s, conn.align_guide())));
}

fn make_platform() -> impl Platform + Clone + Send + 'static {
    #[cfg(target_os = "macos")]
    {
        ms_platform_macos::MacPlatform::new()
    }
    #[cfg(target_os = "windows")]
    {
        ms_platform_windows::WinPlatform::new()
    }
}

/// 输入授权是否就绪（供设置界面引导页查询，FR-803）。
pub fn input_permission_granted() -> bool {
    make_platform().has_input_permission()
}

/// 引导用户开启输入授权（打开系统设置页等）。
pub fn open_input_permission_settings() {
    make_platform().open_input_permission_settings();
}

/// 查询当前前台应用名与是否处于全屏独占态（用于 Phase 1 自动防误触锁定）。
fn foreground_app_state() -> (Option<String>, bool) {
    #[cfg(target_os = "macos")]
    {
        ms_platform_macos::window::foreground_app_state()
    }
    #[cfg(target_os = "windows")]
    {
        ms_platform_windows::window::foreground_app_state()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        (None, false)
    }
}

/// 纯函数：根据前台应用名与全屏标志，判断是否命中自动防误触锁定并返回提示原因。
fn match_auto_lock(
    app_name: Option<&str>,
    fullscreen: bool,
    auto_fullscreen: bool,
    rules: &[String],
) -> Option<String> {
    if let Some(name) = app_name {
        let lower = name.to_lowercase();
        for rule in rules {
            let trimmed = rule.trim();
            if !trimmed.is_empty() && lower.contains(&trimmed.to_lowercase()) {
                return Some(format!("前台应用「{name}」触发自动锁定"));
            }
        }
    }
    if auto_fullscreen && fullscreen {
        return Some(match app_name {
            Some(name) if !name.trim().is_empty() => format!("「{name}」全屏中，已自动锁在本机"),
            _ => "检测到全屏场景，已自动锁在本机".into(),
        });
    }
    None
}

/// 把一条内容写回系统剪贴板（供设置窗剪贴板历史「回填」使用，T-808）。
pub fn write_clipboard(content: &ms_platform::ClipboardContent) -> Result<(), String> {
    let mut c = make_platform().clipboard().map_err(|e| e.to_string())?;
    c.write(content).map_err(|e| e.to_string())
}

/// 一键直贴：写入系统剪贴板（可选纯文本），并在短延迟后向当前前台窗口注入 Cmd+V / Ctrl+V。
/// 返回 `Ok(true)` 表示已触发自动粘贴；返回 `Ok(false)` 表示无辅助功能权限，已降级为仅复制。
pub fn paste_clipboard(
    content: &ms_platform::ClipboardContent,
    plain_text: bool,
) -> Result<bool, String> {
    let payload = if plain_text {
        match content {
            ms_platform::ClipboardContent::Html(h) => {
                ms_platform::ClipboardContent::Text(ms_platform::html_to_text(h))
            }
            other => other.clone(),
        }
    } else {
        content.clone()
    };
    write_clipboard(&payload)?;
    if !input_permission_granted() {
        return Ok(false);
    }
    std::thread::spawn(|| {
        // 等快捷胶囊收起、系统把键盘焦点自然交回原前台窗口后再触发粘贴。
        std::thread::sleep(std::time::Duration::from_millis(90));
        let Ok(mut inject) = make_platform().input_inject() else {
            return;
        };
        let modifier = if cfg!(target_os = "macos") {
            ms_platform::HidKey(0xE3) // Left GUI (Command)
        } else {
            ms_platform::HidKey(0xE0) // Left Ctrl
        };
        let v_key = ms_platform::HidKey(0x19); // 'V'
        let seq = [
            (modifier, true),
            (v_key, true),
            (v_key, false),
            (modifier, false),
        ];
        for (key, down) in seq {
            if inject.key(key, down).is_err() {
                let _ = inject.release_all();
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(12));
        }
    });
    Ok(true)
}

fn parse_side(s: &str) -> Result<Edge, String> {
    match s {
        "right" => Ok(Edge::Right),
        "left" => Ok(Edge::Left),
        "top" => Ok(Edge::Top),
        "bottom" => Ok(Edge::Bottom),
        other => Err(format!("无效方位 {other}（应为 right/left/top/bottom）")),
    }
}

/// 同步入口：建运行时跑异步主循环。返回是否正常结束。
pub fn run(args: &Args) -> bool {
    // CLI 直跑：用 CLI 参数构一份共享配置（无设置界面，运行期不变）。
    let config = Arc::new(Mutex::new(Config::from_args(args)));
    let status = Arc::new(ConnStatus::new());
    status.allow_headless_first_pair(args.trust_first_peer);
    run_until(args, config, Arc::new(AtomicBool::new(true)), status)
}

/// 可外部停止的入口：`running` 置 false 时主循环尽快退出（托盘"暂停"用）。
/// `config` 为设置界面共享的实时配置，运行期可改、引擎设置即时生效（无需重启互控）。
/// `status` 由托盘共享，供连接质量显示（FR-606）。
pub fn run_until(
    args: &Args,
    config: Arc<Mutex<Config>>,
    running: Arc<AtomicBool>,
    status: Arc<ConnStatus>,
) -> bool {
    status.set_connected(false);
    status.clear_error();
    // 提前在后台识别本机机型，握手时 DeviceInfo 不必等待。
    crate::device_model::spawn_detect_local();
    // UI 与 CLI 共用此入口：先验证，再创建身份/监听端点，非法地址不能进入重试循环。
    let mut args = args.clone();
    args.connect = match normalize_peer_address(args.connect.as_deref().unwrap_or_default()) {
        Ok(connect) => connect,
        Err(message) => {
            status.set_error(message);
            tracing::warn!(target: "mouseshare::app", "对端地址格式不正确，互控未启动");
            return false;
        }
    };
    args.serve = args.connect.is_none();
    let rt = match tokio::runtime::Runtime::new() {
        Ok(r) => r,
        Err(e) => {
            status.set_error("无法启动连接服务，请退出软件后重新打开。");
            tracing::error!(target: "mouseshare::app", error = %e, "创建运行时失败");
            return false;
        }
    };
    let result = rt.block_on(run_async(&args, &config, running, Arc::clone(&status)));
    // 先停止运行时中的后台传输任务，随后统一写取消终态，避免任务被 drop 后留下永久进度。
    drop(rt);
    transfers::center().cancel_active();
    finish_run(result, &status)
}

/// 所有异步退出路径共用的状态收尾，包括重连退避期间的提前暂停。
fn finish_run(result: Result<(), String>, status: &ConnStatus) -> bool {
    status.set_connected(false);
    match result {
        Ok(()) => {
            status.clear_error();
            status.set_phase(ConnectionPhase::Idle);
            true
        }
        Err(e) => {
            if status.last_error().is_none() {
                status.set_error(
                    "连接服务启动失败，请退出软件后重新打开，并确认 Mac 已授予辅助功能权限。",
                );
            }
            tracing::error!(target: "mouseshare::app", error = %e, "守护进程退出");
            false
        }
    }
}

/// 应用配置目录（mac `~/Library/Application Support/FesilentMouse` / win `%APPDATA%\MouseShare`）。
fn data_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join("Library/Application Support/FesilentMouse"))
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("FesilentMouse"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

/// 解除本应用已保存的配对，不重置证书身份。调用方须先停止并等待当前守护线程退出。
pub fn forget_paired_devices() -> Result<(), String> {
    let path = data_dir()
        .ok_or_else(|| "无法定位软件配置目录，请检查当前用户环境。".to_owned())?
        .join("trust.json");
    clear_trust_file(&path)
}

pub fn forget_device(fingerprint: &[u8; 32]) -> Result<(), String> {
    let path = data_dir().ok_or("无法确定配置目录")?.join("trust.json");
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err("无法读取配对记录。".into()),
    };
    let mut trust: TrustStore =
        serde_json::from_slice(&bytes).map_err(|_| "配对记录损坏，请使用忘记全部设备恢复。")?;
    trust.revoke(fingerprint);
    write_private(&path, &trust.to_bytes()).map_err(|_| "无法保存配对记录。".into())
}

fn clear_trust_file(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("无法解除配对，请确认当前用户可以写入软件的配置目录。".to_owned()),
    }
}

/// 原子写入私密文件：同目录临时文件在创建时即为 0600（unix），完整写入并落盘后再重命名替换。
/// 中途失败或退出只会留下旧文件；Windows 上 `rename` 同样覆盖已有目标（MOVEFILE_REPLACE_EXISTING）。
fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let Some(name) = path.file_name() else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "私密文件路径缺少文件名",
        ));
    };
    let mut temporary_name = name.to_os_string();
    temporary_name.push(".tmp");
    let temporary = path.with_file_name(temporary_name);
    // 清掉上次残留的临时文件，确保下面以 create_new 新建、权限在创建瞬间生效。
    match std::fs::remove_file(&temporary) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let written = options.open(&temporary).and_then(|mut file| {
        file.write_all(data)?;
        file.sync_all()
    });
    if let Err(error) = written.and_then(|()| std::fs::rename(&temporary, path)) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    #[cfg(unix)]
    if let Some(parent) = path.parent()
        && let Ok(directory) = std::fs::File::open(parent)
    {
        // 目录项落盘为尽力而为：部分文件系统不支持对目录 fsync。
        let _ = directory.sync_all();
    }
    Ok(())
}

/// 从配置目录读本机身份（DER 文件）；无则生成并保存（配对持久化，T-203）。
/// 不用钥匙串（避免密码弹窗），私钥文件设 0600 权限。无配置目录时用临时身份。
fn load_or_create_identity() -> Result<Identity, String> {
    load_or_create_identity_in(data_dir().as_deref())
}

/// 保存失败时明确报错，绝不把未落盘的身份当作已保存（否则重启后对端会把本机当陌生设备）。
fn load_or_create_identity_in(dir: Option<&Path>) -> Result<Identity, String> {
    if let Some(d) = dir
        && let (Ok(c), Ok(k)) = (
            std::fs::read(d.join("cert.der")),
            std::fs::read(d.join("key.der")),
        )
        && !c.is_empty()
        && !k.is_empty()
    {
        tracing::info!(target: "mouseshare::app", "复用已保存的本机身份");
        return Ok(Identity::from_der(c, k));
    }
    let id = Identity::generate().map_err(|e| e.to_string())?;
    let Some(d) = dir else {
        tracing::warn!(target: "mouseshare::app", "无法定位配置目录，使用临时身份（重连需重新核对配对码）");
        return Ok(id);
    };
    std::fs::create_dir_all(d).map_err(|e| format!("创建配置目录失败: {e}"))?;
    // 证书最后落盘：加载要求两者同时存在，先移除旧证书可避免中途退出后「新私钥配旧证书」。
    match std::fs::remove_file(d.join("cert.der")) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("清理旧证书失败: {error}")),
    }
    write_private(&d.join("key.der"), id.key_der())
        .map_err(|e| format!("保存本机私钥失败: {e}"))?;
    write_private(&d.join("cert.der"), id.cert_der())
        .map_err(|e| format!("保存本机证书失败: {e}"))?;
    tracing::info!(target: "mouseshare::app", "已生成并保存本机身份");
    Ok(id)
}

async fn run_async(
    args: &Args,
    config: &Arc<Mutex<Config>>,
    running: Arc<AtomicBool>,
    status: Arc<ConnStatus>,
) -> Result<(), String> {
    let platform = make_platform();
    if !platform.has_input_permission() {
        let message = "请在 Mac 的「系统设置 → 隐私与安全性 → 辅助功能」中勾选本软件，再启用互控。";
        status.set_error(message);
        status.set_phase(ConnectionPhase::PermissionRequired);
        return Err(message.into());
    }
    let port = args.port.unwrap_or(DEFAULT_PEER_PORT);
    let id = load_or_create_identity().inspect_err(|_| {
        status.set_error("无法读取或保存配对身份，请确认当前用户可以写入软件的配置目录。");
    })?;
    config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .devices
        .topology(id.fingerprint())?;
    let bind = SocketAddr::from((
        Ipv4Addr::UNSPECIFIED,
        if args.connect.is_some() { 0 } else { port },
    ));
    let ep = Endpoint::new(bind, &id).map_err(|e| {
        status.set_error("无法打开连接端口，请确认没有重复运行的软件实例，再暂停并重新启用互控。");
        e.to_string()
    })?;
    // 文件专用连接的发起端（低优先级 DSCP）；建不起来时文件仍走主连接。
    let files_ep = match FilesEndpoint::new(SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)), &id) {
        Ok(endpoint) => Some(Arc::new(endpoint)),
        Err(error) => {
            tracing::warn!(target: "mouseshare::app", %error, "文件专用端口不可用，文件改走主连接");
            None
        }
    };
    let trust_path = data_dir().map(|d| d.join("trust.json"));
    // 互控启用期间常驻广播与浏览，界面「附近的设备」和自动连接都读这份结果。
    // 失败（无网卡/多播被拦）不阻止手动直连。
    let local_name = config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .local_display_name();
    let mut nearby = match crate::nearby::NearbyService::start(
        &discovery_id(&id),
        local_name,
        args.connect.is_none().then_some(port),
        Arc::clone(&status),
    )
    .await
    {
        Ok(service) => Some(service),
        Err(error) => {
            tracing::warn!(target: "mouseshare::app", %error, "局域网发现不可用，仅支持手动直连");
            None
        }
    };

    // 自动重连循环：会话因断连结束、但仍处「启用」态（running=true）时回到发现/重连，
    // 只有用户暂停（running=false）才真正退出。这样一端暂停不会永久拖垮对端，且 Wi-Fi
    // 抖动后能自愈（endpoint/identity 在循环外复用，避免端口重绑）。
    let mut attempt: u32 = 0;
    let mut backoff = Backoff::new();
    let mut selected_target = config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .devices
        .active_target
        .clone();
    // 已拒绝过的陌生指纹（本次运行内只 warn 一次，重连循环反复撞上时降为 debug 防刷屏）
    let mut rejected_logged: std::collections::HashSet<[u8; 32]> = std::collections::HashSet::new();
    while running.load(Ordering::Acquire) {
        if !platform.has_input_permission() {
            status.set_phase(ConnectionPhase::PermissionRequired);
            return Err("输入权限不足，请授权后重新连接。".into());
        }
        if attempt > 0 {
            let delay = backoff.next_delay();
            status.retry_after(delay);
            tokio::select! {
                _ = tokio::time::sleep(delay) => {},
                _ = wait_for_stop(&running) => return Ok(()),
            }
        }
        attempt += 1;

        let conn = match establish_conn(
            &ep,
            args,
            &id,
            &running,
            &status,
            attempt > 1,
            selected_target.as_deref(),
        )
        .await
        {
            Ok(Some(c)) => c,
            Ok(None) => break, // 发现等待中收到暂停
            Err(e) => {
                if running.load(Ordering::Acquire) {
                    status.set_error("尚未连接。请确认两台电脑在同一局域网、都已启用互控；手动连接时填写对端的 IP，且防火墙允许 UDP 53728。");
                }
                tracing::warn!(target: "mouseshare::app", error = %e, "建立连接失败，将重试");
                continue;
            }
        };
        if let Some(expected) = &selected_target
            && !conn.peer_fingerprint().is_some_and(|fp| {
                ms_core::topology::DeviceId::from_fingerprint(fp).to_string() == *expected
            })
        {
            conn.close();
            status.set_error("连接到的设备身份与所选设备不符，已拒绝；请检查设备地址或重新配对。");
            continue;
        }
        status.set_peer_address(conn.remote_addr().to_string());
        tracing::info!(target: "mouseshare::app", peer = %conn.remote_addr(), "已连接对端");
        let trusted = check_trust(
            &conn,
            &id,
            trust_path.as_deref(),
            &mut rejected_logged,
            &running,
            &status,
        )
        .await;
        let trusted = match trusted {
            Ok(trusted) => trusted,
            Err(error) => {
                conn.close();
                return Err(error);
            }
        };
        if !trusted {
            if !running.load(Ordering::Acquire) {
                conn.close();
                break;
            }
            status.set_error("配对验证未通过。请确认连接的是已配对的电脑，必要时重新配对。");
            conn.close();
            continue;
        }
        // TLS/人工配对期间用户可能已经暂停；不要在停止后启动平台捕获。
        if !running.load(Ordering::Acquire) {
            conn.close();
            break;
        }
        status.set_phase(ConnectionPhase::Connecting);
        status.clear_peer_battery_report();
        if let Some(fp) = conn.peer_fingerprint() {
            status.set_peer_fingerprint(fp);
            // 本轮连接固定认证后的身份，断网不能静默换到另一台已配对电脑。
            if selected_target.is_none() {
                selected_target =
                    Some(ms_core::topology::DeviceId::from_fingerprint(fp).to_string());
            }
        }
        backoff.reset();
        if let Some(service) = nearby.as_mut() {
            service.set_busy(true);
        }

        // Windows：DSCP 不能经 setsockopt（系统忽略），连接建立后把底层 UDP socket 挂到
        // qWAVE QoS flow（EF 优先级，NFR-08/T-708），guard 持有到本次会话结束、重连时对
        // 新连接重挂。macOS/Linux 上 DSCP 已在建 socket 时由 set_tos 生效，无需此步。
        #[cfg(target_os = "windows")]
        let _qos_flow =
            match ms_platform_windows::qos::add_socket_to_flow(ep.raw_socket(), conn.remote_addr())
            {
                Ok(flow) => {
                    tracing::info!(
                        target: "mouseshare::win",
                        flow_id = flow.flow_id(),
                        "已为 QUIC socket 挂上 qWAVE QoS flow(EF/DSCP46)"
                    );
                    Some(flow)
                }
                Err(e) => {
                    tracing::warn!(
                        target: "mouseshare::win",
                        error = %e,
                        "qWAVE QoS 标记失败，连接继续但无 DSCP 优先级"
                    );
                    None
                }
            };

        let priority = conn
            .peer_fingerprint()
            .is_some_and(|fp| id.fingerprint() < fp);
        let files_link = Arc::new(crate::xfer::FileLink::new(conn.clone(), files_ep.clone()));
        match run_session(
            &conn,
            &ep,
            &files_link,
            &platform,
            args,
            config,
            &running,
            &status,
            priority,
        )
        .await
        {
            Err(e) => {
                if running.load(Ordering::Acquire) {
                    status.set_error(e.clone());
                }
                tracing::warn!(target: "mouseshare::app", reason = ?DisconnectReason::QuicError, error = %e, "会话异常，已执行输入回退");
            }
            Ok(()) if running.load(Ordering::Acquire) => {
                status.set_error("连接已中断，正在重连。请确认另一台电脑仍在运行、已启用互控，并且两台电脑仍在同一局域网。");
            }
            Ok(()) => {}
        }
        conn.close(); // 捕获启动前的错误也必须终止旧接收连接。
        if let Some(service) = nearby.as_mut() {
            // 会话期间本机可能被改名：回到发现状态时以新名字广播。
            service.set_name(
                config
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .local_display_name(),
            );
            service.set_busy(false);
        }
        // 网络会话结束后旧传输不应跟随下一次连接继续等待确认。
        transfers::center().cancel_active();
        status.set_connected(false);
        if running.load(Ordering::Acquire) {
            tracing::warn!(target: "mouseshare::app", "连接断开，自动重连中");
        }
    }
    tracing::info!(target: "mouseshare::app", "已退出互控");
    Ok(())
}

/// 建立一条连接：`--connect` 直连，否则 mDNS 自动发现。发现等待期间收到暂停返回 `Ok(None)`。
async fn establish_conn(
    ep: &Endpoint,
    args: &Args,
    id: &Identity,
    running: &Arc<AtomicBool>,
    status: &ConnStatus,
    reconnecting: bool,
    selected_target: Option<&str>,
) -> Result<Option<Conn>, String> {
    status.set_phase(if reconnecting {
        ConnectionPhase::Reconnecting
    } else if args.connect.is_some() {
        ConnectionPhase::Connecting
    } else if cfg!(target_os = "macos") {
        ConnectionPhase::Listening
    } else {
        ConnectionPhase::Discovering
    });
    let port = args.port.unwrap_or(DEFAULT_PEER_PORT);
    if let Some(addr) = &args.connect {
        let sa: SocketAddr = addr
            .parse()
            .map_err(|_| "对端地址格式不正确，请填写 IPv4 或 IPv4:端口。".to_string())?;
        tracing::info!(target: "mouseshare::app", addr = %sa, "手动直连对端");
        status.set_peer_address(sa.to_string());
        return tokio::select! {
            connection = ep.connect(sa) => Ok(Some(connection.map_err(|e| e.to_string())?)),
            _ = wait_for_stop(running) => Ok(None),
        };
    }
    // mDNS 自动发现：常驻广播/浏览由 NearbyService 维护到 status；这里每 300ms 看一次
    // 附近设备快照。device_id 较小的一方主动连接、较大的监听，避免双向连接；同时仍
    // accept（手动 --connect 的对端也能连进来）。正在与他人会话（busy）的设备跳过。
    let own_id = discovery_id(id);
    let known_trust: TrustStore = data_dir()
        .and_then(|p| std::fs::read(p.join("trust.json")).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    tracing::info!(target: "mouseshare::app", port, "监听中，mDNS 自动发现（同网段另一台开着会自动连）");
    let conn = loop {
        let adding = status.adding_device();
        let pair_target = status.pair_target();
        let candidate = status.nearby().into_iter().find(|peer| {
            should_dial(
                peer,
                &own_id,
                adding,
                pair_target.as_deref(),
                selected_target,
                &known_trust,
            )
        });
        if let Some(peer) = candidate
            && let Some(ip) = peer.addrs.first()
        {
            let sa = SocketAddr::new(*ip, peer.port);
            status.set_peer_address(sa.to_string());
            status.set_phase(if reconnecting {
                ConnectionPhase::Reconnecting
            } else {
                ConnectionPhase::Connecting
            });
            tracing::info!(target: "mouseshare::app", name = %peer.name, addr = %sa, "发现对端，连接中");
            let connection = tokio::select! {
                connection = ep.connect(sa) => connection,
                _ = wait_for_stop(running) => return Ok(None),
            };
            break connection.map_err(|e| e.to_string())?;
        }
        tokio::select! {
            accepted = ep.accept() => {
                let conn = accepted.ok_or("endpoint 已关闭")?.map_err(|e| e.to_string())?;
                // 上一轮会话残留的文件专用连接不能当成新的主连接。
                if conn.is_file_link() {
                    conn.close();
                    continue;
                }
                break conn;
            }
            _ = tokio::time::sleep(std::time::Duration::from_millis(300)) => {
                if !running.load(Ordering::Acquire) {
                    tracing::info!(target: "mouseshare::app", "已暂停（发现等待时退出）");
                    return Ok(None);
                }
            }
        }
    };
    Ok(Some(conn))
}

/// 是否主动连接这台附近设备（纯函数，可单测）。
/// - 使用中（busy）或设备号不小于本机的不主动连（对方会来连，避免双向连接）；
/// - 用户点了「配对」：只连那一台未配对设备；
/// - 旧「添加设备」模式：连任意未配对设备；
/// - 平时：已有配对记录时只连已配对设备，不反复撞未配对设备的配对拒绝；
///   全新安装（无配对）仍自动连，进入首次配对核对；
/// - 已选定目标时只连该目标。
fn should_dial(
    peer: &ms_net::PeerInfo,
    own_id: &str,
    adding: bool,
    pair_target: Option<&str>,
    selected_target: Option<&str>,
    trust: &TrustStore,
) -> bool {
    if peer.busy || own_id >= peer.device_id.as_str() {
        return false;
    }
    let known = trust.contains_discovery_id(&peer.device_id);
    let wanted = match pair_target {
        Some(target) => target == peer.device_id && !known,
        None if adding => !known,
        None => known || trust.is_empty(),
    };
    wanted && selected_target.is_none_or(|target| target.starts_with(&peer.device_id))
}

/// 广播用的设备号：身份指纹前 16 字节 hex（≤63 字节符合 DNS label；稳定唯一）。
fn discovery_id(id: &Identity) -> String {
    id.fingerprint()[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

async fn wait_for_stop(running: &AtomicBool) {
    while running.load(Ordering::Acquire) {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

/// 仅用于输入捕获启动之前的握手等待。已启动捕获后的会话必须走安全回退，不能取消
/// 整个 future，否则会跳过解除 grab / release_all / 停捕获的固定顺序。
async fn before_capture_or_stop<T>(
    future: impl std::future::Future<Output = T>,
    running: &AtomicBool,
) -> Option<T> {
    if !running.load(Ordering::Acquire) {
        return None;
    }
    tokio::select! {
        value = future => Some(value),
        _ = wait_for_stop(running) => None,
    }
}

/// 另一端可能仍在90秒SAS确认窗口，给出120秒握手上限；期间随时可暂停。
async fn handshake_step<T>(
    future: impl std::future::Future<Output = T>,
    running: &AtomicBool,
) -> Result<Option<T>, String> {
    tokio::time::timeout(
        std::time::Duration::from_secs(120),
        before_capture_or_stop(future, running),
    )
    .await
    .map_err(|_| "对端未完成连接准备，请确认另一端已核对配对码并启用互控。".into())
}

/// 信任判定（纯函数，可单测）：验收标准 6「未配对设备连接被拒绝」。
/// - 取不到对端指纹（mTLS 异常）→ 拒绝：无法固定身份就不能建会话；
/// - 对端指纹 = 本机指纹 → 放行：TLS 验签已证明对方持有本机私钥，即本机双实例
///   回环调试（--loopback / T-702 浸泡，两实例共享身份文件），无冒充可能；
/// - 信任列表为空（全新安装）→ 进入首次配对（GUI 必须核对两端一致）；
/// - 列表非空且指纹在列 → 放行；
/// - 列表非空且指纹不在列 → 拒绝（SPEC §5 AuthRejected）：已配对后陌生设备不可再
///   TOFU 混入。重新配对需先从设置界面解除本机保存的配对。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrustDecision {
    /// 已在信任列表（或为本机自身身份），放行。
    Trusted,
    /// 全新安装首次配对：TOFU 信任并持久化。
    FirstPair,
    /// 拒绝建会话（陌生指纹 / 无指纹）。
    Rejected,
}

fn decide_trust(
    peer_fp: Option<&[u8; 32]>,
    own_fp: &[u8; 32],
    trust: &TrustStore,
) -> TrustDecision {
    match peer_fp {
        None => TrustDecision::Rejected,
        Some(fp) if fp == own_fp => TrustDecision::Trusted,
        Some(fp) if trust.is_trusted(fp) => TrustDecision::Trusted,
        Some(_) if trust.is_empty() => TrustDecision::FirstPair,
        Some(_) => TrustDecision::Rejected,
    }
}

/// 信任列表：GUI 首次配对在人工确认之前不写入信任文件，也不进入输入会话。
/// CLI/headless 默认拒绝首次自动信任，仅 `--trust-first-peer` 显式开启 TOFU；已配对后的陌生指纹始终拒绝。
async fn check_trust(
    conn: &Conn,
    id: &Identity,
    trust_path: Option<&Path>,
    rejected_logged: &mut std::collections::HashSet<[u8; 32]>,
    running: &AtomicBool,
    status: &ConnStatus,
) -> Result<bool, String> {
    let mut trust: TrustStore = match trust_path.map(std::fs::read) {
        Some(Ok(bytes)) => serde_json::from_slice(&bytes)
            .map_err(|_| "配对记录损坏，已停止连接；请通过设备管理重新配对。".to_owned())?,
        Some(Err(error)) if error.kind() != std::io::ErrorKind::NotFound => {
            return Err("无法读取配对记录，已停止连接。".into());
        }
        _ => TrustStore::new(),
    };
    let peer_fp = conn.peer_fingerprint();
    let mut decision = decide_trust(peer_fp.as_ref(), &id.fingerprint(), &trust);
    if decision == TrustDecision::Rejected
        && peer_fp.is_some()
        && status.pairing_confirmation_required()
        && status.adding_device()
    {
        decision = TrustDecision::FirstPair;
    }
    match decision {
        TrustDecision::Trusted => {
            if status.adding_device() {
                status.set_error("请在新电脑上启用配对；添加模式会跳过已保存设备。");
                return Ok(false);
            }
            tracing::info!(target: "mouseshare::app", "已信任的对端，自动连接（免核对配对码）");
            Ok(true)
        }
        TrustDecision::FirstPair => {
            // 等待期间 QUIC 使用既有 3s keepalive；旧端的 ScreenInfo 接收没有人工确认
            // 超时，不需改协议、消息编号或降低 TLS 证书校验要求。
            let sas = conn.compute_sas(&id.fingerprint());
            if status.pairing_confirmation_required() {
                let Some(sas) = sas else {
                    status.set_error("无法生成配对码，请重新连接后再试。");
                    return Err("TLS 配对码生成失败".to_owned());
                };
                status.begin_pairing(PairingRequest {
                    sas,
                    address: conn.remote_addr().to_string(),
                });
                let decision = wait_for_pairing(conn, running, status).await;
                status.clear_pairing();
                match decision {
                    PairingOutcome::Approved => {}
                    PairingOutcome::Stopped => return Ok(false),
                    PairingOutcome::Rejected => {
                        status.set_error(
                            "已取消本次配对。准备好后点击重新连接，再核对两台电脑的配对码。",
                        );
                        return Err("用户取消首次配对".to_owned());
                    }
                    PairingOutcome::TimedOut => {
                        status.set_error("配对确认已超时。请在两台电脑上重新连接，并核对配对码。");
                        return Err("首次配对确认超时".to_owned());
                    }
                    PairingOutcome::Disconnected => {
                        status.set_error(
                            "配对过程中对端已断开。请确认两端软件正在运行，然后重新连接。",
                        );
                        return Err("首次配对期间连接关闭".to_owned());
                    }
                }
            } else if status.headless_first_pair_allowed() {
                tracing::info!(
                    target: "mouseshare::app",
                    sas = sas.as_deref().unwrap_or("<无>"),
                    "已按 --trust-first-peer 信任首个对端（请核对两端配对码一致）"
                );
            } else {
                let first_time = peer_fp.is_none_or(|fp| rejected_logged.insert(fp));
                if first_time {
                    tracing::warn!(
                        target: "mouseshare::app",
                        sas = sas.as_deref().unwrap_or("<无>"),
                        peer = %conn.remote_addr(),
                        "无头模式默认不自动信任首个对端：核对两端配对码一致后，加 --trust-first-peer 重新启动以保存配对"
                    );
                }
                status.set_error(
                    "首次配对需要人工确认：核对两端配对码后，使用 --trust-first-peer 重新启动。",
                );
                return Ok(false);
            }
            if !running.load(Ordering::Acquire) {
                return Ok(false);
            }
            if let Some(fp) = peer_fp {
                trust.trust(&fp);
            }
            if let Some(p) = trust_path {
                let saved = p
                    .parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .and_then(|()| write_private(p, &trust.to_bytes()));
                if let Err(error) = saved {
                    status.set_error("无法保存配对信息，请检查软件配置目录的写入权限后重新连接。");
                    return Err(format!("写入配对信任列表失败: {error}"));
                }
            }
            status.allow_add_device(false);
            Ok(true)
        }
        TrustDecision::Rejected => {
            let fp_hex =
                peer_fp.map(|fp| ms_core::topology::DeviceId::from_fingerprint(fp).to_string());
            let first_time = match peer_fp {
                Some(fp) => rejected_logged.insert(fp),
                None => true,
            };
            if first_time {
                tracing::warn!(
                    target: "mouseshare::app",
                    reason = ?DisconnectReason::AuthRejected,
                    peer = %conn.remote_addr(),
                    fp = fp_hex.as_deref().unwrap_or("<无指纹>"),
                    "拒绝未配对设备（验收标准 6）：本机已有信任对端，陌生设备不可混入；如需换机请先从设置解除配对"
                );
            } else {
                tracing::debug!(
                    target: "mouseshare::app",
                    reason = ?DisconnectReason::AuthRejected,
                    peer = %conn.remote_addr(),
                    "再次拒绝同一未配对设备"
                );
            }
            Ok(false)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PairingOutcome {
    Approved,
    Rejected,
    Stopped,
    TimedOut,
    Disconnected,
}

async fn wait_for_pairing(
    conn: &Conn,
    running: &AtomicBool,
    status: &ConnStatus,
) -> PairingOutcome {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(90);
    wait_for_pairing_until(conn, running, status, deadline).await
}

async fn wait_for_pairing_until(
    conn: &Conn,
    running: &AtomicBool,
    status: &ConnStatus,
    deadline: tokio::time::Instant,
) -> PairingOutcome {
    loop {
        if !running.load(Ordering::Acquire) {
            return PairingOutcome::Stopped;
        }
        if let Some(approved) = status.pairing_decision() {
            return if approved {
                PairingOutcome::Approved
            } else {
                PairingOutcome::Rejected
            };
        }
        tokio::select! {
            _ = conn.wait_closed() => return PairingOutcome::Disconnected,
            _ = tokio::time::sleep_until(deadline) => return PairingOutcome::TimedOut,
            _ = tokio::time::sleep(std::time::Duration::from_millis(100)) => {},
        }
    }
}

/// 检测本机虚拟屏幕尺寸。开机/唤醒后显示器可能短暂返回 0×0 / 过渡值（CGMainDisplayID
/// 未就绪等），若直接用会导致跨屏入点错位（如对端光标进来落到角落）。故校验尺寸非法
/// （w/h ≤ 0）时短暂重试（最多约 2s），都拿不到再回退默认。修复 T-509。
async fn detect_own_screen<P: Platform>(platform: &P, fallback: Rect) -> Rect {
    for attempt in 0..10u32 {
        if let Ok(rect) = platform
            .screen_info()
            .and_then(|mut s| s.virtual_screen())
            .map(|vs| vs.rect)
            && session_safety::valid_screen(rect)
        {
            tracing::info!(
                target: "mouseshare::app",
                w = rect.w, h = rect.h, attempt,
                "本机屏幕尺寸已检测"
            );
            return rect;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    tracing::warn!(
        target: "mouseshare::app",
        w = fallback.w, h = fallback.h,
        "屏幕尺寸多次检测无效，回退默认"
    );
    fallback
}

/// 键盘链路分段计数（T-613 取证）：捕获→转发→接收→注入逐段计数，
/// 用于从两端日志区分「钩子被摘除（cap 不涨）/ 事件未转发（cap 涨 fwd 不涨）/
/// 注入被吃（对端 recv 涨 inj 不涨，或 inj 涨但应用无反应）」三种断链情形。
/// 仅心跳时打日志，计数本身是普通字段自增，不进热路径。
#[derive(Default, Clone, Copy, PartialEq)]
struct KeyLinkStats {
    /// 本机捕获通道收到的 Key 事件数（0 ≈ 钩子/tap 已死）。
    cap: u64,
    /// 发往对端的 KeyEvent 消息数。
    fwd: u64,
    /// 收到对端的 KeyEvent 消息数。
    recv: u64,
    /// 实际执行注入的 Key 命令数。
    inj: u64,
}

/// 五秒本机窗口。没有对端采集时间，不能据此报告跨机端到端延迟。
#[derive(Default)]
struct InputPerformance {
    capture_queue: LatencyHistogram,
    platform_apply: LatencyHistogram,
    send_wait: LatencyHistogram,
    received_moves: u64,
    merged: u64,
    /// 发送端被更新影子坐标取代、未上线路的移动帧数。
    send_coalesced: u64,
    /// 每秒采样一次的 QUIC 平滑往返时间（P0，docs/PERF-10X-PLAN.md）。
    rtt: LatencyHistogram,
    /// 被控端：交给引擎的移动比最小单程多出的延迟（v10 对端才有样本）。
    one_way: OneWayDelay,
    /// 被控端：密集移动中的到达间隔与卡顿次数。
    gaps: MotionGaps,
    /// 上一窗口末的路径累计（发出包数、丢失包数）。
    path_last: Option<(u64, u64)>,
    /// 本端会话时钟起点，用于把收到时刻换成微秒数与对端时间戳比较。
    clock: Option<std::time::Instant>,
    /// 上一帧统计过的移动序号：对端经可靠流补发的兜底帧与数据报同序号，不重复计入。
    last_motion_seq: Option<u32>,
    /// 停手 ≥200ms 后第一帧的单程额外延迟（M4，判断 P2 预唤醒是否值得做）。
    resume_first: LatencyHistogram,
    /// 同一次恢复后第 5 帧的单程额外延迟：与首帧同一基准，两者之差即「唤醒代价」，
    /// 不受长时间停顿中两端时钟漂移影响。
    resume_settled: LatencyHistogram,
    /// 距最近一次恢复已到达的帧数（含首帧）；None 表示本次恢复的统计已完成或尚未恢复。
    since_resume: Option<u8>,
    /// 平静窗口的定时心跳日志。
    heartbeat: LogHeartbeat,
}

/// 一个 5 秒窗口里决定是否值得记日志的链路指标（F-1072：平静窗口不写，避免每天上万行）。
#[derive(Clone, Copy)]
struct LinkWindow {
    rtt: crate::input_metrics::LatencySnapshot,
    one_way_excess: crate::input_metrics::LatencySnapshot,
    resume_first: crate::input_metrics::LatencySnapshot,
    hitches: u64,
    packets_lost: u64,
}

impl LinkWindow {
    /// 往返超过 50 ms、单程排队超过 30 ms、停手后首帧超过 50 ms、有卡顿或丢包：值得记录。
    fn noteworthy(&self) -> bool {
        self.hitches > 0
            || self.packets_lost > 0
            || self.rtt.max_us > 50_000
            || self.one_way_excess.p95_upper_us > 30_000
            || self.resume_first.max_us > 50_000
    }
}

/// 平静时也每 10 分钟（120 个 5 秒窗口）写一条，保证日志里能看出链路一直在、基线是多少。
#[derive(Default)]
struct LogHeartbeat {
    windows: u32,
}

impl LogHeartbeat {
    fn tick(&mut self) -> bool {
        self.windows += 1;
        if self.windows >= 120 {
            self.windows = 0;
            true
        } else {
            false
        }
    }
}

/// 恢复后第几帧视为无线已唤醒的稳定态。
const RESUME_SETTLED_FRAME: u8 = 5;

/// 会话时钟的微秒数，按 u32 回绕（约 71 分钟一圈，单程延迟比较只看差值）。
fn session_us(base: std::time::Instant) -> u32 {
    session_us_at(base, std::time::Instant::now())
}

fn session_us_at(base: std::time::Instant, now: std::time::Instant) -> u32 {
    u32::try_from(now.saturating_duration_since(base).as_micros() & u128::from(u32::MAX))
        .unwrap_or(0)
}

impl InputPerformance {
    /// 被控端收到一帧（合并后）要注入的对端移动。
    fn note_peer_motion(&mut self, seq: u32, sent_us: Option<u32>) {
        self.note_peer_motion_at(seq, sent_us, std::time::Instant::now());
    }

    fn note_peer_motion_at(&mut self, seq: u32, sent_us: Option<u32>, now: std::time::Instant) {
        if self.last_motion_seq.replace(seq) == Some(seq) {
            return;
        }
        if self.gaps.note_sent(now, sent_us) {
            self.since_resume = Some(0);
        }
        let frame = self.since_resume.map(|n| n.saturating_add(1));
        self.since_resume = frame.filter(|n| *n < RESUME_SETTLED_FRAME);
        if let Some(sent_us) = sent_us {
            let base = *self.clock.get_or_insert(now);
            let excess = std::time::Duration::from_micros(
                self.one_way.sample(sent_us, session_us_at(base, now)),
            );
            match frame {
                Some(1) => self.resume_first.record(excess),
                Some(RESUME_SETTLED_FRAME) => self.resume_settled.record(excess),
                _ => {}
            }
        }
    }

    fn report(&mut self, conn: &Conn) {
        let capture = self.capture_queue.take();
        let platform = self.platform_apply.take();
        let send = self.send_wait.take();
        let received_moves = std::mem::take(&mut self.received_moves);
        let merged = std::mem::take(&mut self.merged);
        let send_coalesced = std::mem::take(&mut self.send_coalesced);
        let rtt = self.rtt.take();
        let one_way_excess = self.one_way.take();
        let resume_first = self.resume_first.take();
        let resume_settled = self.resume_settled.take();
        let motion = self.gaps.take();
        let (sent_total, lost_total) = conn.path_counters();
        let (sent_before, lost_before) = self
            .path_last
            .replace((sent_total, lost_total))
            .unwrap_or((sent_total, lost_total));
        let packets_sent = sent_total.saturating_sub(sent_before);
        let packets_lost = lost_total.saturating_sub(lost_before);
        if capture.count == 0 && platform.count == 0 && send.count == 0 && received_moves == 0 {
            return;
        }
        let window = LinkWindow {
            rtt,
            one_way_excess,
            resume_first,
            hitches: motion.hitches,
            packets_lost,
        };
        // 平静窗口不写日志（原先每 5 秒两行、每天约 2 万行）；有异常或到了 10 分钟心跳才写。
        if !window.noteworthy() && !self.heartbeat.tick() {
            return;
        }
        tracing::info!(target: "mouseshare::input_perf",
            ?capture, ?platform, ?send, received_moves, merged, send_coalesced,
            "本机输入耗时窗口（微秒，分位数为桶上界；不能当作跨机端到端延迟）");
        // P0 链路指标：resume_first / resume_settled 为停手后首帧与第 5 帧的单程额外延迟（两者之差
        // 即无线唤醒代价，决定 P2 是否值得做）；rtt 为每秒一次的平滑往返；one_way_excess 为单程比本窗口基准多出的
        // 排队/抖动延迟（绝对单程 ≈ rtt 最小值/2 + 该值）；hitches 为密集移动中 ≥33ms 的停顿。
        tracing::info!(target: "mouseshare::link_perf",
            ?rtt, ?one_way_excess, ?resume_first, ?resume_settled,
            motion_gaps = ?motion.gaps, hitches = motion.hitches, sender_gaps = motion.pauses,
            resumes = motion.resumes, packets_sent, packets_lost,
            "跨机链路窗口（微秒，分位数为桶上界）");
    }
}

/// 键鼠消息流的发送优先级：高于文件/剪贴板流的默认 0（quinn 数值越大越先发）。
const INPUT_STREAM_PRIORITY: i32 = 1_000;

/// 一次最多从本机捕获队列顺带取出的积压事件数；保证持续移动时仍定期回到
/// select 循环处理心跳、停止与权限检查。
const MAX_SEND_COALESCE: usize = 64;

/// 输出是否只有发往对端的鼠标移动帧（无本机注入/动作/其他消息）。
/// 移动帧携带绝对影子坐标，被同类更新帧取代时不丢失最终位置（TECH-REVIEW A-4）。
fn is_pure_motion(out: &EngineOut) -> bool {
    !out.to_peer.is_empty()
        && out.inject.is_empty()
        && out.actions.is_empty()
        && out
            .to_peer
            .iter()
            .all(|msg| matches!(msg, Msg::MouseMove(_)))
}

enum Coalesced {
    /// `next` 取代了 `current`；值为被丢弃、不再发送的移动帧数。
    Merged(u64),
    /// `next` 是边界：返回必须先按原顺序执行的旧输出，`current` 换成 `next`。
    Boundary(EngineOut),
}

/// 发送端合并：调用方保证 `current` 为纯移动输出。纯移动的 `next` 直接取代它；
/// 按键、点击、滚轮、切屏等任何其他输出都是边界，保持原有先后顺序。
fn coalesce_motion(current: &mut EngineOut, next: EngineOut) -> Coalesced {
    if is_pure_motion(&next) {
        let dropped = current.to_peer.len() as u64;
        *current = next;
        Coalesced::Merged(dropped)
    } else {
        Coalesced::Boundary(std::mem::replace(current, next))
    }
}

fn feed_captured(
    engine: &mut Engine,
    captured_at: std::time::Instant,
    ev: InputEvent,
    input_stats: &mut InputPerformance,
    key_stats: &mut KeyLinkStats,
) -> EngineOut {
    input_stats.capture_queue.record_since(captured_at);
    if matches!(ev, InputEvent::Key { .. }) {
        key_stats.cap += 1;
    }
    engine.feed_local(ev)
}

/// 会话例行检查的结果。系统权限/显示器查询偶发十几毫秒的阻塞，放在独立线程，
/// 输入循环只读原子量，避免键鼠转发周期性卡顿。
#[derive(Default)]
struct SessionChecks {
    permission_revoked: AtomicBool,
    screen_changed: AtomicBool,
    stop: AtomicBool,
}

/// 例行检查线程的刷新间隔；屏幕排列每两次检查一次，与原先节奏相当。
const SESSION_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_millis(500);

struct SessionChecker {
    checks: Arc<SessionChecks>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl SessionChecker {
    fn spawn<P: Platform + Send + 'static>(platform: P, own: Rect) -> std::io::Result<Self> {
        let checks = Arc::new(SessionChecks::default());
        let shared = Arc::clone(&checks);
        let thread = std::thread::Builder::new()
            .name("session-checks".into())
            .spawn(move || {
                let mut tick = 0u32;
                while !shared.stop.load(Ordering::Acquire) {
                    if !platform.has_input_permission() {
                        shared.permission_revoked.store(true, Ordering::Release);
                    }
                    tick = tick.wrapping_add(1);
                    if tick.is_multiple_of(2)
                        && let Ok(current) =
                            platform.screen_info().and_then(|mut s| s.virtual_screen())
                        && session_safety::valid_screen(current.rect)
                        && current.rect != own
                    {
                        shared.screen_changed.store(true, Ordering::Release);
                    }
                    std::thread::park_timeout(SESSION_CHECK_INTERVAL);
                }
            })?;
        Ok(Self {
            checks,
            thread: Some(thread),
        })
    }
}

impl Drop for SessionChecker {
    fn drop(&mut self) {
        self.checks.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

/// 数据报移动静止多久后经可靠流补发最后位置，保证最终落点不因丢包偏差。
const MOTION_SETTLE: std::time::Duration = std::time::Duration::from_millis(40);

async fn sleep_until_opt(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

/// 环形序号比较（与核心序号门一致）：`a` 是否比 `b` 新。
fn seq_newer(a: u32, b: u32) -> bool {
    a != b && a.wrapping_sub(b) < 0x8000_0000
}

/// 键鼠发送端：可靠流为主；两端协商后，未按住按键的悬停移动改走数据报。
struct InputSender {
    stream: MsgSendStream,
    conn: Conn,
    datagrams: bool,
    /// v10 对端：移动带本端会话时钟的发送时刻（起点），旧对端为 None、发普通移动。
    stamp_base: Option<std::time::Instant>,
    /// 本端发出且尚未抬起的鼠标按键位图：拖动期间移动保持可靠有序。
    buttons: u8,
    /// 只经数据报发出、尚未经可靠流兜底的最后一帧移动。
    unsettled: Option<Msg>,
    settle_at: Option<tokio::time::Instant>,
}

/// 发送路由：数据报还是可靠流。纯函数便于测试。
fn motion_via_datagram(datagrams: bool, buttons: u8, msg: &Msg) -> bool {
    datagrams && buttons == 0 && matches!(msg, Msg::MouseMove(_))
}

fn track_buttons(buttons: u8, msg: &Msg) -> u8 {
    match msg {
        Msg::MouseButton(button) => {
            let bit = 1u8 << button.btn.min(7);
            if button.down {
                buttons | bit
            } else {
                buttons & !bit
            }
        }
        Msg::ReleaseAll(_) | Msg::LeaveScreen(_) | Msg::Suspend(_) => 0,
        _ => buttons,
    }
}

impl InputSender {
    fn new(stream: MsgSendStream, conn: Conn, datagrams: bool) -> Self {
        let stamp_base = conn.move_stamps().then(std::time::Instant::now);
        Self {
            stream,
            conn,
            datagrams,
            stamp_base,
            buttons: 0,
            unsettled: None,
            settle_at: None,
        }
    }

    /// 线路上实际发出的消息：v10 对端的移动加上发送时刻，其余原样。
    fn on_wire<'a>(&self, msg: &'a Msg) -> std::borrow::Cow<'a, Msg> {
        match (self.stamp_base, msg) {
            (Some(base), Msg::MouseMove(motion)) => {
                std::borrow::Cow::Owned(Msg::from(ms_proto::MouseMoveStamped {
                    seq: motion.seq,
                    x: motion.x,
                    y: motion.y,
                    sent_us: session_us(base),
                }))
            }
            _ => std::borrow::Cow::Borrowed(msg),
        }
    }

    async fn send(&mut self, msg: &Msg, stats: &mut InputPerformance) -> Result<(), String> {
        if motion_via_datagram(self.datagrams, self.buttons, msg) {
            match self.conn.send_datagram(&self.on_wire(msg)) {
                Ok(()) => {
                    self.unsettled = Some(msg.clone());
                    self.settle_at = Some(tokio::time::Instant::now() + MOTION_SETTLE);
                    return Ok(());
                }
                Err(error) => {
                    tracing::debug!(target: "mouseshare::app", %error, "移动数据报发送失败，本帧改走可靠流");
                }
            }
        }
        if matches!(msg, Msg::MouseMove(_)) {
            // 可靠流上的更新移动已覆盖数据报兜底帧。
            self.unsettled = None;
            self.settle_at = None;
        } else {
            // 点击/按键/切屏前先确保对端光标已到最后位置（对端按序号去重）。
            self.settle(stats).await?;
        }
        self.buttons = track_buttons(self.buttons, msg);
        let wire = self.on_wire(msg).into_owned();
        send_measured(&mut self.stream, &wire, stats).await
    }

    /// 经可靠流补发最后一帧数据报移动（若有）。
    async fn settle(&mut self, stats: &mut InputPerformance) -> Result<(), String> {
        self.settle_at = None;
        match self.unsettled.take() {
            Some(last) => send_measured(&mut self.stream, &last, stats).await,
            None => Ok(()),
        }
    }
}

/// 捕获队列满时丢弃该事件是否必须重建会话：按键/点击丢失会卡键或卡按钮，
/// 移动与滚轮只损失少量位移。
fn drop_breaks_session(ev: &InputEvent) -> bool {
    matches!(ev, InputEvent::Key { .. } | InputEvent::Button { .. })
}

/// 跑一次会话：捕获→engine→网络→注入，直到断连或用户暂停（running=false）返回。
#[allow(clippy::too_many_arguments)]
async fn run_session<P: Platform + Clone + Send + 'static>(
    conn: &Conn,
    ep: &Endpoint,
    files_link: &Arc<crate::xfer::FileLink>,
    platform: &P,
    args: &Args,
    config: &Arc<Mutex<Config>>,
    running: &Arc<AtomicBool>,
    status: &Arc<ConnStatus>,
    collision_priority: bool,
) -> Result<(), String> {
    if !session_safety::valid_screen(Rect {
        x: 0.0,
        y: 0.0,
        w: args.screen.0,
        h: args.screen.1,
    }) || !session_safety::valid_screen(Rect {
        x: 0.0,
        y: 0.0,
        w: args.peer_screen.0,
        h: args.peer_screen.1,
    }) {
        return Err("屏幕尺寸无效，请使用有效的物理像素宽高。".into());
    }
    // 平台层
    let mut capture = platform.input_capture().map_err(|e| e.to_string())?;
    let mut inject = platform.input_inject().map_err(|e| e.to_string())?;
    inject.set_smooth_scroll(LiveSettings::from_config(config, None).smooth_scroll);

    // 本机屏幕：自动检测（开机过渡值会重试校验，T-509），失败回退 CLI --screen
    let own = detect_own_screen(
        platform,
        Rect {
            x: 0.0,
            y: 0.0,
            w: args.screen.0,
            h: args.screen.1,
        },
    )
    .await;
    tracing::info!(target: "mouseshare::app", w = own.w, h = own.h, "本机屏幕");
    // 坐标单位/逻辑像素（Windows 为 DPI/96，Mac 为 1）。旧版本对端忽略该字段，不影响兼容。
    let own_scale = platform
        .screen_info()
        .map(|mut s| s.coordinate_scale())
        .unwrap_or(1.0);

    // 引擎消息流：各开一条单向流发、各收一条。
    // ⚠ QUIC 的 open_uni 在「首次写数据」前对端 accept_uni 不会返回；若双方都
    // 先 open 再 accept 而都未写，会互等死锁直到空闲超时。故必须：open → 立即
    // send（触发对端 accept）→ 再 accept 自己这侧的对端流。
    let Some(opened) = handshake_step(conn.open_msg_stream(), running).await? else {
        return Ok(());
    };
    let mut send_stream = opened.map_err(|e| e.to_string())?;
    // 键鼠流与文件/剪贴板流共用一条连接：设为最高发送优先级，大文件传输时
    // 输入帧不排在文件块之后（文件流保持默认 0）。失败不影响功能，仅告警。
    if let Err(error) = send_stream.set_priority(INPUT_STREAM_PRIORITY) {
        tracing::warn!(target: "mouseshare::app", %error, "设置输入流优先级失败，继续使用默认优先级");
    }

    // 本机各显示器物理尺寸（F-1067）：日志逐块记下，供穿屏按毫米换算并发给 v11 对端。
    let own_monitors = own_physical_monitors(platform);
    // 交换屏幕尺寸（FR-203：用对端真实尺寸按比例映射）。先发以解开 accept 互等。
    let screen_message = Msg::from(ms_proto::ScreenInfo {
        virtual_rect: ms_proto::Rect {
            x: own.x,
            y: own.y,
            w: own.w,
            h: own.h,
        },
        scale: own_scale,
    });
    let Some(sent) =
        handshake_step(send_bounded(&mut send_stream, &screen_message), running).await?
    else {
        return Ok(());
    };
    sent?;
    // v3：紧随 ScreenInfo 报告本机机型（对端首条仍是 ScreenInfo，顺序由可靠流保证）。
    if conn.device_info() {
        let local = tokio::task::spawn_blocking(crate::device_model::local_or_detect)
            .await
            .map_err(|e| e.to_string())?;
        let info = Msg::from(local.to_wire());
        let Some(sent) = handshake_step(send_bounded(&mut send_stream, &info), running).await?
        else {
            return Ok(());
        };
        sent?;
    }
    // v9：报上本机操作系统（对端据此判断同系统组合）。
    if conn.platform_info() {
        let info = Msg::from(ms_proto::PlatformInfo { os: LOCAL_OS });
        let Some(sent) = handshake_step(send_bounded(&mut send_stream, &info), running).await?
        else {
            return Ok(());
        };
        sent?;
    }
    // v11：报上本机各显示器的像素矩形与毫米尺寸（F-1067）。
    if conn.display_physical() {
        let info = Msg::from(ms_proto::DisplayPhysical {
            monitors: own_monitors
                .iter()
                .take(ms_proto::MAX_PHYSICAL_MONITORS)
                .map(|m| ms_proto::MonitorPhysical {
                    rect: ms_proto::Rect {
                        x: m.rect.x,
                        y: m.rect.y,
                        w: m.rect.w,
                        h: m.rect.h,
                    },
                    width_mm: m.width_mm as f32,
                    height_mm: m.height_mm as f32,
                })
                .collect(),
        });
        let Some(sent) = handshake_step(send_bounded(&mut send_stream, &info), running).await?
        else {
            return Ok(());
        };
        sent?;
    }
    // v13：报上本机与无线外设电量（局域网组播不通时 mDNS 广播到不了对端）。
    let mut battery_sent = None;
    if conn.peripheral_battery() {
        let report = crate::battery::wire_report();
        let msg = Msg::from(report.clone());
        let Some(sent) = handshake_step(send_bounded(&mut send_stream, &msg), running).await?
        else {
            return Ok(());
        };
        match sent {
            Ok(()) => {
                tracing::info!(target: "mouseshare::app", own = ?report.own, count = report.items.len(), "电量：已经连接发给对端");
                battery_sent = Some(report);
            }
            Err(e) => {
                tracing::warn!(target: "mouseshare::app", error = %e, "电量：经连接发给对端失败");
                return Err(e);
            }
        }
    }
    // v4：报上本机名字；本机离线时给对方改过名的，先把新名字推过去。
    // 连接时发的就是最新状态，之前排队未发的作废。
    let _ = status.take_name_outbox();
    if conn.name_sync() {
        let (own_name, pending_rename) = {
            let cfg = config.lock().unwrap_or_else(|e| e.into_inner());
            let pending = conn.peer_fingerprint().and_then(|fp| {
                let id = ms_core::topology::DeviceId::from_fingerprint(fp);
                cfg.devices
                    .records
                    .iter()
                    .find(|r| r.id() == Ok(id) && r.name_pending)
                    .map(|r| r.name.clone())
            });
            (cfg.local_display_name(), pending)
        };
        let mut messages = vec![ms_proto::DeviceName {
            name: crate::devices::sanitize_device_name(&own_name),
            yours: false,
        }];
        if let Some(name) = pending_rename {
            messages.push(ms_proto::DeviceName {
                name: crate::devices::sanitize_device_name(&name),
                yours: true,
            });
        }
        for message in messages {
            let message = Msg::from(message);
            let Some(sent) =
                handshake_step(send_bounded(&mut send_stream, &message), running).await?
            else {
                return Ok(());
            };
            sent?;
        }
    }

    let peer_fallback = Rect {
        x: 0.0,
        y: 0.0,
        w: args.peer_screen.0,
        h: args.peer_screen.1,
    };
    let Some(recv_stream) = handshake_step(conn.accept_msg_stream(), running).await? else {
        return Ok(());
    };
    let mut recv_stream = recv_stream.map_err(|e| e.to_string())?;
    let Some(first_message) = handshake_step(recv_stream.recv(), running).await? else {
        return Ok(());
    };
    let mut peer_scale = 1.0f32;
    let peer = match first_message.map_err(|e| e.to_string())? {
        Some(Msg::ScreenInfo(si))
            if session_safety::valid_screen(Rect {
                x: si.virtual_rect.x,
                y: si.virtual_rect.y,
                w: si.virtual_rect.w,
                h: si.virtual_rect.h,
            }) =>
        {
            tracing::info!(
                target: "mouseshare::app",
                w = si.virtual_rect.w, h = si.virtual_rect.h, scale = si.scale,
                "对端屏幕尺寸"
            );
            peer_scale = si.scale;
            Rect {
                x: si.virtual_rect.x,
                y: si.virtual_rect.y,
                w: si.virtual_rect.w,
                h: si.virtual_rect.h,
            }
        }
        // 对端尺寸缺失/非法（开机过渡）：回退默认，避免跨屏映射错位
        other => {
            tracing::warn!(
                target: "mouseshare::app",
                ?other,
                w = peer_fallback.w, h = peer_fallback.h,
                "对端屏幕尺寸无效，回退默认"
            );
            peer_fallback
        }
    };
    tracing::info!(target: "mouseshare::app", w = peer.w, h = peer.h, "对端屏幕");
    // 引擎设置从共享配置取初值并应用（方位/从属/滚轮/修饰键），运行期可热更新（见主循环）。
    // 对端报告的操作系统（v9+）：同系统组合据此调整修饰键与发起权。
    let mut peer_os: Option<u8> = None;
    let mut live = LiveSettings::from_config(config, peer_os);
    let mut engine = Engine::new(
        own,
        peer,
        Layout {
            peer_position: live.side,
        },
        EdgeConfig::default(),
    );
    live.apply(&mut engine);
    engine.set_own_physical(own_monitors.clone());
    let mut crossing_shown = None;
    let (mut guide_sending, mut guide_showing) = (false, false);
    // 电量报告：每 5 秒对比一次缓存，变了才发（v13）。
    let mut battery_check = std::time::Instant::now();
    report_crossing_mode(&engine, conn, status, &mut crossing_shown);
    engine.set_collision_priority(collision_priority);
    engine.set_motion_scale(ms_core::engine::cross_scale(own_scale, peer_scale));
    // 两端均为新版（ALPN v2）时，悬停移动走不可靠数据报：Wi-Fi 丢包只丢中间轨迹点，
    // 不再因可靠流重传阻塞后续移动；拖动与其他消息仍走可靠流。
    let motion_datagrams = conn.motion_datagrams();
    engine.set_datagram_motion(motion_datagrams);
    let mut datagrams_open = motion_datagrams;
    let mut sender = InputSender::new(send_stream, conn.clone(), motion_datagrams);
    tracing::info!(target: "mouseshare::app", motion_datagrams, protocol = conn.protocol_version(), "鼠标移动通道");
    tracing::info!(target: "mouseshare::app", move_stamps = conn.move_stamps(), "移动消息带发送时刻（单程延迟统计）");
    tracing::info!(
        target: "mouseshare::app",
        own_scale, peer_scale, motion_scale = engine.motion_scale(),
        "跨屏位移按两端逻辑像素换算"
    );
    tracing::info!(
        target: "mouseshare::app",
        side = ?live.side,
        no_takeover = live.no_takeover,
        invert_scroll = live.invert_scroll,
        scroll_speed = live.scroll_speed,
        swap_modifiers = live.swap_modifiers,
        edge_push = live.edge_push,
        return_push = live.return_push,
        "引擎设置已应用（设置界面改动即时生效）"
    );

    // 文件传输（T-504，FR-501~505）：默认开启。复制文件后切换控制权即发往对端接收目录。
    let file_transfer = !args.no_clipboard;
    // 跨屏拖放（T-508）源端状态机：识别拖着文件穿过边缘。
    let mut drag_tracker = crate::drag::DragTracker::new(platform.drag());
    // 拖放文件落地后：在文件管理器里选中 / 桌面摆到松手处（阻塞线程，尽力而为）。
    {
        // 钩子须 Sync：平台句柄只需 Send，用互斥锁包一层，每次克隆出来再交给阻塞线程。
        let platform = Mutex::new(platform.clone());
        crate::xfer::set_after_drop_hook(Some(Box::new(move |path, target, index| {
            let platform = platform.lock().unwrap_or_else(|e| e.into_inner()).clone();
            tokio::task::spawn_blocking(move || platform.drag().after_drop(&path, &target, index));
        })));
    }
    if file_transfer {
        xfer::spawn_stale_cleanup();
        tracing::info!(target: "mouseshare::app", "文件传输已启用：复制文件后切换控制权即发往对端「下载/MouseShare」");
    }

    // 剪贴板同步（T-405，FR-401~405）：控制权切换时经独立流同步，与键鼠流隔离。
    // 接收任务必须在控制流已 accept（上面 recv_stream）之后启动，避免抢走控制流。
    let clip_state = clip::shared_state(!args.no_clipboard);
    let mut clip_read: Option<Box<dyn ClipboardAccess>> = None;
    if args.no_clipboard {
        tracing::info!(target: "mouseshare::app", "剪贴板同步已关闭（--no-clipboard）");
    } else {
        match platform.clipboard() {
            Ok(c) => clip_read = Some(c),
            Err(e) => {
                tracing::warn!(target: "mouseshare::app", error = %e, "剪贴板读句柄不可用，已禁用同步")
            }
        }
    }

    // 捕获 → tokio 通道。丢弃计数（T-613 取证）：通道满时 try_send 静默丢事件，
    // 原子自增无堆分配无锁，符合热路径红线（DEVELOPMENT §6.2）。
    // 只有按键/点击丢失才会造成卡键，必须重建会话；移动与滚轮丢帧只少一点位移，
    // 单独计数告警即可，不能让一次短暂拥塞升级为数秒断线。
    let cap_dropped = Arc::new(AtomicU64::new(0));
    let motion_dropped = Arc::new(AtomicU64::new(0));
    let (tx, mut rx) = tokio::sync::mpsc::channel::<(std::time::Instant, InputEvent)>(2048);
    capture
        .start(
            Box::new({
                let dropped = Arc::clone(&cap_dropped);
                let motion = Arc::clone(&motion_dropped);
                move |ev| {
                    if tx.try_send((std::time::Instant::now(), ev)).is_err() {
                        let counter = if drop_breaks_session(&ev) {
                            &dropped
                        } else {
                            &motion
                        };
                        counter.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }),
            false,
        )
        .map_err(|e| format!("启动捕获失败: {e}（macOS 需辅助功能授权）"))?;

    let receiver_handle = if !args.no_clipboard {
        match clip::spawn_receiver(conn.clone(), platform, clip_state.clone(), running.clone()) {
            Ok(handle) => Some(handle),
            Err(error) => {
                tracing::warn!(target: "mouseshare::app", %error, "剪贴板接收不可用");
                None
            }
        }
    } else {
        None
    };
    // 会话期间接受对端拨入的文件专用连接（v5），与主连接共享剪贴板去重状态，
    // 收到的文件同样写回剪贴板且不会回弹。会话结束时连同其接收任务一起中止。
    let file_link_acceptor = (!args.no_clipboard).then(|| {
        spawn_file_link_acceptor(
            ep.clone(),
            conn.peer_fingerprint(),
            platform.clone(),
            clip_state.clone(),
            running.clone(),
        )
    });

    tracing::info!(target: "mouseshare::app", side = %args.side, "MouseShare 运行中：鼠标移到该侧边缘即可穿越到对端");
    // 连接质量：标记已连，初始记一次 RTT（供托盘显示，FR-606）
    status.set_screens(crate::status::ScreenPair {
        local: (own.w as f32, own.h as f32),
        peer: (peer.w as f32, peer.h as f32),
    });
    status.set_connected(true);
    status.set_control_state(engine.state());
    status.set_rtt_ms(conn.rtt_ms());

    let mut hb = tokio::time::interval(std::time::Duration::from_secs(1));
    hb.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut seq = 0u32;
    let mut heartbeat = HeartbeatTracker::new();
    let mut control_poll = tokio::time::interval(std::time::Duration::from_millis(50));
    let mut previous_drops = 0;
    let mut previous_motion_drops = 0;
    let mut screen_tick = 0u32;
    #[cfg(target_os = "macos")]
    let power_state = Arc::new(std::sync::atomic::AtomicU8::new(0));
    #[cfg(target_os = "macos")]
    let _power_monitor = if platform.name() == "macos" {
        let sleeping = power_state.clone();
        let waking = power_state.clone();
        Some(ms_platform_macos::power_monitor::PowerMonitor::start(
            move || sleeping.store(1, Ordering::Release),
            move || waking.store(2, Ordering::Release),
        ))
    } else {
        None
    };
    let mut input_stats = InputPerformance::default();
    let checker = SessionChecker::spawn(platform.clone(), own)
        .map_err(|e| format!("启动会话检查线程失败：{e}"))?;
    let mut receiver = InputReceiver::new(recv_stream);
    let mut key_stats = KeyLinkStats::default();
    let mut key_stats_logged = (KeyLinkStats::default(), 0u64);
    let mut capsule_tracker = ms_core::input_map::ShortcutTracker::default();
    let mut last_tension: f32 = 0.0;
    let mut auto_lock_ticks: u32 = 0;
    let mut auto_locked = false;
    let mut manual_locked = false;

    // 拖放图标：对端告知它正带着文件进入本机（DragCarry），或对端暂存的文件等本机松手。
    let mut peer_carry: Option<u32> = None;
    let mut badge_shown: Option<u32> = None;
    // 本轮图标收起是因为在本机松手（播放落地动画），而不是放弃拖放。
    let mut landed = false;
    let session_result: Result<(), String> = async {
    while running.load(Ordering::Acquire) {
        if engine.state() != ms_core::control::ControlState::Controlled {
            peer_carry = None;
        }
        let badge = drag_tracker.awaiting_files().or(peer_carry);
        if badge != badge_shown {
            use crate::status::DragBadgeState;
            status.notify_drag_badge(match badge {
                Some(files) => DragBadgeState::Carry(files),
                None if landed => DragBadgeState::Landing,
                None => DragBadgeState::Hidden,
            });
            badge_shown = badge;
        }
        landed = false;
        let settle_at = sender.settle_at;
        tokio::select! {
            _ = sleep_until_opt(settle_at) => {
                sender.settle(&mut input_stats).await?;
            }
            r = conn.recv_datagram(), if datagrams_open => {
                match r.map(split_stamp) {
                    Ok((Msg::MouseMove(first), first_stamp)) => {
                        // 只注入已到达移动中的最新一帧，丢弃排队的过时轨迹点。
                        let mut latest = first;
                        let mut latest_stamp = first_stamp;
                        let mut drained = 0u64;
                        while drained < MAX_SEND_COALESCE as u64 {
                            match tokio::time::timeout(std::time::Duration::ZERO, conn.recv_datagram()).await {
                                Ok(Ok(message)) => {
                                    if let (Msg::MouseMove(next), stamp) = split_stamp(message)
                                        && seq_newer(next.seq, latest.seq)
                                    {
                                        latest = next;
                                        latest_stamp = stamp;
                                    }
                                    drained += 1;
                                }
                                _ => break,
                            }
                        }
                        input_stats.merged = input_stats.merged.saturating_add(drained);
                        input_stats.received_moves = input_stats.received_moves.saturating_add(drained + 1);
                        input_stats.note_peer_motion(latest.seq, latest_stamp);
                        let out = engine.feed_peer(Msg::MouseMove(latest));
                        apply(out, &mut capture, &mut inject, &mut sender, &mut key_stats, &mut input_stats, status).await?;
                    }
                    Ok((other, _)) => {
                        tracing::debug!(target: "mouseshare::app", ?other, "忽略非移动数据报");
                    }
                    // 连接关闭时数据报读取失败；断连由 wait_closed 分支统一处理。
                    Err(_) => datagrams_open = false,
                }
            }
            _ = control_poll.tick() => {
                if !running.load(Ordering::Acquire) { break; }
                capture.check_health().map_err(|e| format!("捕获已停止（TapDisabledLoop/HookLost）：{e}"))?;
                // 空间排列拖动中的参考线：每 50ms 只发最新一条，对端 v12+ 才发（F-1067 二期）。
                if let Some(guide) = status.take_align_guide()
                    && conn.align_guide()
                {
                    if guide_sending != guide.on {
                        tracing::info!(target: "mouseshare::app", on = guide.on, ratio = guide.ratio, "对齐参考线：发给对端");
                        guide_sending = guide.on;
                    }
                    sender.send(&Msg::from(guide), &mut input_stats).await?;
                }
                if conn.peripheral_battery()
                    && battery_check.elapsed() >= std::time::Duration::from_secs(5)
                {
                    battery_check = std::time::Instant::now();
                    let report = crate::battery::wire_report();
                    if battery_sent.as_ref() != Some(&report) {
                        tracing::info!(target: "mouseshare::app", own = ?report.own, count = report.items.len(), "电量：读数变化，发给对端");
                        sender.send(&Msg::from(report.clone()), &mut input_stats).await?;
                        battery_sent = Some(report);
                    }
                }
                if let Some(locked) = status.take_lock_request() {
                    manual_locked = locked;
                    if !locked {
                        auto_locked = false;
                        status.set_auto_lock_reason(None);
                    }
                    let out = engine.set_local_lock(locked);
                    apply(out, &mut capture, &mut inject, &mut sender, &mut key_stats, &mut input_stats, status).await?;
                    status.set_local_locked(engine.local_locked());
                    status.set_control_state(engine.state());
                }
                // Phase 3：零拷贝文件中转架（File Shelf）一键直传对端队列。
                let shelf_files = status.take_shelf_send();
                if !shelf_files.is_empty() && file_transfer {
                    xfer::spawn_send(files_link, shelf_files);
                }
                // Phase 1：全屏独占 / 按前台应用自动防误触锁定（约每 700ms 轮询一次，不覆盖用户手动锁定）。
                auto_lock_ticks = auto_lock_ticks.wrapping_add(1);
                if auto_lock_ticks.is_multiple_of(14) && !manual_locked {
                    let (check_fs, check_apps) = config
                        .lock()
                        .map(|c| (c.auto_lock_fullscreen, c.auto_lock_apps.clone()))
                        .unwrap_or((false, Vec::new()));
                    let reason = if check_fs || !check_apps.is_empty() {
                        let (fg_name, fg_fs) = foreground_app_state();
                        match_auto_lock(fg_name.as_deref(), fg_fs, check_fs, &check_apps)
                    } else {
                        None
                    };
                    if let Some(why) = reason {
                        if !auto_locked {
                            auto_locked = true;
                            status.set_auto_lock_reason(Some(why));
                            let out = engine.set_local_lock(true);
                            apply(out, &mut capture, &mut inject, &mut sender, &mut key_stats, &mut input_stats, status).await?;
                            status.set_local_locked(engine.local_locked());
                            status.set_control_state(engine.state());
                        }
                    } else if auto_locked {
                        auto_locked = false;
                        status.set_auto_lock_reason(None);
                        let out = engine.set_local_lock(false);
                        apply(out, &mut capture, &mut inject, &mut sender, &mut key_stats, &mut input_stats, status).await?;
                        status.set_local_locked(engine.local_locked());
                        status.set_control_state(engine.state());
                    }
                }
                let drops = cap_dropped.load(Ordering::Relaxed);
                if drops != previous_drops {
                    return Err("输入队列拥塞，已释放按键并重建连接，避免遗漏抬键。".into());
                }
                previous_drops = drops;
                if checker.checks.permission_revoked.load(Ordering::Acquire) {
                    status.set_phase(ConnectionPhase::PermissionRequired);
                    tracing::warn!(target: "mouseshare::app", reason = ?DisconnectReason::PermissionRevoked, "输入权限已撤销");
                    return Err("辅助功能权限已撤销，已安全释放输入；请重新授权后连接。".into());
                }
                if checker.checks.screen_changed.load(Ordering::Acquire) {
                    return Err("显示器排列或分辨率已变化，正在重新读取屏幕并连接。".into());
                }
                #[cfg(target_os = "macos")]
                if power_state.load(Ordering::Acquire) != 0 {
                    let _ = tokio::time::timeout(std::time::Duration::from_millis(100), sender.stream.send(&Msg::from(ms_proto::Suspend {}))).await;
                    tracing::info!(target: "mouseshare::app", reason = ?DisconnectReason::PeerSuspend, "本机睡眠或唤醒，释放输入并重建会话");
                    break;
                }
            }
            _ = conn.wait_closed() => {
                tracing::warn!(target: "mouseshare::app", reason = ?DisconnectReason::QuicError, "连接断开");
                status.inc_disconnect();
                break;
            }
            _ = hb.tick() => {
                if heartbeat.tick() {
                    tracing::warn!(target: "mouseshare::app", reason = ?DisconnectReason::HeartbeatTimeout, "连续三次无心跳响应");
                    return Err("对端未响应心跳，已释放输入并准备重连。".into());
                }
                seq = seq.wrapping_add(1);
                sender.send(&Msg::from(Ping { seq, t0: 0 }), &mut input_stats).await?;
                // 界面排队的名称同步（本机改名 / 给对方改名），随心跳发出。
                if conn.name_sync() {
                    for message in status.take_name_outbox() {
                        sender.send(&Msg::from(message), &mut input_stats).await?;
                    }
                }
                screen_tick += 1;
                input_stats.rtt.record(conn.rtt());
                if screen_tick.is_multiple_of(5) { input_stats.report(conn); }
                status.set_rtt_ms(conn.rtt_ms());
                // 设置即时生效：每秒重读共享配置，引擎相关项有变化则热应用（无需重启互控）。
                let cur = LiveSettings::from_config(config, peer_os);
                if cur != live {
                    // 布局/主控角色变化先安全返回，再热应用，避免旧影子坐标继续注入。
                    if cur.side != live.side || cur.display_offset != live.display_offset || cur.no_takeover != live.no_takeover {
                        let out = engine.set_local_lock(true);
                        apply(out, &mut capture, &mut inject, &mut sender, &mut key_stats, &mut input_stats, status).await?;
                        engine.set_local_lock(status.local_locked());
                    }
                    cur.apply(&mut engine);
                    inject.set_smooth_scroll(cur.smooth_scroll);
                    if cur.capsule_shortcut != live.capsule_shortcut {
                        capsule_tracker.reset();
                    }
                    live = cur;
                    report_crossing_mode(&engine, conn, status, &mut crossing_shown);
                    tracing::info!(
                        target: "mouseshare::app",
                        side = ?live.side, no_takeover = live.no_takeover,
                        invert_scroll = live.invert_scroll, swap_modifiers = live.swap_modifiers,
                        scroll_speed = live.scroll_speed,
                        edge_push = live.edge_push, return_push = live.return_push,
                        "设置已即时更新"
                    );
                }
                let motion_drops = motion_dropped.load(Ordering::Relaxed);
                if motion_drops != previous_motion_drops {
                    tracing::warn!(
                        target: "mouseshare::app",
                        dropped = motion_drops - previous_motion_drops,
                        "本机输入队列短暂拥塞，已丢弃部分移动/滚轮事件（未丢按键，会话保持）"
                    );
                    previous_motion_drops = motion_drops;
                }
                // T-613 取证：键盘链路计数有变化才打一行（最多 1 行/秒），
                // 两端日志按时间对齐即可定位断链发生在哪一段。
                let drops = cap_dropped.load(Ordering::Relaxed);
                if (key_stats, drops) != key_stats_logged {
                    tracing::info!(
                        target: "mouseshare::app",
                        state = ?engine.state(),
                        cap = key_stats.cap, fwd = key_stats.fwd,
                        recv = key_stats.recv, inj = key_stats.inj,
                        dropped = drops,
                        "键盘链路计数（T-613 取证）"
                    );
                    key_stats_logged = (key_stats, drops);
                }
            }
            Some((captured_at, ev)) = rx.recv() => {
                let prev = engine.state();
                if let InputEvent::Key { key, down } = ev
                    && prev == ms_core::control::ControlState::Local
                    && let Some(binding) = live.capsule_shortcut
                    && capsule_tracker.update(key.0, down, binding)
                {
                    status.notify_capsule_toggle();
                }
                let mut dropped = if file_transfer { drag_tracker.on_local_event(&ev, prev) } else { None };
                let mut out = feed_captured(&mut engine, captured_at, ev, &mut input_stats, &mut key_stats);
                // 发送端合并：网络或循环短暂繁忙时，本机已积压的移动只发最新影子坐标，
                // 不把过时轨迹逐条排队重放；只取已到达事件，不等待凑帧。
                let mut drained = 0;
                while is_pure_motion(&out) && drained < MAX_SEND_COALESCE {
                    let Ok((next_at, next)) = rx.try_recv() else { break };
                    drained += 1;
                    if file_transfer
                        && let Some(files) = drag_tracker.on_local_event(&next, engine.state())
                    {
                        dropped = Some(files);
                    }
                    let next_out = feed_captured(&mut engine, next_at, next, &mut input_stats, &mut key_stats);
                    match coalesce_motion(&mut out, next_out) {
                        Coalesced::Merged(dropped) => {
                            input_stats.send_coalesced = input_stats.send_coalesced.saturating_add(dropped);
                        }
                        Coalesced::Boundary(earlier) => {
                            apply(earlier, &mut capture, &mut inject, &mut sender, &mut key_stats, &mut input_stats, status).await?;
                            break;
                        }
                    }
                }
                let now = engine.state();
                apply(out, &mut capture, &mut inject, &mut sender, &mut key_stats, &mut input_stats, status).await?;
                if !auto_locked {
                    manual_locked = engine.local_locked();
                } else if !engine.local_locked() {
                    // 用户按快捷键手动解除了自动锁定。
                    auto_locked = false;
                    manual_locked = false;
                    status.set_auto_lock_reason(None);
                }
                status.set_local_locked(engine.local_locked());
                // Phase 3：边缘推挤蓄力光弧（节流：进度变化 >= 3% 或归零时通知 UI）。
                if let Some((_, pos, tension)) = engine.edge_tension() {
                    if (tension - last_tension).abs() >= 0.03 {
                        status.notify_edge_tension(pos.x, pos.y, tension);
                        last_tension = tension;
                    }
                } else if last_tension > 0.0 {
                    status.notify_edge_tension(0.0, 0.0, 0.0);
                    last_tension = 0.0;
                }
                if prev != now {
                    status.set_control_state(now);
                    drag_tracker.on_transition(prev, now);
                }
                clip::on_transition(prev, now, conn, files_link, clip_read.as_mut(), &clip_state, file_transfer);
                // 刚带着文件进入对端：让对端在光标旁显示文件图标。
                if let Some(files) = drag_tracker.take_carry_started()
                    && conn.drag_feedback()
                {
                    sender.send(&Msg::from(ms_proto::DragCarry { files }), &mut input_stats).await?;
                }
                // 在对端松手：左键抬起已随上面的 apply 发出，再告知落点并发送文件。
                match dropped {
                    Some(crate::drag::LocalOutcome::Drop(files)) => {
                        send_drag_drop(conn, files_link, &mut sender, &mut input_stats, files).await?;
                    }
                    Some(crate::drag::LocalOutcome::Pull(ids)) => {
                        // 对端暂存的拖放文件在本机松手：先登记并解析落点，再请对端发送。
                        landed = true;
                        resolve_drop_here(platform, ids.clone());
                        sender.send(&Msg::from(ms_proto::DragPull { files: ids }), &mut input_stats).await?;
                    }
                    None => {}
                }
            }
            r = receiver.recv(engine.peer_motion_sequence(), engine.state() == ms_core::control::ControlState::Controlled) => {
                let r = r.map(|received| received.map(|received| {
                    if let Msg::MouseMove(motion) = &received.message {
                        input_stats.merged = input_stats.merged.saturating_add(received.coalesced);
                        input_stats.received_moves = input_stats.received_moves.saturating_add(received.coalesced + 1);
                        input_stats.note_peer_motion(motion.seq, received.sent_us);
                    }
                    received.message
                }));
                match r {
                    Ok(Some(Msg::Ping(p))) => {
                        sender.send(&Msg::from(Pong { seq: p.seq, t0: p.t0 }), &mut input_stats).await?;
                    }
                    Ok(Some(Msg::Pong(_))) => heartbeat.on_pong(),
                    Ok(Some(Msg::Suspend(_))) => {
                        tracing::info!(target: "mouseshare::app", reason = ?DisconnectReason::PeerSuspend, "对端睡眠");
                        break;
                    }
                    Ok(Some(Msg::ScreenInfo(_))) => return Err("对端屏幕发生变化，正在重连。".into()),
                    Ok(Some(Msg::DeviceName(message))) => {
                        let name = crate::devices::sanitize_device_name(&message.name);
                        if !name.is_empty() {
                            tracing::info!(target: "mouseshare::app", %name, yours = message.yours, "名称同步");
                            if message.yours {
                                status.request_local_rename(name);
                            } else if let Some(fp) = conn.peer_fingerprint() {
                                status.report_peer_name(fp, name);
                            }
                        }
                    }
                    Ok(Some(Msg::DragDrop(drop))) => {
                        // 对端拖着文件在本机松手：先登记，再在阻塞线程上求光标下的文件夹。
                        peer_carry = None;
                        landed = true;
                        resolve_drop_here(platform, drop.files);
                    }
                    Ok(Some(Msg::DragCarry(carry))) => {
                        peer_carry = (carry.files > 0).then_some(carry.files);
                    }
                    Ok(Some(Msg::DragHold(hold))) => {
                        tracing::info!(target: "mouseshare::clip", files = hold.files.len(), "对端拖着文件回到本机，等本机松手");
                        drag_tracker.on_drag_hold(hold.files);
                    }
                    Ok(Some(Msg::DragPull(pull))) => {
                        let files = drag_tracker.take_held(&pull.files);
                        tracing::info!(target: "mouseshare::clip", files = files.len(), "对端已松手，发送暂存的拖放文件");
                        if !files.is_empty() {
                            crate::xfer::spawn_send_with_ids(files_link, files);
                        }
                    }
                    Ok(Some(Msg::PlatformInfo(info))) => {
                        let os = match info.os {
                            ms_proto::OS_WINDOWS | ms_proto::OS_MACOS | ms_proto::OS_LINUX => Some(info.os),
                            _ => None,
                        };
                        tracing::info!(target: "mouseshare::app", peer_os = ?os, same_os = (os == Some(LOCAL_OS)), "对端操作系统");
                        peer_os = os;
                        status.set_peer_os(os);
                        // Windows 键盘控制本机时，单按 Shift 切换中英输入法（Windows 微软拼音习惯，F-1062）。
                        inject.set_shift_toggles_input_source(os == Some(ms_proto::OS_WINDOWS));
                        // 立即按对端系统重算设置（修饰键映射、发起权），不等下一次心跳。
                        let cur = LiveSettings::from_config(config, peer_os);
                        if cur != live {
                            cur.apply(&mut engine);
                            live = cur;
                        }
                    }
                    Ok(Some(Msg::AlignGuide(guide))) => {
                        if guide_showing != guide.on {
                            tracing::info!(target: "mouseshare::app", on = guide.on, edge = ?guide.edge, ratio = guide.ratio, "对齐参考线：对端请求显示");
                            guide_showing = guide.on;
                        }
                        status.notify_align_guide(guide);
                    }
                    Ok(Some(Msg::PeripheralBattery(report))) => {
                        let (own, items) = crate::battery::from_wire(&report);
                        if let Some(fp) = status.peer_fingerprint() {
                            tracing::info!(target: "mouseshare::app", own = ?own, count = items.len(), "电量：收到对端报告");
                            status.set_peer_battery_report(crate::status::PeerBatteryReport {
                                fingerprint_hex: fp.iter().map(|b| format!("{b:02x}")).collect(),
                                own,
                                items,
                            });
                        } else {
                            tracing::warn!(target: "mouseshare::app", "电量：收到对端报告但对端指纹未知，忽略");
                        }
                    }
                    Ok(Some(Msg::DisplayPhysical(info))) => {
                        let monitors = info
                            .monitors
                            .iter()
                            .take(ms_proto::MAX_PHYSICAL_MONITORS)
                            .map(|m| ms_core::physical::Monitor {
                                rect: Rect { x: m.rect.x, y: m.rect.y, w: m.rect.w, h: m.rect.h },
                                width_mm: f64::from(m.width_mm),
                                height_mm: f64::from(m.height_mm),
                            })
                            .collect::<Vec<_>>();
                        for m in &monitors {
                            tracing::info!(target: "mouseshare::app", rect = ?m.rect, width_mm = m.width_mm, height_mm = m.height_mm, "对端显示器物理尺寸");
                        }
                        engine.set_peer_physical(monitors);
                        report_crossing_mode(&engine, conn, status, &mut crossing_shown);
                    }
                    Ok(Some(Msg::DeviceInfo(info))) => {
                        let model = crate::device_model::DeviceModel::from_wire(&info);
                        tracing::info!(target: "mouseshare::app", name = %model.name, form = ?model.form, "对端机型");
                        if let Some(fp) = conn.peer_fingerprint() {
                            status.set_peer_model(fp, model);
                        }
                    }
                    Ok(Some(msg)) => {
                        if matches!(msg, Msg::KeyEvent(_)) {
                            key_stats.recv += 1;
                        }
                        // 被控端拖着文件被收回控制：须在 ReleaseAll 注入左键抬起之前取消本机拖放，
                        // 否则文件会落在本机屏幕边缘。只对支持暂存的对端（v7）启用。
                        if file_transfer
                            && conn.drag_hold()
                            && let Some(ids) = drag_tracker.on_peer_message(&msg, engine.state())
                        {
                            // 接收窗口会自己抬起拖住的左键：别让随后的 ReleaseAll 先把文件放在本机屏幕边缘。
                            if drag_tracker.take_bridge_releases() {
                                inject.forget_button(ms_platform::Button::Left);
                            }
                            sender.send(&Msg::from(ms_proto::DragHold { files: ids }), &mut input_stats).await?;
                        }
                        let prev = engine.state();
                        let out = engine.feed_peer(msg);
                        let now = engine.state();
                        apply(out, &mut capture, &mut inject, &mut sender, &mut key_stats, &mut input_stats, status).await?;
                status.set_local_locked(engine.local_locked());
                        if prev != now {
                            status.set_control_state(now);
                            drag_tracker.on_transition(prev, now);
                        }
                        clip::on_transition(prev, now, conn, files_link, clip_read.as_mut(), &clip_state, file_transfer);
                    }
                    _ => {
                        tracing::warn!(target: "mouseshare::app", reason = ?DisconnectReason::PeerShutdown, "接收流结束");
                        status.inc_disconnect();
                        break;
                    }
                }
            }
        }
    }

    Ok(())
    }.await;

    if badge_shown.is_some() {
        status.notify_drag_badge(crate::status::DragBadgeState::Hidden);
    }
    // 所有退出（包括注入/网络错误）都经过同一无网络等待的安全事务。
    let _ = engine.on_disconnect();
    let cleanup_errors = session_safety::cleanup(capture.as_mut(), inject.as_mut());
    for error in cleanup_errors {
        tracing::warn!(target: "mouseshare::app", %error, "输入清理失败，继续释放其余状态");
    }
    input_stats.report(conn);
    conn.close();
    if let Some(handle) = file_link_acceptor {
        handle.abort();
        let _ = handle.await;
    }
    if let Some(mut handle) = receiver_handle
        && tokio::time::timeout(std::time::Duration::from_secs(1), &mut handle)
            .await
            .is_err()
    {
        handle.abort();
        let _ = handle.await;
    }
    status.set_connected(false);
    status.set_peer_os(None);
    status.set_crossing_mode(None);
    status.set_physical_layout(None);
    let _ = status.take_align_guide();
    status.notify_align_guide(ms_proto::AlignGuide {
        edge: ms_proto::Edge::Left,
        ratio: 0.0,
        on: false,
    });
    tracing::info!(target: "mouseshare::app", "会话已按安全顺序清理");
    session_result
}

async fn send_bounded(stream: &mut MsgSendStream, msg: &Msg) -> Result<(), String> {
    tokio::time::timeout(std::time::Duration::from_millis(500), stream.send(msg))
        .await
        .map_err(|_| "网络发送超时，已停止本轮控制。".to_owned())?
        .map_err(|e| format!("网络发送失败：{e}"))
}

async fn send_measured(
    stream: &mut MsgSendStream,
    msg: &Msg,
    stats: &mut InputPerformance,
) -> Result<(), String> {
    let started = std::time::Instant::now();
    let result = send_bounded(stream, msg).await;
    stats.send_wait.record_since(started);
    result
}

/// 拖放文件将落在本机光标处：立即登记（文件先到也会等待），再在阻塞线程上求光标下
/// 的文件夹（Windows 资源管理器 / 桌面；解析不到落默认接收目录）。
fn resolve_drop_here<P: Platform + Clone + Send + 'static>(platform: &P, ids: Vec<uuid::Uuid>) {
    crate::xfer::begin_drop(&ids);
    let platform = platform.clone();
    tokio::spawn(async move {
        let target = tokio::task::spawn_blocking(move || platform.drag().drop_target_at_cursor())
            .await
            .ok()
            .flatten();
        tracing::info!(
            target: "mouseshare::clip",
            files = ids.len(),
            folder = ?target.as_ref().map(|t| &t.folder),
            kind = ?target.as_ref().map(|t| t.kind),
            "跨屏拖放落点"
        );
        crate::xfer::finish_drop(&ids, target);
    });
}

/// 在对端松手交出拖着的文件：对端支持拖放（v6）时先发 DragDrop 告知文件 id，
/// 再按同一批 id 发文件，对端落到光标下的文件夹；旧版对端按粘贴式落到接收目录。
async fn send_drag_drop(
    conn: &Conn,
    files_link: &Arc<crate::xfer::FileLink>,
    sender: &mut InputSender,
    stats: &mut InputPerformance,
    files: Vec<PathBuf>,
) -> Result<(), String> {
    let files: Vec<(PathBuf, uuid::Uuid)> = files
        .into_iter()
        .map(|path| (path, uuid::Uuid::new_v4()))
        .collect();
    if conn.drag_drop() {
        let ids = files.iter().map(|(_, id)| *id).collect();
        sender
            .send(&Msg::from(ms_proto::DragDrop { files: ids }), stats)
            .await?;
    } else {
        tracing::info!(target: "mouseshare::clip", "对端版本不支持拖放落点，文件改落到对端接收目录");
    }
    crate::xfer::spawn_send_with_ids(files_link, files);
    Ok(())
}

/// 接受对端拨入的文件专用连接：只认本次会话对端的证书指纹，其余（含其他设备的
/// 主连接请求）关闭，对端稍后自动重试。每条文件连接复用剪贴板接收分发器。
fn spawn_file_link_acceptor<P: Platform + Clone + Send + 'static>(
    ep: Endpoint,
    peer: Option<[u8; 32]>,
    platform: P,
    clip_state: clip::SharedClipState,
    running: Arc<AtomicBool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut receivers = ReceiverSet(Vec::new());
        while let Some(accepted) = ep.accept().await {
            let Ok(conn) = accepted else { continue };
            if !conn.is_file_link() || peer.is_none() || conn.peer_fingerprint() != peer {
                tracing::debug!(target: "mouseshare::app", remote = %conn.remote_addr(), "会话期间拒绝非本对端文件连接的入站连接");
                conn.close();
                continue;
            }
            match clip::spawn_receiver(conn, &platform, clip_state.clone(), running.clone()) {
                Ok(handle) => {
                    receivers.0.retain(|h| !h.is_finished());
                    receivers.0.push(handle);
                }
                Err(error) => {
                    tracing::warn!(target: "mouseshare::app", %error, "文件专用连接接收不可用");
                }
            }
        }
    })
}

/// 文件连接接收任务集合：接受任务被 abort 时随之 drop，逐个中止接收任务。
struct ReceiverSet(Vec<tokio::task::JoinHandle<()>>);

impl Drop for ReceiverSet {
    fn drop(&mut self) {
        for handle in &self.0 {
            handle.abort();
        }
    }
}

/// 本机动作先执行，再进行有界网络发送；本机恢复不等待已死连接。
async fn apply(
    out: EngineOut,
    capture: &mut Box<dyn InputCapture>,
    inject: &mut Box<dyn InputInject>,
    sender: &mut InputSender,
    key_stats: &mut KeyLinkStats,
    input_stats: &mut InputPerformance,
    status: &ConnStatus,
) -> Result<(), String> {
    let started = std::time::Instant::now();
    if !out.inject.is_empty() || !out.to_peer.is_empty() {
        // 跨机键鼠正在进行：文件发送据此限速让路（input_activity）。
        crate::input_activity::mark();
    }
    let result = session_safety::apply_platform(&out, capture.as_mut(), inject.as_mut());
    if !out.inject.is_empty() || !out.actions.is_empty() {
        input_stats.platform_apply.record_since(started);
    }
    key_stats.inj += result?;
    // 显式定位只发生在入屏（被控端入口）与交还控制（回到离开点）：光标此刻刚穿过
    // 屏幕边界，通知界面在落点播放穿越提示。移动/按键不经过这里，热路径不受影响。
    for cmd in &out.inject {
        if let ms_core::engine::Inject::WarpTo { x, y } = *cmd {
            status.notify_crossing(x, y);
        }
    }
    for msg in out.to_peer {
        sender.send(&msg, input_stats).await?;
        if matches!(msg, Msg::KeyEvent(_)) {
            key_stats.fwd += 1;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn snap(max_us: u64) -> crate::input_metrics::LatencySnapshot {
        crate::input_metrics::LatencySnapshot {
            count: u64::from(max_us > 0),
            p50_upper_us: max_us,
            p95_upper_us: max_us,
            p99_upper_us: max_us,
            max_us,
        }
    }

    #[test]
    fn 链路窗口只有异常才写日志_另每十分钟一条心跳() {
        let calm = LinkWindow {
            rtt: snap(12_000),
            one_way_excess: snap(3_000),
            resume_first: snap(8_000),
            hitches: 0,
            packets_lost: 0,
        };
        assert!(!calm.noteworthy(), "延迟正常、无卡顿无丢包：不写");
        assert!(LinkWindow { hitches: 1, ..calm }.noteworthy(), "有卡顿");
        assert!(
            LinkWindow {
                packets_lost: 2,
                ..calm
            }
            .noteworthy(),
            "有丢包"
        );
        assert!(
            LinkWindow {
                rtt: snap(80_000),
                ..calm
            }
            .noteworthy(),
            "往返尖峰"
        );
        assert!(
            LinkWindow {
                one_way_excess: snap(40_000),
                ..calm
            }
            .noteworthy(),
            "单程排队"
        );
        assert!(
            LinkWindow {
                resume_first: snap(60_000),
                ..calm
            }
            .noteworthy(),
            "停手后首帧慢"
        );
        // 5 秒一个窗口：第 120 个（10 分钟）无论如何写一条，其余平静窗口不写。
        let mut beat = LogHeartbeat::default();
        let logged: Vec<bool> = (0..240).map(|_| beat.tick()).collect();
        assert_eq!(logged.iter().filter(|b| **b).count(), 2);
        assert!(logged[119] && logged[239]);
    }

    fn nearby_peer(id: &str, busy: bool) -> ms_net::PeerInfo {
        ms_net::PeerInfo {
            device_id: id.into(),
            name: "书房电脑".into(),
            proto_ver: 1,
            addrs: vec!["192.168.1.20".parse().unwrap()],
            port: 53728,
            model: None,
            form: None,
            os: None,
            busy,
            battery: None,
            peripherals: Vec::new(),
        }
    }

    #[test]
    fn 停手后首帧与第5帧分开统计_兜底重发同序号不计() {
        let mut stats = InputPerformance::default();
        let start = std::time::Instant::now();
        let at = |ms: u64| start + std::time::Duration::from_millis(ms);
        // 对端时钟与本端同步推进；第 1 帧单程 3ms（基准），其后 2ms 间隔、单程 3ms。
        let feed = |stats: &mut InputPerformance, seq: u32, ms: u64, one_way_ms: u64| {
            let sent = u32::try_from((ms - one_way_ms) * 1_000).unwrap();
            stats.note_peer_motion_at(seq, Some(sent), at(ms));
        };
        for (seq, ms) in (1..=6).zip((10..).step_by(2)) {
            feed(&mut stats, seq, ms, 3);
        }
        // 兜底帧与第 6 帧同序号：不重复计入。
        feed(&mut stats, 6, 60, 3);
        // 停手 500ms 后恢复：首帧单程 30ms（唤醒慢 27ms），第 5 帧回到 3ms。
        feed(&mut stats, 7, 560, 30);
        for (seq, ms) in (8..=11).zip((562..).step_by(2)) {
            feed(&mut stats, seq, ms, 3);
        }
        let first = stats.resume_first.take();
        let settled = stats.resume_settled.take();
        assert_eq!(first.count, 2, "会话开始与停手后各一次首帧");
        assert_eq!(first.max_us, 27_000);
        assert_eq!(settled.count, 2);
        assert_eq!(settled.max_us, 0);
    }

    #[test]
    fn 附近设备_主动连接规则() {
        let own = "1".repeat(32);
        let known_id = "a".repeat(32);
        let new_id = "b".repeat(32);
        let mut trust = TrustStore::new();
        // 全新安装：自动连发现的设备（进入首次配对）
        assert!(should_dial(
            &nearby_peer(&new_id, false),
            &own,
            false,
            None,
            None,
            &trust
        ));
        // 使用中或设备号更小的不主动连
        assert!(!should_dial(
            &nearby_peer(&new_id, true),
            &own,
            false,
            None,
            None,
            &trust
        ));
        assert!(!should_dial(
            &nearby_peer(&own, false),
            &"f".repeat(32),
            false,
            None,
            None,
            &trust
        ));
        let mut fp = [0xaa_u8; 32];
        fp[31] = 1;
        trust.trust(&fp);
        assert!(trust.contains_discovery_id(&known_id));
        // 已有配对：平时只连已配对，不撞陌生设备
        assert!(should_dial(
            &nearby_peer(&known_id, false),
            &own,
            false,
            None,
            None,
            &trust
        ));
        assert!(!should_dial(
            &nearby_peer(&new_id, false),
            &own,
            false,
            None,
            None,
            &trust
        ));
        // 点了配对：只连那台未配对设备
        assert!(should_dial(
            &nearby_peer(&new_id, false),
            &own,
            true,
            Some(&new_id),
            None,
            &trust
        ));
        assert!(!should_dial(
            &nearby_peer(&known_id, false),
            &own,
            true,
            Some(&new_id),
            None,
            &trust
        ));
        // 添加模式：任意未配对设备
        assert!(should_dial(
            &nearby_peer(&new_id, false),
            &own,
            true,
            None,
            None,
            &trust
        ));
        assert!(!should_dial(
            &nearby_peer(&known_id, false),
            &own,
            true,
            None,
            None,
            &trust
        ));
        // 已选目标只连目标
        let target = format!("{known_id}{}", "0".repeat(32));
        assert!(should_dial(
            &nearby_peer(&known_id, false),
            &own,
            false,
            None,
            Some(&target),
            &trust
        ));
    }

    fn scratch_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/ui-status-tests")
            .join(uuid::Uuid::new_v4().to_string())
    }

    #[test]
    fn 队列丢弃_仅按键点击需重建会话_移动滚轮只计数() {
        assert!(drop_breaks_session(&InputEvent::Key {
            key: ms_platform::HidKey(4),
            down: false,
        }));
        assert!(drop_breaks_session(&InputEvent::Button {
            btn: ms_platform::Button::Left,
            down: false,
        }));
        assert!(!drop_breaks_session(&InputEvent::MouseMove {
            dx: 1.0,
            dy: 0.0,
            ax: 0.0,
            ay: 0.0,
        }));
        assert!(!drop_breaks_session(&InputEvent::Scroll {
            dx: 0.0,
            dy: 1.0,
            precise: false,
        }));
    }

    #[test]
    fn 移动路由_仅悬停移动走数据报_拖动与其他消息走可靠流() {
        let mv = Msg::MouseMove(ms_proto::MouseMove {
            seq: 1,
            x: 0.0,
            y: 0.0,
        });
        let down = Msg::MouseButton(ms_proto::MouseButton {
            btn: 0,
            down: true,
            shadow: (0.0, 0.0),
        });
        let up = Msg::MouseButton(ms_proto::MouseButton {
            btn: 0,
            down: false,
            shadow: (0.0, 0.0),
        });
        assert!(motion_via_datagram(true, 0, &mv));
        assert!(!motion_via_datagram(false, 0, &mv), "旧版对端只走可靠流");
        assert!(!motion_via_datagram(true, 0, &down));
        let held = track_buttons(0, &down);
        assert_ne!(held, 0);
        assert!(
            !motion_via_datagram(true, held, &mv),
            "拖动期间保持有序可靠"
        );
        assert_eq!(track_buttons(held, &up), 0);
        assert_eq!(
            track_buttons(held, &Msg::ReleaseAll(ms_proto::ReleaseAll {})),
            0
        );
        assert_eq!(
            track_buttons(held, &Msg::LeaveScreen(ms_proto::LeaveScreen {})),
            0
        );
        assert!(seq_newer(2, 1) && !seq_newer(1, 2) && seq_newer(0, u32::MAX));
    }

    fn motion_out(seq: u32) -> EngineOut {
        let mut out = EngineOut::default();
        out.to_peer.push(Msg::MouseMove(ms_proto::MouseMove {
            seq,
            x: seq as f32,
            y: 1.0,
        }));
        out
    }

    #[test]
    fn 发送端合并_积压移动只发最新坐标_边界保持原顺序() {
        let mut current = motion_out(1);
        assert!(is_pure_motion(&current));
        assert!(matches!(
            coalesce_motion(&mut current, motion_out(2)),
            Coalesced::Merged(1)
        ));
        assert!(matches!(
            coalesce_motion(&mut current, motion_out(3)),
            Coalesced::Merged(1)
        ));
        assert_eq!(current.to_peer, motion_out(3).to_peer, "只保留最新影子坐标");

        // 按键是边界：先交出旧移动输出按原顺序执行，再处理按键，不得越过或丢弃。
        let mut key = EngineOut::default();
        key.to_peer.push(Msg::KeyEvent(ms_proto::KeyEvent {
            hid: 4,
            down: true,
            shadow: (3.0, 1.0),
        }));
        let Coalesced::Boundary(earlier) = coalesce_motion(&mut current, key) else {
            panic!("按键不能被合并");
        };
        assert_eq!(earlier.to_peer, motion_out(3).to_peer);
        assert!(matches!(current.to_peer.as_slice(), [Msg::KeyEvent(_)]));
        assert!(!is_pure_motion(&current), "按键输出不得再吞并后续移动");

        // 带本机注入或动作（如交还时还原光标）的移动输出、空输出都不是纯移动。
        let mut warp = motion_out(4);
        warp.inject
            .push(ms_core::engine::Inject::WarpTo { x: 0.0, y: 0.0 });
        assert!(!is_pure_motion(&warp));
        assert!(!is_pure_motion(&EngineOut::default()));
        let mut current = motion_out(5);
        assert!(matches!(
            coalesce_motion(&mut current, warp),
            Coalesced::Boundary(_)
        ));
    }

    #[test]
    fn 解除配对仅清信任文件且重复操作成功() {
        let dir = scratch_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let trust = dir.join("trust.json");
        let cert = dir.join("cert.der");
        let key = dir.join("key.der");
        std::fs::write(&trust, b"paired").unwrap();
        std::fs::write(&cert, b"certificate").unwrap();
        std::fs::write(&key, b"private key").unwrap();
        assert_eq!(clear_trust_file(&trust), Ok(()));
        assert!(!trust.exists());
        assert_eq!(std::fs::read(&cert).unwrap(), b"certificate");
        assert_eq!(std::fs::read(&key).unwrap(), b"private key");
        assert_eq!(clear_trust_file(&trust), Ok(()));
        assert!(clear_trust_file(&dir).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 私密文件原子覆盖_权限仅本人_失败不留临时文件() {
        let dir = scratch_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("key.der");
        // 上次异常退出残留的临时文件不能影响本次写入与权限。
        std::fs::write(dir.join("key.der.tmp"), b"stale").unwrap();
        write_private(&path, b"old").unwrap();
        write_private(&path, b"new-secret").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new-secret");
        assert!(!dir.join("key.der.tmp").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "私钥文件必须仅当前用户可读写");
        }
        // 目标无法替换（是目录）时报错，原目标保持不变且不留临时文件。
        let blocked = dir.join("blocked");
        std::fs::create_dir(&blocked).unwrap();
        assert!(write_private(&blocked, b"x").is_err());
        assert!(blocked.is_dir());
        assert!(!dir.join("blocked.tmp").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 身份首次生成落盘后复用_半对残留时重建完整一对() {
        let dir = scratch_dir();
        let first = load_or_create_identity_in(Some(&dir)).unwrap();
        assert!(dir.join("cert.der").exists() && dir.join("key.der").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(dir.join("key.der"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let again = load_or_create_identity_in(Some(&dir)).unwrap();
        assert_eq!(first.fingerprint(), again.fingerprint());
        // 模拟上次在写证书前中断：只剩私钥时必须重建完整一对，不能拼出不匹配身份。
        std::fs::remove_file(dir.join("cert.der")).unwrap();
        let rebuilt = load_or_create_identity_in(Some(&dir)).unwrap();
        assert_ne!(rebuilt.fingerprint(), first.fingerprint());
        let reloaded = load_or_create_identity_in(Some(&dir)).unwrap();
        assert_eq!(rebuilt.fingerprint(), reloaded.fingerprint());
        // 配置目录不可写（被同名文件占用）时明确报错，不伪装已保存。
        let occupied = dir.join("occupied");
        std::fs::write(&occupied, b"file").unwrap();
        assert!(load_or_create_identity_in(Some(&occupied)).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 无头模式默认不自动信任首个对端_显式参数才保存() {
        for allowed in [false, true] {
            let (_a, _b, connection, _accepted, own, peer) = loopback_pair().await;
            let dir = scratch_dir();
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("trust.json");
            let status = ConnStatus::new();
            status.allow_headless_first_pair(allowed);
            let running = AtomicBool::new(true);
            let result = check_trust(
                &connection,
                &own,
                Some(&path),
                &mut std::collections::HashSet::new(),
                &running,
                &status,
            )
            .await;
            if allowed {
                assert_eq!(result, Ok(true));
                assert!(
                    TrustStore::from_bytes(&std::fs::read(&path).unwrap())
                        .is_trusted(&peer.fingerprint())
                );
            } else {
                assert_eq!(result, Ok(false));
                assert!(!path.exists(), "未显式允许时不可写入信任");
            }
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    async fn loopback_pair() -> (Endpoint, Endpoint, Conn, Conn, Identity, Identity) {
        let own = Identity::generate().unwrap();
        let peer = Identity::generate().unwrap();
        let own_ep = Endpoint::new("127.0.0.1:0".parse().unwrap(), &own).unwrap();
        let peer_ep = Endpoint::new("127.0.0.1:0".parse().unwrap(), &peer).unwrap();
        let (connection, accepted) = tokio::join!(
            own_ep.connect(peer_ep.local_addr().unwrap()),
            peer_ep.accept(),
        );
        (
            own_ep,
            peer_ep,
            connection.unwrap(),
            accepted.unwrap().unwrap(),
            own,
            peer,
        )
    }

    #[tokio::test]
    async fn 图形界面首次配对须确认且拒绝不保存信任() {
        for approved in [false, true] {
            let (_own_ep, _peer_ep, connection, accepted, own, peer) = loopback_pair().await;
            let expected_sas = accepted.compute_sas(&peer.fingerprint()).unwrap();
            let dir = scratch_dir();
            std::fs::create_dir_all(&dir).unwrap();
            let trust_path = dir.join("trust.json");
            let status = Arc::new(ConnStatus::new());
            status.require_pairing_confirmation(true);
            let running = Arc::new(AtomicBool::new(true));
            let check = tokio::spawn({
                let status = Arc::clone(&status);
                let running = Arc::clone(&running);
                let trust_path = trust_path.clone();
                async move {
                    check_trust(
                        &connection,
                        &own,
                        Some(&trust_path),
                        &mut std::collections::HashSet::new(),
                        &running,
                        &status,
                    )
                    .await
                }
            });
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                while status.pending_pairing().is_none() {
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
            assert_eq!(status.phase(), ConnectionPhase::Pairing);
            assert_eq!(status.pending_pairing().unwrap().sas, expected_sas);
            assert!(!trust_path.exists(), "尚未确认时不可保存对端身份");
            assert!(!status.connected(), "尚未确认时不可显示为键鼠已就绪");
            assert!(!check.is_finished(), "尚未确认时不可进入互控会话");

            status.decide_pairing(approved);
            let result = tokio::time::timeout(std::time::Duration::from_secs(2), check)
                .await
                .unwrap()
                .unwrap();
            assert!(status.pending_pairing().is_none());
            if approved {
                assert_eq!(result, Ok(true));
                assert!(
                    TrustStore::from_bytes(&std::fs::read(&trust_path).unwrap())
                        .is_trusted(&peer.fingerprint())
                );
            } else {
                assert!(result.is_err());
                assert!(!trust_path.exists(), "拒绝后不可保留隐式信任");
                assert!(status.last_error().unwrap().contains("已取消本次配对"));
            }
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[tokio::test]
    async fn 配对等待响应停止与超时() {
        let (_own_ep, _peer_ep, connection, _accepted, _own, _peer) = loopback_pair().await;
        let status = ConnStatus::new();
        let running = AtomicBool::new(false);
        assert_eq!(
            wait_for_pairing(&connection, &running, &status).await,
            PairingOutcome::Stopped
        );
        running.store(true, Ordering::Release);
        assert_eq!(
            wait_for_pairing_until(&connection, &running, &status, tokio::time::Instant::now(),)
                .await,
            PairingOutcome::TimedOut
        );
    }

    #[tokio::test]
    async fn 已有信任只能经显式添加与确认接纳新设备_损坏记录不降级为空() {
        let (_a, _b, connection, _accepted, own, peer) = loopback_pair().await;
        let dir = scratch_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("trust.json");
        let mut trust = TrustStore::new();
        trust.trust(&[42; 32]);
        std::fs::write(&path, trust.to_bytes()).unwrap();
        let status = ConnStatus::new();
        status.require_pairing_confirmation(true);
        let running = AtomicBool::new(true);
        let mut rejected = std::collections::HashSet::new();
        assert!(
            !check_trust(
                &connection,
                &own,
                Some(&path),
                &mut rejected,
                &running,
                &status
            )
            .await
            .unwrap()
        );
        assert!(status.pending_pairing().is_none());
        status.allow_add_device(true);
        let approve = async {
            while status.pending_pairing().is_none() {
                tokio::task::yield_now().await;
            }
            status.decide_pairing(true);
        };
        let (result, _) = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            tokio::join!(
                check_trust(
                    &connection,
                    &own,
                    Some(&path),
                    &mut rejected,
                    &running,
                    &status
                ),
                approve
            )
        })
        .await
        .unwrap();
        assert!(result.unwrap());
        let saved = TrustStore::from_bytes(&std::fs::read(&path).unwrap());
        assert!(saved.is_trusted(&[42; 32]) && saved.is_trusted(&peer.fingerprint()));
        assert!(!status.adding_device());
        std::fs::write(&path, b"broken-json").unwrap();
        assert!(
            check_trust(
                &connection,
                &own,
                Some(&path),
                &mut rejected,
                &running,
                &status
            )
            .await
            .is_err()
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"broken-json");
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn stop_soon(running: Arc<AtomicBool>) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            running.store(false, Ordering::Release);
        })
    }

    #[tokio::test]
    async fn 停止能取消尚未收到控制流的握手() {
        let (_own_ep, _peer_ep, connection, _accepted, _own, _peer) = loopback_pair().await;
        // 对端只建立 TLS、尚未发出控制流，模拟另一端还在等待人工核对配对码。
        let running = Arc::new(AtomicBool::new(true));
        let stop = stop_soon(Arc::clone(&running));
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            before_capture_or_stop(connection.accept_msg_stream(), &running),
        )
        .await
        .unwrap();
        assert!(result.is_none(), "停止后不能继续等人工配对或占用监听端口");
        stop.await.unwrap();
    }

    #[tokio::test]
    async fn 停止能取消控制流中尚未收到消息的握手() {
        let (_own_ep, _peer_ep, connection, accepted, _own, _peer) = loopback_pair().await;
        let mut sender = accepted.open_msg_stream().await.unwrap();
        sender
            .send(&Msg::from(Ping { seq: 1, t0: 0 }))
            .await
            .unwrap();
        let mut receiver = connection.accept_msg_stream().await.unwrap();
        assert!(matches!(receiver.recv().await.unwrap(), Some(Msg::Ping(_))));
        // QUIC 控制流存在但下一条帧迟迟未到，覆盖 recv() 阶段的停止行为。
        let running = Arc::new(AtomicBool::new(true));
        let stop = stop_soon(Arc::clone(&running));
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            before_capture_or_stop(receiver.recv(), &running),
        )
        .await
        .unwrap();
        assert!(result.is_none(), "停止后不能继续等待 ScreenInfo");
        stop.await.unwrap();
    }

    #[test]
    fn 正常暂停统一清理错误而失败保留可见提示() {
        let status = ConnStatus::new();
        status.set_error("连接失败，正在重试");
        assert!(finish_run(Ok(()), &status));
        assert_eq!(status.last_error(), None);
        assert!(!status.connected());

        status.set_error("请在 Mac 端授予辅助功能权限");
        assert!(!finish_run(Err("internal detail".into()), &status));
        assert_eq!(
            status.last_error().as_deref(),
            Some("请在 Mac 端授予辅助功能权限")
        );

        status.clear_error();
        assert!(!finish_run(Err("internal detail".into()), &status));
        let error = status.last_error().unwrap();
        assert!(error.contains("连接服务启动失败"));
        assert!(!error.contains("internal detail"));
    }

    #[test]
    fn 非法连接地址在启动前退出并保留可见错误() {
        let args = Args {
            connect: Some("private pasted text".into()),
            ..Args::default()
        };
        let status = Arc::new(ConnStatus::new());
        let config = Arc::new(Mutex::new(Config::from_args(&args)));
        assert!(!run_until(
            &args,
            config,
            Arc::new(AtomicBool::new(true)),
            Arc::clone(&status),
        ));
        assert!(!status.connected());
        let error = status.last_error().unwrap();
        assert!(error.contains("有效的局域网 IPv4"));
        assert!(!error.contains("private pasted text"));
    }

    fn cfg(side: &str, no_takeover: bool, invert: bool, swap: bool) -> Arc<Mutex<Config>> {
        Arc::new(Mutex::new(Config {
            side: side.into(),
            no_takeover,
            invert_scroll: invert,
            swap_modifiers: swap,
            ..Config::default()
        }))
    }

    #[test]
    fn live_settings_读取与变更检测() {
        let c = cfg("left", true, false, true);
        let s = LiveSettings::from_config(&c, None);
        assert_eq!(s.side, Edge::Left);
        assert!(s.no_takeover && !s.invert_scroll && s.swap_modifiers);
        // 无变化 → 相等（不触发热应用）
        assert_eq!(s, LiveSettings::from_config(&c, None));
        assert_eq!(s.edge_push, 100.0, "edge_push 默认 100");
        assert_eq!(s.return_push, 60.0, "return_push 默认 60");
        assert_eq!(s.scroll_speed, 1.0, "scroll_speed 默认 1.0");
        // 改一项 → 不等（触发热应用）
        c.lock().unwrap().invert_scroll = true;
        let s2 = LiveSettings::from_config(&c, None);
        assert_ne!(s, s2);
        assert!(s2.invert_scroll);
        // 改边缘推挤 → 触发热应用
        c.lock().unwrap().edge_push = 80.0;
        let s3 = LiveSettings::from_config(&c, None);
        assert_ne!(s2, s3);
        assert_eq!(s3.edge_push, 80.0);
        // 倍率按 0.1 档位规范化，并参与变化检测。
        c.lock().unwrap().scroll_speed = 1.46;
        let s4 = LiveSettings::from_config(&c, None);
        assert_eq!(s4.scroll_speed, 1.5);
        assert_ne!(s3, s4);
        // 非法方位回退 Right
        assert_eq!(
            LiveSettings::from_config(&cfg("nonsense", false, false, false), None).side,
            Edge::Right
        );
    }

    #[test]
    fn mac_端旧配置保持从属_显式开启后允许主控() {
        // T-608 复现：UI 已按「Windows=控制端、mac=被控端」裁剪（T-606），但引擎若仍按
        // 配置允许 mac 发起穿越，残留的 side（用户实测 "bottom"）会把 mac 屏幕对应边
        // 变成 100px 蓄力穿越边——挡住自动隐藏的程序坞，推够还会误穿越去控制 Windows。
        let s = LiveSettings::from_config(&cfg("bottom", false, false, true), None);
        if cfg!(target_os = "macos") {
            assert!(s.no_takeover, "旧Mac配置仍默认从属");
            let c = cfg("bottom", false, false, true);
            c.lock().unwrap().mac_control = true;
            assert!(
                !LiveSettings::from_config(&c, None).no_takeover,
                "只有明确开启Mac主控才发起跨屏"
            );
            c.lock().unwrap().no_takeover = true;
            assert!(
                LiveSettings::from_config(&c, None).no_takeover,
                "只接收模式仍优先"
            );
        } else {
            assert!(!s.no_takeover, "非 mac 端仍按配置取值");
        }
    }

    #[test]
    fn 同系统组合_不交换修饰键且两台_mac_都可发起() {
        let other_os = if LOCAL_OS == ms_proto::OS_MACOS {
            ms_proto::OS_WINDOWS
        } else {
            ms_proto::OS_MACOS
        };
        let c = cfg("right", false, false, true);
        // 跨系统：保持用户的交换设置；未知对端（旧版）同样保持。
        assert!(LiveSettings::from_config(&c, Some(other_os)).swap_modifiers);
        assert!(LiveSettings::from_config(&c, None).swap_modifiers);
        // 同系统：两端键位一致，不交换。
        let same = LiveSettings::from_config(&c, Some(LOCAL_OS));
        assert!(!same.swap_modifiers);
        // 同系统时双方都可发起（Mac+Mac 不再两端都从属）。
        assert!(!same.no_takeover);
        // 用户显式「只接收」仍优先。
        c.lock().unwrap().no_takeover = true;
        assert!(LiveSettings::from_config(&c, Some(LOCAL_OS)).no_takeover);
        if cfg!(target_os = "macos") {
            c.lock().unwrap().no_takeover = false;
            assert!(
                LiveSettings::from_config(&c, Some(ms_proto::OS_WINDOWS)).no_takeover,
                "Mac 与 Windows 搭配仍默认从属"
            );
        }
    }

    #[test]
    fn 信任判定_未配对设备被拒绝() {
        // 验收标准 6：已配对后陌生设备连接必须被拒绝（T-703）
        let own = [9u8; 32];
        let paired = [1u8; 32];
        let stranger = [2u8; 32];
        let mut trust = TrustStore::new();

        // 全新安装（信任列表空）：首次配对走 TOFU（H-4 人工核对配对码）
        assert_eq!(
            decide_trust(Some(&paired), &own, &trust),
            TrustDecision::FirstPair,
            "空信任列表应允许首次配对"
        );
        trust.trust(&paired);

        // 已配对对端：放行
        assert_eq!(
            decide_trust(Some(&paired), &own, &trust),
            TrustDecision::Trusted
        );
        // 陌生指纹：拒绝（不可再 TOFU 混入）
        assert_eq!(
            decide_trust(Some(&stranger), &own, &trust),
            TrustDecision::Rejected,
            "已配对后陌生设备必须被拒绝"
        );
        // 取不到指纹（mTLS 异常）：拒绝
        assert_eq!(decide_trust(None, &own, &trust), TrustDecision::Rejected);
        assert_eq!(
            decide_trust(None, &own, &TrustStore::new()),
            TrustDecision::Rejected
        );
        // 本机自身指纹（回环双实例共享身份文件）：恒放行——TLS 验签已证明持有本机私钥
        assert_eq!(
            decide_trust(Some(&own), &own, &trust),
            TrustDecision::Trusted,
            "回环自连不应被拒"
        );
    }

    #[test]
    fn 全屏与应用名单自动防误触锁定判定() {
        let apps = vec!["Valorant".to_owned(), "Counter-Strike".to_owned()];
        assert_eq!(
            match_auto_lock(Some("Bilibili"), true, true, &apps),
            Some("「Bilibili」全屏中，已自动锁在本机".to_owned())
        );
        assert_eq!(
            match_auto_lock(Some("Bilibili"), true, false, &apps),
            None,
            "关闭全屏自动锁时不应锁定普通全屏应用"
        );
        assert_eq!(
            match_auto_lock(Some("VALORANT-Win64-Shipping"), false, false, &apps),
            Some("前台应用「VALORANT-Win64-Shipping」触发自动锁定".to_owned()),
            "按应用名单不区分大小写子串匹配"
        );
        assert_eq!(match_auto_lock(Some("Safari"), false, true, &apps), None);
    }
}

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod runtime_tests;
