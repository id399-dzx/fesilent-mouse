//! 设置窗口（egui，glow 后端）+ 系统托盘，跑在 **winit 原生事件循环**上（不用 eframe）。
//!
//! 为什么不用 eframe：eframe 把"是否刷新"绑定在窗口可见性上，窗口隐藏后刷新停摆 →
//! 投递给刷新循环的命令（如"显示窗口"）没人执行 → 托盘整个失效。自管 winit 后：
//! 托盘点击 → `MenuEvent` 回调 → `EventLoopProxy::send_event` 唤醒事件循环 → `user_event`
//! 里**直接** `window.set_visible(true)`，同步生效、与刷新无关。退出直接结束进程。
//!
//! GL 上下文创建（glutin）必须 unsafe，集中在 `GlutinWindowContext`，每处有 SAFETY。
//! 启动注入系统 CJK 字体（mac PingFang / Windows 雅黑），否则中文显示为豆腐块。

use std::num::NonZeroU32;

use glutin::config::GlConfig as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use glutin::context::NotCurrentGlContext as _;
use glutin::display::{GetGlDisplay as _, GlDisplay as _};
use glutin::prelude::GlSurface as _;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use winit::application::ApplicationHandler;
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::raw_window_handle::HasWindowHandle as _;
use winit::window::{Window, WindowId};

use crate::cli::Args;
use crate::cliphist;
use crate::config::{self, Config};
use crate::daemon;
use crate::diag;
use crate::status::{ConnStatus, ConnectionPhase};
use crate::transfers::{self, Dir, Phase};

mod align_guide;
mod crossing_overlay;
mod drag_badge;
#[cfg(target_os = "macos")]
mod drop_catcher;
mod status_capsule;
mod views;
#[cfg(windows)]
mod windows_ui;

/// 独立 UI 预览不读取用户设置、不发起连接，也不申请输入权限。
fn preview_platform(value: Option<&str>) -> Option<bool> {
    match value {
        Some("windows") => Some(false),
        Some("mac") => Some(true),
        Some("1") => Some(cfg!(target_os = "macos")),
        _ => None,
    }
}

/// 预览素材采集：设置 FESILENT_UI_CAPTURE_DIR 后，若目录里出现 `request` 文件
/// （内容为输出文件名），下一帧绘制完成后读回帧缓冲（物理像素、带透明度）存成 PNG，
/// 然后删除请求文件。仅预览模式调用。
fn capture_frame_if_requested(gl: Option<&egui_glow::glow::Context>, window: &Window) {
    use egui_glow::glow::HasContext as _;
    let Some(dir) = std::env::var_os("FESILENT_UI_CAPTURE_DIR").map(PathBuf::from) else {
        return;
    };
    let request = dir.join("request");
    let Ok(name) = std::fs::read_to_string(&request) else {
        return;
    };
    let _ = std::fs::remove_file(&request);
    let Some(gl) = gl else {
        return;
    };
    let size = window.inner_size();
    let (w, h) = (size.width as usize, size.height as usize);
    let mut pixels = vec![0u8; w * h * 4];
    // SAFETY: 主窗口上下文为当前上下文（刚完成 paint）；缓冲区大小正好容纳 w×h RGBA。
    unsafe {
        gl.pixel_store_i32(egui_glow::glow::PACK_ALIGNMENT, 1);
        gl.read_pixels(
            0,
            0,
            w as i32,
            h as i32,
            egui_glow::glow::RGBA,
            egui_glow::glow::UNSIGNED_BYTE,
            egui_glow::glow::PixelPackData::Slice(Some(&mut pixels)),
        );
    }
    // GL 原点在左下：逐行翻转；帧缓冲是预乘 alpha，转回直通 alpha 写 PNG。
    let mut rows = Vec::with_capacity(w * h * 4);
    for y in (0..h).rev() {
        for px in pixels[y * w * 4..(y + 1) * w * 4].as_chunks::<4>().0 {
            let a = px[3];
            let un = |c: u8| -> u8 {
                if a == 0 {
                    0
                } else {
                    ((u16::from(c) * 255 + u16::from(a) / 2) / u16::from(a)).min(255) as u8
                }
            };
            rows.extend_from_slice(&[un(px[0]), un(px[1]), un(px[2]), a]);
        }
    }
    let path = dir.join(name.trim());
    let result = std::fs::File::create(&path)
        .map_err(|e| e.to_string())
        .and_then(|file| {
            let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .and_then(|mut writer| writer.write_image_data(&rows))
                .map_err(|e| e.to_string())
        });
    match result {
        Ok(()) => {
            tracing::info!(target: "mouseshare::ui", path = %path.display(), w, h, "已采集预览帧")
        }
        Err(error) => tracing::warn!(target: "mouseshare::ui", %error, "采集预览帧失败"),
    }
}

/// 宣传片场景（虚构）：已配对的书房 Mac、未配对的客厅 iMac、正在使用的会议室电脑。
fn populate_promo_nearby(status: &ConnStatus) {
    for (id, name, model, form, os, busy, ip) in [
        (
            "01".repeat(16),
            "书房 Mac",
            "Mac mini",
            3,
            "macos",
            false,
            "192.168.1.32",
        ),
        (
            "c3".repeat(16),
            "客厅 iMac",
            "iMac",
            2,
            "macos",
            false,
            "192.168.1.41",
        ),
        (
            "e7".repeat(16),
            "会议室电脑",
            "Windows 台式机",
            4,
            "windows",
            true,
            "192.168.1.57",
        ),
    ] {
        status.upsert_nearby(ms_net::PeerInfo {
            device_id: id,
            name: name.into(),
            proto_ver: 4,
            addrs: vec![ip.parse().unwrap_or(std::net::IpAddr::from([127, 0, 0, 1]))],
            port: 53728,
            model: Some(model.into()),
            form: Some(form),
            os: Some(os.into()),
            busy,
            battery: match form {
                1 => Some((84, true)),
                _ => None,
            },
            peripherals: if form == 1 {
                vec![
                    ms_net::PeerPeripheral {
                        name: "MX Master 3S".into(),
                        percent: Some(82),
                        estimated: false,
                        wired: false,
                    },
                    ms_net::PeerPeripheral {
                        name: "MX Keys".into(),
                        percent: Some(28),
                        estimated: false,
                        wired: false,
                    },
                ]
            } else {
                Vec::new()
            },
        });
    }
}

/// 宣传片素材场景（仅预览模式下生效）：全部名称、机型与地址为虚构数据。
fn preview_promo() -> bool {
    std::env::var("FESILENT_UI_PREVIEW_PROMO").ok().as_deref() == Some("1")
}

pub(crate) fn ui_preview_enabled() -> bool {
    preview_platform(std::env::var("FESILENT_UI_PREVIEW").ok().as_deref()).is_some()
}

/// 用系统文件管理器打开已存在的本地目录，不把路径交给 shell 解释。
fn open_path(path: &Path) -> Result<(), String> {
    if ui_preview_enabled() {
        return Err("预览模式：不会打开实际文件目录。".into());
    }
    if !path.exists() {
        return Err("接收目录尚未创建，收到第一个文件后即可打开。".into());
    }
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("open");
    #[cfg(target_os = "windows")]
    let mut command = std::process::Command::new("explorer.exe");
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut command = std::process::Command::new("xdg-open");
    command
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|_| "无法打开文件夹，请在系统文件管理器中查看下载目录。".into())
}

// ===================== GL 窗口（glutin，参照 egui_glow pure_glow 示例） =====================

struct GlutinWindowContext {
    window: Window,
    gl_context: glutin::context::PossiblyCurrentContext,
    gl_display: glutin::display::Display,
    gl_surface: glutin::surface::Surface<glutin::surface::WindowSurface>,
    /// 窗口背后已铺系统原生材质：清屏为全透明。
    native_material: bool,
}

/// 查询当前是否应使用深色液态玻璃主题（支持显式浅/深色与跟随系统）。
fn effective_dark_mode(mode: config::ThemeMode) -> bool {
    if ui_preview_enabled()
        && let Ok(v) = std::env::var("FESILENT_UI_PREVIEW_THEME")
    {
        match v.trim() {
            "dark" => return true,
            "light" => return false,
            _ => {}
        }
    }
    match mode {
        config::ThemeMode::Light => false,
        config::ThemeMode::Dark => true,
        config::ThemeMode::System => {
            #[cfg(target_os = "macos")]
            {
                ms_platform_macos::window::system_prefers_dark()
            }
            #[cfg(target_os = "windows")]
            {
                ms_platform_windows::window::system_prefers_dark()
            }
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            {
                false
            }
        }
    }
}

/// 在 macOS 窗口内容之下铺系统原生毛玻璃；在 Windows 11 上启用原生 Mica 材质与沉浸标题栏。
fn install_native_material(window: &Window) -> bool {
    #[cfg(target_os = "macos")]
    {
        use winit::raw_window_handle::RawWindowHandle;
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::AppKit(appkit) = handle.as_raw()
        {
            return ms_platform_macos::window::install_window_material(appkit.ns_view.as_ptr());
        }
        false
    }
    #[cfg(target_os = "windows")]
    {
        use winit::raw_window_handle::RawWindowHandle;
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::Win32(win32) = handle.as_raw()
        {
            let dark = ms_platform_windows::window::system_prefers_dark();
            return ms_platform_windows::window::install_window_material(win32.hwnd.get(), dark);
        }
        false
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = window;
        false
    }
}

fn apply_main_window_dark_native(window: &Window, dark: bool) {
    #[cfg(target_os = "macos")]
    {
        use winit::raw_window_handle::RawWindowHandle;
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::AppKit(appkit) = handle.as_raw()
        {
            ms_platform_macos::window::set_window_appearance_dark(appkit.ns_view.as_ptr(), dark);
        }
    }
    #[cfg(target_os = "windows")]
    {
        use winit::raw_window_handle::RawWindowHandle;
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::Win32(win32) = handle.as_raw()
        {
            ms_platform_windows::window::set_window_dark_mode(win32.hwnd.get(), dark);
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (window, dark);
    }
}

impl GlutinWindowContext {
    /// 创建隐藏的 GL 窗口（之后按需 set_visible）。
    ///
    /// # Safety
    /// 调用 glutin 的 GL 上下文/表面创建 FFI；入参均由本函数构造的合法句柄。
    /// 任一步失败返回错误：调用方改为仅托盘运行，互控照常可用，不再直接崩溃。
    unsafe fn new(event_loop: &ActiveEventLoop) -> Result<Self, String> {
        let mut win_attrs = Window::default_attributes()
            .with_resizable(true)
            .with_inner_size(winit::dpi::LogicalSize::new(920.0, 700.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(640.0, 540.0))
            .with_title("Fesilent Mouse")
            .with_window_icon(load_window_icon())
            .with_visible(false);
        // macOS：透明窗口 + 透明 GL 表面，内容之下再铺系统原生毛玻璃。
        let want_material = cfg!(target_os = "macos");
        if want_material {
            win_attrs = win_attrs.with_transparent(true);
        }
        // 自测用：MS_UI_SIZE="w,h" 指定窗口初始尺寸（检查自适应布局）；发布无此 env 不生效
        if let Some(p) = std::env::var_os("MS_UI_SIZE").and_then(|s| s.into_string().ok()) {
            let mut it = p.split(',').filter_map(|x| x.trim().parse::<f64>().ok());
            if let (Some(w), Some(h)) = (it.next(), it.next()) {
                win_attrs = win_attrs.with_inner_size(winit::dpi::LogicalSize::new(w, h));
            }
        }
        // 自测用：MS_UI_POS="x,y" 指定窗口位置（避开遮挡好截图）；发布无此 env 不生效
        if let Some(p) = std::env::var_os("MS_UI_POS").and_then(|s| s.into_string().ok()) {
            let mut it = p.split(',').filter_map(|x| x.trim().parse::<f64>().ok());
            if let (Some(x), Some(y)) = (it.next(), it.next()) {
                win_attrs = win_attrs.with_position(winit::dpi::LogicalPosition::new(x, y));
            }
        }

        // SAFETY: 同本函数约定。
        unsafe { Self::new_with(event_loop, win_attrs, want_material, want_material) }
    }

    /// 按给定窗口属性创建 GL 窗口（主窗口与托盘面板共用）。
    ///
    /// # Safety
    /// 同 [`Self::new`]。
    unsafe fn new_with(
        event_loop: &ActiveEventLoop,
        win_attrs: winit::window::WindowAttributes,
        transparent: bool,
        want_material: bool,
    ) -> Result<Self, String> {
        let template = glutin::config::ConfigTemplateBuilder::new()
            .prefer_hardware_accelerated(None)
            .with_depth_size(0)
            .with_stencil_size(0)
            .with_alpha_size(if transparent { 8 } else { 0 })
            .with_transparency(transparent);

        let (mut window, gl_config) = glutin_winit::DisplayBuilder::new()
            .with_preference(glutin_winit::ApiPreference::FallbackEgl)
            .with_window_attributes(Some(win_attrs.clone()))
            .build(event_loop, template, |mut it| {
                // glutin 保证候选迭代器非空；无候选时 build 本身已返回错误。
                #[allow(clippy::expect_used)]
                let first = it.next().expect("无可用 GL 配置");
                // 需要原生材质时优先选支持透明的配置；没有则用第一个（保持不透明）。
                if transparent && first.supports_transparency() != Some(true) {
                    it.find(|config| config.supports_transparency() == Some(true))
                        .unwrap_or(first)
                } else {
                    first
                }
            })
            .map_err(|e| format!("创建 GL 配置失败：{e}"))?;

        let gl_display = gl_config.display();
        let raw = match window.as_ref() {
            Some(w) => Some(
                w.window_handle()
                    .map_err(|e| format!("取窗口句柄失败：{e}"))?
                    .as_raw(),
            ),
            None => None,
        };
        let ctx_attrs = glutin::context::ContextAttributesBuilder::new().build(raw);
        let fallback_attrs = glutin::context::ContextAttributesBuilder::new()
            .with_context_api(glutin::context::ContextApi::Gles(None))
            .build(raw);
        // SAFETY: gl_config/raw 句柄由上方合法构造；失败回退 GLES
        let not_current = unsafe {
            gl_display
                .create_context(&gl_config, &ctx_attrs)
                .or_else(|_| gl_display.create_context(&gl_config, &fallback_attrs))
                .map_err(|e| format!("创建 GL 上下文失败：{e}"))?
        };

        let window = match window.take() {
            Some(window) => window,
            None => glutin_winit::finalize_window(event_loop, win_attrs.clone(), &gl_config)
                .map_err(|e| format!("创建窗口失败：{e}"))?,
        };

        let (w, h): (u32, u32) = window.inner_size().into();
        let surf_attrs =
            glutin::surface::SurfaceAttributesBuilder::<glutin::surface::WindowSurface>::new()
                .build(
                    window
                        .window_handle()
                        .map_err(|e| format!("取窗口句柄失败：{e}"))?
                        .as_raw(),
                    NonZeroU32::new(w).unwrap_or(NonZeroU32::MIN),
                    NonZeroU32::new(h).unwrap_or(NonZeroU32::MIN),
                );
        // SAFETY: surf_attrs 引用 window 的合法句柄，window 比 surface 活得久
        let gl_surface = unsafe {
            gl_display
                .create_window_surface(&gl_config, &surf_attrs)
                .map_err(|e| format!("创建 GL 表面失败：{e}"))?
        };
        let gl_context = not_current
            .make_current(&gl_surface)
            .map_err(|e| format!("激活 GL 上下文失败：{e}"))?;
        let _ = gl_surface.set_swap_interval(
            &gl_context,
            glutin::surface::SwapInterval::Wait(NonZeroU32::MIN),
        );

        let native_material = want_material
            && gl_config.supports_transparency() == Some(true)
            && install_native_material(&window);
        if want_material && !native_material {
            tracing::info!(target: "mouseshare::ui", "原生材质不可用，使用不透明背景");
        }
        Ok(Self {
            window,
            gl_context,
            gl_display,
            gl_surface,
            native_material,
        })
    }

    fn window(&self) -> &Window {
        &self.window
    }

    fn resize(&self, size: winit::dpi::PhysicalSize<u32>) {
        self.gl_surface.resize(
            &self.gl_context,
            NonZeroU32::new(size.width).unwrap_or(NonZeroU32::MIN),
            NonZeroU32::new(size.height).unwrap_or(NonZeroU32::MIN),
        );
    }

    fn swap_buffers(&self) {
        let _ = self.gl_surface.swap_buffers(&self.gl_context);
    }

    /// 穿越浮层有自己的 GL 上下文；主窗口每次绘制前切回自己的上下文。
    fn make_current(&self) {
        use glutin::context::PossiblyCurrentGlContext as _;
        let _ = self.gl_context.make_current(&self.gl_surface);
    }

    fn get_proc_address(&self, addr: &std::ffi::CStr) -> *const std::ffi::c_void {
        self.gl_display.get_proc_address(addr)
    }
}

// ===================== daemon 句柄 =====================

struct DaemonHandle {
    config: Arc<Mutex<Config>>,
    log_dir: Option<PathBuf>,
    running: Arc<AtomicBool>,
    status: Arc<ConnStatus>,
    thread: Option<JoinHandle<()>>,
    ui_preview: bool,
    operation_result: Arc<Mutex<Option<Result<String, String>>>>,
}

impl DaemonHandle {
    fn new(config: Arc<Mutex<Config>>, log_dir: Option<PathBuf>) -> Self {
        let status = Arc::new(ConnStatus::new());
        status.require_pairing_confirmation(true);
        Self {
            config,
            log_dir,
            running: Arc::new(AtomicBool::new(false)),
            status,
            thread: None,
            ui_preview: ui_preview_enabled(),
            operation_result: Arc::new(Mutex::new(None)),
        }
    }

    fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    fn status_summary(&self) -> String {
        if self.is_running() {
            self.status.summary()
        } else {
            "○ 未启用".to_string()
        }
    }

    fn start(&mut self) {
        if self.is_running() {
            return;
        }
        if self.ui_preview {
            self.running.store(true, Ordering::Release);
            self.status.set_phase(
                if preview_platform(std::env::var("FESILENT_UI_PREVIEW").ok().as_deref())
                    == Some(true)
                {
                    ConnectionPhase::Listening
                } else {
                    ConnectionPhase::Discovering
                },
            );
            if preview_promo() {
                populate_promo_nearby(&self.status);
            } else if std::env::var("FESILENT_UI_PREVIEW_DEVICES").ok().as_deref() == Some("1") {
                // 预览样例：一台已配对、一台未配对、一台旧版本且正在使用。
                for (id, name, model, form, os, busy) in [
                    (
                        "01".repeat(16),
                        "书房电脑 · 预览",
                        Some("ThinkPad X1 Carbon"),
                        Some(1),
                        Some("windows"),
                        false,
                    ),
                    (
                        "02".repeat(16),
                        "笔记本 · 预览",
                        Some("MacBook Air"),
                        Some(1),
                        Some("macos"),
                        false,
                    ),
                    (
                        "c3".repeat(16),
                        "客厅 iMac · 预览",
                        Some("iMac"),
                        Some(2),
                        Some("macos"),
                        false,
                    ),
                    ("e7".repeat(16), "Fesilent Mouse", None, None, None, true),
                ] {
                    let battery = match (id.as_str(), form) {
                        (s, Some(1)) if s.starts_with("02") => Some((42, false)),
                        (_, Some(1)) => Some((84, true)),
                        _ => None,
                    };
                    self.status.upsert_nearby(ms_net::PeerInfo {
                        device_id: id,
                        name: name.into(),
                        proto_ver: 1,
                        addrs: vec![
                            "192.168.3.20"
                                .parse()
                                .unwrap_or(std::net::IpAddr::from([127, 0, 0, 1])),
                        ],
                        port: 53728,
                        model: model.map(str::to_owned),
                        form,
                        os: os.map(str::to_owned),
                        busy,
                        battery,
                        peripherals: if battery.is_some() {
                            vec![
                                ms_net::PeerPeripheral {
                                    name: "MX Master 3S".into(),
                                    percent: Some(82),
                                    estimated: false,
                                    wired: false,
                                },
                                ms_net::PeerPeripheral {
                                    name: "MX Keys".into(),
                                    percent: Some(28),
                                    estimated: false,
                                    wired: false,
                                },
                            ]
                        } else {
                            Vec::new()
                        },
                    });
                }
            }
            return;
        }
        let Ok(mut cfg) = self.config.lock().map(|c| c.clone()) else {
            return;
        };
        match config::normalize_peer_address(cfg.connect.as_deref().unwrap_or_default()) {
            Ok(address) => cfg.connect = address,
            Err(error) => {
                self.status.set_error(error);
                return;
            }
        }
        if !cfg.devices.records.is_empty()
            && cfg.devices.active_target.is_none()
            && !self.status.adding_device()
        {
            self.status
                .set_error("请在「我的设备」中设置方位并选择连接目标，或点击添加新设备。");
            return;
        }
        self.status.clear_error();
        let args = cfg.to_args(self.log_dir.clone());
        let running = Arc::new(AtomicBool::new(true));
        self.running = Arc::clone(&running);
        let status = Arc::clone(&self.status);
        // 把共享配置交给 daemon：设置界面改动后引擎设置即时生效（无需重启互控）。
        let config = Arc::clone(&self.config);
        let previous = self.thread.take();
        self.thread = Some(std::thread::spawn(move || {
            // 重新应用地址时等待旧监听退出，避免新旧线程同时绑定同一端口。
            // join 发生在工作线程上，原生窗口仍可继续交互。
            if let Some(previous) = previous {
                let _ = previous.join();
            }
            if !running.load(Ordering::Acquire) {
                return;
            }
            tracing::info!(target: "mouseshare::ui", "互控已启用（后台线程）");
            daemon::run_until(&args, config, Arc::clone(&running), status);
            running.store(false, Ordering::Release);
            tracing::info!(target: "mouseshare::ui", "互控已停止");
        }));
    }

    fn stop(&mut self) {
        self.running.store(false, Ordering::Release);
        self.status.set_connected(false);
        self.status.set_phase(ConnectionPhase::Idle);
    }

    /// 等旧会话退出后再解除配对，避免旧线程把已清理的信任重新写入。
    fn forget_devices(&mut self) {
        if self.ui_preview {
            if let Ok(mut result) = self.operation_result.lock() {
                *result = Some(Ok("预览模式：未更改实际设备配对。".into()));
            }
            return;
        }
        self.stop();
        let previous = self.thread.take();
        let result = Arc::clone(&self.operation_result);
        self.thread = Some(std::thread::spawn(move || {
            if let Some(previous) = previous {
                let _ = previous.join();
            }
            let outcome = daemon::forget_paired_devices().map(|()| {
                "本机已忘记设备。请在另一台电脑上也先忘记设备，再重新连接并核对配对码。".into()
            });
            if let Ok(mut shared) = result.lock() {
                *shared = Some(outcome);
            }
        }));
    }

    fn forget_device(&mut self, fingerprint: [u8; 32]) {
        self.stop();
        if self.ui_preview {
            return;
        }
        let previous = self.thread.take();
        let result = self.operation_result.clone();
        self.thread = Some(std::thread::spawn(move || {
            if let Some(previous) = previous {
                let _ = previous.join();
            }
            let outcome = daemon::forget_device(&fingerprint)
                .map(|()| "本机已撤销这台设备的信任；另一端需分别操作。".into());
            *result.lock().unwrap_or_else(|e| e.into_inner()) = Some(outcome);
        }));
    }

    fn take_operation_result(&self) -> Option<Result<String, String>> {
        self.operation_result.lock().ok()?.take()
    }
}

// ===================== 辅助 =====================

/// 动态查找新版 macOS 迁移到 AssetsV2 的苹方字库，兼容旧路径。
#[cfg(target_os = "macos")]
fn find_macos_pingfang() -> Option<std::path::PathBuf> {
    let direct = std::path::PathBuf::from("/System/Library/Fonts/PingFang.ttc");
    if direct.exists() {
        return Some(direct);
    }
    let assets_root = std::path::Path::new("/System/Library/AssetsV2");
    let entries = std::fs::read_dir(assets_root).ok()?;
    let mut font_dirs: Vec<std::path::PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("com_apple_MobileAsset_Font"))
        })
        .collect();
    font_dirs.sort();
    font_dirs.reverse();
    for dir in font_dirs {
        let Ok(assets) = std::fs::read_dir(&dir) else {
            continue;
        };
        for asset in assets.filter_map(|entry| entry.ok().map(|entry| entry.path())) {
            let candidate = asset.join("AssetData/PingFang.ttc");
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    None
}

/// 注入系统 CJK 字体（方案 1：PingFang SC Regular/Medium + SF Pro + SF Mono；Windows 使用微软雅黑 + Segoe UI + Consolas）。
fn install_cjk_font(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let medium_family = egui::FontFamily::Name("medium".into());
    let mut medium_list = fonts
        .families
        .get(&egui::FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    // 1. 优先加载系统西文 UI 字体与等宽字体
    #[cfg(target_os = "macos")]
    {
        if let Ok(bytes) = std::fs::read("/System/Library/Fonts/SFNS.ttf") {
            fonts.font_data.insert(
                "system-ui".to_owned(),
                Arc::new(egui::FontData::from_owned(bytes)),
            );
            if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                f.insert(0, "system-ui".to_owned());
            }
            medium_list.insert(0, "system-ui".to_owned());
        }
        if let Ok(bytes) = std::fs::read("/System/Library/Fonts/SFNSMono.ttf") {
            fonts.font_data.insert(
                "system-mono".to_owned(),
                Arc::new(egui::FontData::from_owned(bytes)),
            );
            if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
                f.insert(0, "system-mono".to_owned());
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(bytes) = std::fs::read("C:\\Windows\\Fonts\\segoeui.ttf") {
            fonts.font_data.insert(
                "system-ui".to_owned(),
                Arc::new(egui::FontData::from_owned(bytes)),
            );
            if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                f.insert(0, "system-ui".to_owned());
            }
        }
        if let Ok(bytes) = std::fs::read("C:\\Windows\\Fonts\\segoeuib.ttf") {
            fonts.font_data.insert(
                "system-ui-medium".to_owned(),
                Arc::new(egui::FontData::from_owned(bytes)),
            );
            medium_list.insert(0, "system-ui-medium".to_owned());
        } else if fonts.font_data.contains_key("system-ui") {
            medium_list.insert(0, "system-ui".to_owned());
        }
        if let Ok(bytes) = std::fs::read("C:\\Windows\\Fonts\\consola.ttf") {
            fonts.font_data.insert(
                "system-mono".to_owned(),
                Arc::new(egui::FontData::from_owned(bytes)),
            );
            if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
                f.insert(0, "system-mono".to_owned());
            }
        }
    }

    // 2. 加载精确字重的系统中文字体（Regular 用于正文，Medium 用于标题与主操作）
    type FontFace = (std::path::PathBuf, u32);
    let mut cjk_candidates: Vec<(FontFace, Option<FontFace>)> = Vec::new();
    #[cfg(target_os = "macos")]
    {
        if let Some(pingfang) = find_macos_pingfang() {
            // PingFang.ttc: [3]=PingFangSC-Regular, [7]=PingFangSC-Medium
            cjk_candidates.push(((pingfang.clone(), 3), Some((pingfang, 7))));
        }
        let hiragino = std::path::PathBuf::from("/System/Library/Fonts/Hiragino Sans GB.ttc");
        cjk_candidates.push(((hiragino.clone(), 0), Some((hiragino, 2))));
        cjk_candidates.push((
            (
                std::path::PathBuf::from("/System/Library/Fonts/STHeiti Light.ttc"),
                1,
            ),
            Some((
                std::path::PathBuf::from("/System/Library/Fonts/STHeiti Medium.ttc"),
                1,
            )),
        ));
    }
    #[cfg(target_os = "windows")]
    {
        cjk_candidates.push((
            (std::path::PathBuf::from("C:\\Windows\\Fonts\\msyh.ttc"), 0),
            Some((
                std::path::PathBuf::from("C:\\Windows\\Fonts\\msyhbd.ttc"),
                0,
            )),
        ));
        cjk_candidates.push((
            (
                std::path::PathBuf::from("C:\\Windows\\Fonts\\simhei.ttf"),
                0,
            ),
            None,
        ));
    }

    let mut loaded_path = None;
    for ((regular_path, regular_index), medium_spec) in cjk_candidates {
        let Ok(regular_bytes) = std::fs::read(&regular_path) else {
            continue;
        };
        let mut regular_font = egui::FontData::from_owned(regular_bytes);
        regular_font.index = regular_index;
        let regular_arc = Arc::new(regular_font);
        fonts
            .font_data
            .insert("cjk-regular".to_owned(), Arc::clone(&regular_arc));
        if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            f.push("cjk-regular".to_owned());
        }
        if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
            f.push("cjk-regular".to_owned());
        }

        let mut medium_loaded = false;
        if let Some((medium_path, medium_index)) = medium_spec {
            let medium_bytes = if medium_path == regular_path {
                Some(regular_arc.font.clone().into_owned())
            } else {
                std::fs::read(&medium_path).ok()
            };
            if let Some(bytes) = medium_bytes {
                let mut medium_font = egui::FontData::from_owned(bytes);
                medium_font.index = medium_index;
                fonts
                    .font_data
                    .insert("cjk-medium".to_owned(), Arc::new(medium_font));
                medium_list.push("cjk-medium".to_owned());
                medium_loaded = true;
            }
        }
        if !medium_loaded {
            medium_list.push("cjk-regular".to_owned());
        }
        loaded_path = Some((regular_path, regular_index));
        break;
    }

    fonts.families.insert(medium_family, medium_list);
    ctx.set_fonts(fonts);
    if let Some((path, index)) = loaded_path {
        tracing::info!(
            target: "mouseshare::ui",
            font = %path.display(),
            face_index = index,
            "已加载方案 1 系统字体"
        );
    } else {
        tracing::warn!(target: "mouseshare::ui", "未找到系统中文字体，界面中文可能为方块");
    }
}

/// 主窗口与托盘共用 RGBA 解码，展开调色板和透明色，兼容不同 PNG 导出格式。
fn load_icon_rgba(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let mut decoder = png::Decoder::new(bytes);
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf[..info.buffer_size()].to_vec(),
        png::ColorType::Rgb => buf[..info.buffer_size()]
            .chunks(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::Grayscale => buf[..info.buffer_size()]
            .iter()
            .flat_map(|value| [*value, *value, *value, 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buf[..info.buffer_size()]
            .chunks(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Indexed => return None,
    };
    Some((rgba, info.width, info.height))
}

/// Windows 标题栏与运行中的任务栏使用主图标；macOS Dock 由应用包内 ICNS 提供。
fn load_window_icon() -> Option<winit::window::Icon> {
    let (rgba, width, height) = load_icon_rgba(include_bytes!("../icons/icon.png"))?;
    winit::window::Icon::from_rgba(rgba, width, height).ok()
}

fn load_tray_icon() -> Option<Icon> {
    tray_icon_for(TrayActivity::Idle)
}

/// 菜单栏/托盘图标所表达的连接与控制状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrayActivity {
    Idle,
    Connected,
    Controlling,
    Controlled,
}

impl TrayActivity {
    fn from_status(connected: bool, state: ms_core::control::ControlState) -> Self {
        use ms_core::control::ControlState;
        match (connected, state) {
            (false, _) => Self::Idle,
            (true, ControlState::Remote) => Self::Controlling,
            (true, ControlState::Controlled) => Self::Controlled,
            (true, ControlState::Local) => Self::Connected,
        }
    }

    fn tooltip(self) -> &'static str {
        match self {
            Self::Idle => "Fesilent Mouse · 未连接",
            Self::Connected => "Fesilent Mouse · 已连接，键鼠在本机",
            Self::Controlling => "Fesilent Mouse · 正在控制对端电脑",
            Self::Controlled => "Fesilent Mouse · 正被对端电脑控制",
        }
    }

    /// 键鼠正在跨机使用时图标右下角亮一个小圆点，一眼可见当前输入落在哪台电脑。
    fn shows_dot(self) -> bool {
        matches!(self, Self::Controlling | Self::Controlled)
    }
}

/// Windows 任务栏为浅色（F-1066）：白色托盘图形在浅色底上看不清，改画深色。
/// mac 菜单栏用模板图标由系统反色，不受影响。
static LIGHT_TASKBAR: AtomicBool = AtomicBool::new(false);
/// 浅色任务栏上的图形颜色（接近 Windows 浅色模式图标的墨色）。
const TRAY_INK_ON_LIGHT: [u8; 3] = [28, 28, 30];

/// 只换图形颜色、保留透明度（原图为白色图形 + 透明背景）。
fn tint_shape(rgba: &mut [u8], rgb: [u8; 3]) {
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel[..3].copy_from_slice(&rgb);
    }
}

/// Windows：读一次任务栏深浅色，变化时返回 true（托盘图标需重画）。
#[cfg(target_os = "windows")]
fn refresh_taskbar_theme() -> bool {
    let light = ms_platform_windows::system_info::taskbar_is_light();
    let changed = LIGHT_TASKBAR.swap(light, Ordering::Relaxed) != light;
    if changed {
        tracing::info!(target: "mouseshare::ui", light_taskbar = light, "托盘图标按任务栏深浅色切换");
    }
    changed
}

fn tray_icon_for(activity: TrayActivity) -> Option<Icon> {
    let (mut rgba, width, height) = load_icon_rgba(include_bytes!("../icons/tray.png"))?;
    if LIGHT_TASKBAR.load(Ordering::Relaxed) {
        tint_shape(&mut rgba, TRAY_INK_ON_LIGHT);
    }
    if activity.shows_dot() {
        draw_activity_dot(&mut rgba, width, height);
    }
    Icon::from_rgba(rgba, width, height).ok()
}

/// 在图标右下角画实心圆点，外圈留透明间隙与原图形分开（mac 模板图标只用 alpha）。
fn draw_activity_dot(rgba: &mut [u8], width: u32, height: u32) {
    let size = width.min(height) as f32;
    let radius = size * 0.13;
    let gap = size * 0.06;
    let cx = width as f32 - radius - 1.0;
    let cy = height as f32 - radius - 1.0;
    for y in 0..height {
        for x in 0..width {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let distance = (dx * dx + dy * dy).sqrt();
            let index = ((y * width + x) * 4) as usize;
            let Some(pixel) = rgba.get_mut(index..index + 4) else {
                continue;
            };
            if distance <= radius {
                // 抗锯齿边缘：最外 1px 按覆盖比例过渡。
                let alpha = ((radius - distance + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
                pixel.copy_from_slice(&[52, 199, 89, alpha.max(pixel[3].min(alpha))]);
            } else if distance <= radius + gap {
                pixel[3] = 0;
            }
        }
    }
}

/// 构建一份托盘菜单（toggle 文字随 running 变）。
///
/// 切换状态时整体重建并 `set_menu` 替换，而非 `MenuItem::set_text`——后者对已挂载到
/// 系统托盘的菜单项更新在部分平台/版本不可靠（真机回报：点暂停后文字不变）。
fn build_tray_menu(running: bool) -> Menu {
    let toggle_label = if running {
        "暂停连接"
    } else {
        "连接设备"
    };
    let toggle = MenuItem::with_id("toggle", toggle_label, true, None);
    let capsule = MenuItem::with_id("capsule", "展开快捷胶囊", true, None);
    let settings = MenuItem::with_id("settings", "打开工作空间…", true, None);
    let quit = MenuItem::with_id("quit", "退出 Fesilent Mouse", true, None);
    let menu = Menu::new();
    let _ = menu.append_items(&[
        &toggle,
        &capsule,
        &settings,
        &PredefinedMenuItem::separator(),
        &quit,
    ]);
    menu
}

fn platform_batteries() -> Option<Box<dyn ms_platform::battery::Batteries>> {
    use ms_platform::Platform as _;
    #[cfg(target_os = "macos")]
    {
        ms_platform_macos::MacPlatform::new().batteries()
    }
    #[cfg(target_os = "windows")]
    {
        ms_platform_windows::WinPlatform::new().batteries()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

fn platform_brightness() -> Option<Box<dyn ms_platform::brightness::Brightness>> {
    use ms_platform::Platform as _;
    #[cfg(target_os = "macos")]
    {
        ms_platform_macos::MacPlatform::new().brightness()
    }
    #[cfg(target_os = "windows")]
    {
        ms_platform_windows::WinPlatform::new().brightness()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

fn platform_autostart() -> Option<Box<dyn ms_platform::Autostart>> {
    use ms_platform::Platform as _;
    #[cfg(target_os = "macos")]
    {
        ms_platform_macos::MacPlatform::new().autostart().ok()
    }
    #[cfg(target_os = "windows")]
    {
        ms_platform_windows::WinPlatform::new().autostart().ok()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

/// Windows：开机自启已写入，但被系统「启动应用」禁用（F-1065）。设置页据此提示。
pub(crate) static AUTOSTART_BLOCKED: AtomicBool = AtomicBool::new(false);

/// Windows：启动时核对开机自启——指向旧位置则改成当前程序，被「启动应用」禁用则记日志并提示。
/// `launched_at_login`：本次是否由开机自启拉起（自启命令带 `--tray`）。
#[cfg(target_os = "windows")]
fn check_windows_autostart(launched_at_login: bool) {
    let Ok(mut autostart) = ms_platform_windows::autostart::WinAutostart::new() else {
        tracing::warn!(target: "mouseshare::ui", "开机自启检查失败：取不到程序路径");
        return;
    };
    let check = autostart.check_and_repair();
    tracing::info!(
        target: "mouseshare::ui",
        run = ?check.run, approved = check.approved, repaired = check.repaired,
        effective = check.effective(), launched_at_login,
        "开机自启检查"
    );
    AUTOSTART_BLOCKED.store(check.run.is_some() && !check.approved, Ordering::Relaxed);
}

fn autostart_enabled() -> bool {
    platform_autostart()
        .and_then(|mut a| a.is_enabled().ok())
        .unwrap_or(false)
}

// ===================== 事件 + App =====================

/// winit 自定义事件。
#[derive(Debug)]
enum UserEvent {
    /// 托盘菜单 / 本地自测触发的菜单动作 id。
    Menu(String),
    /// egui 请求在某延迟后重绘。
    Repaint(Duration),
    /// 请求显示设置窗口（大文件待确认时由传输中心触发，隐藏态也能弹出）。
    ShowWindow,
    /// 用户再次启动或点击 Dock/Finder，恢复并激活已有设置窗口。
    ActivateWindow,
    /// 后台网卡检测完成；主线程更新可复制的本机连接地址。
    LocalAddressesChanged(Vec<String>),
    /// 首次配对需核对短认证串，窗口隐藏时也必须能发现请求。
    PairingRequested,
    /// 连接或控制方向变化：更新菜单栏/托盘图标与提示。
    TrayActivity(TrayActivity),
    /// 光标刚穿过屏幕边界，落点为本机平台坐标：播放穿越提示。
    Crossing(f64, f64),
    /// 边缘推挤蓄力实时进度（Phase 3：0.0 表示松手收起，0..=1.0 拉伸液态光弧）。
    EdgeTension(f64, f64, f32),
    /// 跨屏拖放图标状态（T-508）。
    DragBadge(crate::status::DragBadgeState),
    /// 快捷键或托盘切换顶部液态玻璃快捷胶囊。
    ToggleCapsule,
    /// 打开或切换胶囊直达「屏幕与外设」页签（托盘左键与主设置页共用，统一唯一浮层）。
    OpenCapsuleScreen,
    /// 跨机剪贴板收到新内容：在顶部胶囊播放轻提示。
    ClipSynced(cliphist::ClipNotice),
    /// 传输完成/锁定变化等轻量胶囊微提示。
    CapsuleNotice {
        badge: String,
        title: String,
        detail: String,
        accent_kind: u8,
    },
    /// 对端请求显示 / 收起对齐参考线（F-1067 二期）。
    AlignGuide(ms_proto::AlignGuide),
    /// 左键点了托盘图标（图标的物理像素矩形）：切换快捷面板（F-1068）。
    TrayClick(egui::Rect),
    /// 快捷面板需要重画（亮度读写完成或 egui 请求）。
    PanelRepaint,
    /// macOS：把本机正在进行的拖放交给接收窗口「接住」（T-508）。
    #[cfg(target_os = "macos")]
    CatchDrop,
    QuitReady,
}

struct App {
    proxy: EventLoopProxy<UserEvent>,
    args: Args,
    first_run: bool,
    // GUI（resumed 时创建）
    gl_window: Option<GlutinWindowContext>,
    /// 穿越提示浮层（首次穿越时创建）；创建失败后不再重试。
    crossing_overlay: Option<crossing_overlay::CrossingOverlay>,
    crossing_overlay_failed: bool,
    /// 当前绑定的是浮层的 GL 上下文：只在两个窗口之间切换时才 make_current
    /// （Windows WGL 上重复 make_current 也会触发驱动同步）。
    /// 当前 GL 上下文属于哪个浮层（None = 主窗口）。各窗口绘制前据此决定是否切换上下文。
    current_overlay: Option<OverlayKind>,
    drag_badge: Option<drag_badge::DragBadge>,
    drag_badge_failed: bool,
    /// 顶部液态玻璃状态胶囊与快控面板（Phase 2）。
    status_capsule: Option<status_capsule::StatusCapsule>,
    status_capsule_failed: bool,
    /// 对齐参考线浮层（懒创建）与待处理的本机显示请求（界面绘制时置位，事件循环里执行）。
    align_guide: Option<align_guide::AlignGuide>,
    align_guide_failed: bool,
    pending_guide: Option<GuideCommand>,
    /// 对齐调整卡片是否打开（点击空间排列两设备之间弹出）。
    align_card_open: bool,
    /// 托盘快捷面板与后台亮度服务（第一次打开时创建，F-1068）。
    panel: Option<views::tray_panel::TrayPanel>,
    panel_failed: bool,
    brightness: Option<crate::brightness::BrightnessService>,
    #[cfg(target_os = "macos")]
    drop_catcher: Option<drop_catcher::DropCatcher>,
    /// 主窗口自己的下一次唤醒时间：浮层定时器把事件循环叫醒时，主窗口未到期就不重绘。
    main_wake_at: Option<std::time::Instant>,
    gl: Option<Arc<egui_glow::glow::Context>>,
    egui_glow: Option<egui_glow::EguiGlow>,
    tray: Option<TrayIcon>,
    repaint_after: Duration,
    /// 设置窗口是否处于显示态；隐藏到托盘后停止 egui 布局与 OpenGL 液态玻璃渲染。
    window_visible: bool,
    /// 窗口被完全遮挡或最小化（winit `Occluded`）时同样停止渲染。
    window_occluded: bool,
    // 业务
    handle: DaemonHandle,
    config: Arc<Mutex<Config>>,
    peer_ip: String,
    autostart_on: bool,
    toggle_label: &'static str,
    /// ⌘W/Ctrl+W 按下待处理：draw 期间窗口句柄已移出 self，隐藏动作延到 redraw 末尾执行（T-607）。
    hide_requested: bool,
    /// 最近一次诊断导出的结果提示（T-810），显示在按钮下方。
    diag_result: Option<String>,
    /// 最近一次剪贴板历史回填的结果提示（T-808）。
    clip_result: Option<String>,
    /// 主工作台共享记录页：搜索关键词、筛选标签、短语表单、备注编辑与缩略图缓存。
    clip_search: String,
    clip_filter: usize,
    clip_adding_phrase: bool,
    clip_phrase_draft: String,
    clip_phrase_note: String,
    clip_editing_note: Option<(u64, String)>,
    clip_thumbs: std::collections::HashMap<u64, egui::TextureHandle>,
    /// 按前台应用自动锁定规则的文本编辑草稿（逗号分隔）。
    auto_lock_apps_draft: String,
    #[cfg(windows)]
    sharing_files: bool,
    section: views::Section,
    motion: views::MotionState,
    manual_connection: bool,
    connection_notice: Option<String>,
    form_error: Option<String>,
    local_ips: Vec<String>,
    settings_notice: Option<(String, std::time::Instant)>,
    confirm_forget_devices: bool,
    ui_preview: bool,
    pending_forget_device: Option<String>,
    forget_all_pending: bool,
    quitting: bool,
    activation_pending: bool,
    instance_accepting: Option<Arc<AtomicBool>>,
}

impl App {
    fn new(args: Args, first_run: bool, proxy: EventLoopProxy<UserEvent>) -> Self {
        let ui_preview = ui_preview_enabled();
        let mut cfg = if ui_preview {
            Config::default()
        } else {
            config::load()
        };
        if first_run && !ui_preview {
            cfg = Config::from_args(&args);
            let _ = config::save(&cfg);
        }
        // 显式命令行端口覆盖本次GUI会话，地址卡片与真正监听端口使用同一配置。
        if let Some(port) = args.port.filter(|port| *port != 0) {
            cfg.port = Some(port);
        }
        if ui_preview && preview_promo() {
            // 宣传片场景（虚构）：本机为 Windows 笔记本，右侧是书房 Mac，左侧是会议室电脑。
            crate::device_model::set_local_for_preview(crate::device_model::DeviceModel {
                form: crate::device_model::DeviceForm::Laptop,
                name: "Windows 笔记本".into(),
            });
            crate::device_model::set_computer_name_for_preview("DESKTOP-PROMO");
            cfg.device_name = Some("我的笔记本".into());
            cfg.onboarding_done = true;
            for (fingerprint, name, side) in [
                ([1; 32], "书房 Mac", ms_proto::Edge::Right),
                ([0xe7; 32], "会议室电脑", ms_proto::Edge::Left),
            ] {
                let _ = cfg
                    .devices
                    .upsert_authenticated(fingerprint, name, None, side);
            }
            let _ = cfg
                .devices
                .select(&ms_core::topology::DeviceId::from_fingerprint([1; 32]).to_string());
        } else if ui_preview
            && std::env::var("FESILENT_UI_PREVIEW_DEVICES").ok().as_deref() == Some("1")
        {
            for (fingerprint, name, side) in [
                ([1; 32], "书房电脑 · 预览", ms_proto::Edge::Right),
                ([2; 32], "笔记本 · 预览", ms_proto::Edge::Left),
            ] {
                let _ = cfg
                    .devices
                    .upsert_authenticated(fingerprint, name, None, side);
            }
            let _ = cfg
                .devices
                .select(&ms_core::topology::DeviceId::from_fingerprint([1; 32]).to_string());
        }
        let peer_ip = cfg.connect.clone().unwrap_or_default();
        let manual_connection = !peer_ip.is_empty();
        let config = Arc::new(Mutex::new(cfg));
        let handle = DaemonHandle::new(Arc::clone(&config), args.log_dir.clone());
        if ui_preview {
            match std::env::var("FESILENT_UI_PREVIEW_STATE").ok().as_deref() {
                Some("connected") => {
                    handle.running.store(true, Ordering::Release);
                    handle.status.set_connected(true);
                    handle.status.set_rtt_ms(3);
                    handle.status.set_crossing_mode(Some(
                        ms_core::physical::CrossingMode::Physical {
                            own_inches: 14.0,
                            peer_inches: 37.0,
                        },
                    ));
                    // 预览：14″ 笔记本（本机）在左、37″ 显示器（对端）在右，供空间排列按比例画。
                    let mon = |w: f64, h: f64, wmm: f64, hmm: f64| ms_core::physical::Monitor {
                        rect: ms_platform::Rect {
                            x: 0.0,
                            y: 0.0,
                            w,
                            h,
                        },
                        width_mm: wmm,
                        height_mm: hmm,
                    };
                    let (own, peer) = (
                        mon(2880.0, 1800.0, 302.0, 189.0),
                        mon(3840.0, 2160.0, 819.6, 468.9),
                    );
                    handle.status.set_physical_layout(Some((
                        ms_core::physical::LayoutSnapshot {
                            own: vec![own],
                            peer: vec![peer],
                            own_rect: own.rect,
                            peer_rect: peer.rect,
                            side: ms_proto::Edge::Right,
                        },
                        true,
                    )));
                    if preview_promo() {
                        populate_promo_nearby(&handle.status);
                        handle.status.set_peer_fingerprint([1; 32]);
                        handle.status.set_peer_model(
                            [1; 32],
                            crate::device_model::DeviceModel {
                                form: crate::device_model::DeviceForm::CompactDesktop,
                                name: "Mac mini".into(),
                            },
                        );
                        handle.status.set_screens(crate::status::ScreenPair {
                            local: (1600.0, 1000.0),
                            peer: (2560.0, 1440.0),
                        });
                    } else if std::env::var("FESILENT_UI_PREVIEW_DEVICES").ok().as_deref()
                        == Some("1")
                    {
                        handle.status.set_peer_fingerprint([1; 32]);
                        for (id, name, model, form, os, battery) in [
                            (
                                "01".repeat(16),
                                "书房电脑 · 预览",
                                "ThinkPad X1 Carbon",
                                1,
                                "windows",
                                Some((84, true)),
                            ),
                            (
                                "02".repeat(16),
                                "笔记本 · 预览",
                                "MacBook Air",
                                1,
                                "macos",
                                Some((42, false)),
                            ),
                        ] {
                            handle.status.upsert_nearby(ms_net::PeerInfo {
                                device_id: id,
                                name: name.into(),
                                proto_ver: 10,
                                addrs: vec![std::net::IpAddr::from([192, 168, 3, 20])],
                                port: 53728,
                                model: Some(model.into()),
                                form: Some(form),
                                os: Some(os.into()),
                                busy: false,
                                battery,
                                peripherals: if battery.is_some() {
                                    vec![
                                        ms_net::PeerPeripheral {
                                            name: "MX Master 3S".into(),
                                            percent: Some(82),
                                            estimated: false,
                                            wired: false,
                                        },
                                        ms_net::PeerPeripheral {
                                            name: "MX Keys".into(),
                                            percent: Some(28),
                                            estimated: false,
                                            wired: false,
                                        },
                                    ]
                                } else {
                                    Vec::new()
                                },
                            });
                        }
                    }
                }
                Some("reconnecting") => {
                    handle.running.store(true, Ordering::Release);
                    handle.status.set_phase(ConnectionPhase::Reconnecting);
                }
                _ => {}
            }
        }
        let auto_lock_apps_draft = config
            .lock()
            .map(|c| c.auto_lock_apps.join(", "))
            .unwrap_or_default();
        // 初始化零拷贝文件中转架（File Shelf）；预览模式注入虚构样例不落盘。
        crate::shelf::init(
            (!ui_preview)
                .then(crate::shelf::default_storage_path)
                .flatten(),
        );
        if ui_preview {
            crate::shelf::seed_preview_samples();
        }
        // 初始化跨机剪贴板工作台（容量、保留策略、收藏持久化目录；预览模式纯内存）。
        {
            let (cap, retention) = config
                .lock()
                .map(|c| (c.clip_history, c.clip_retention))
                .unwrap_or((cliphist::DEFAULT_CAP, cliphist::ClipRetention::SessionOnly));
            let storage = (!ui_preview).then(cliphist::default_storage_dir).flatten();
            cliphist::init(cap, retention, storage);
            if ui_preview {
                cliphist::seed_preview_samples();
            }
        }
        Self {
            proxy,
            args,
            first_run,
            gl_window: None,
            crossing_overlay: None,
            crossing_overlay_failed: false,
            current_overlay: None,
            drag_badge: None,
            drag_badge_failed: false,
            status_capsule: None,
            status_capsule_failed: false,
            align_guide: None,
            align_guide_failed: false,
            pending_guide: None,
            panel: None,
            panel_failed: false,
            brightness: None,
            // 预览可直接打开对齐卡片检查样式（FESILENT_UI_PREVIEW_ALIGN_CARD=1）。
            align_card_open: ui_preview
                && std::env::var("FESILENT_UI_PREVIEW_ALIGN_CARD")
                    .ok()
                    .as_deref()
                    == Some("1"),
            #[cfg(target_os = "macos")]
            drop_catcher: None,
            main_wake_at: None,
            gl: None,
            egui_glow: None,
            tray: None,
            repaint_after: Duration::MAX,
            window_visible: false,
            window_occluded: false,
            handle,
            config,
            peer_ip,
            autostart_on: !ui_preview && autostart_enabled(),
            toggle_label: "启用互控",
            hide_requested: false,
            diag_result: None,
            clip_result: None,
            clip_search: String::new(),
            clip_filter: 0,
            clip_adding_phrase: false,
            clip_phrase_draft: String::new(),
            clip_phrase_note: String::new(),
            clip_editing_note: None,
            clip_thumbs: std::collections::HashMap::new(),
            auto_lock_apps_draft,
            // 预览可直接打开指定页面检查布局（FESILENT_UI_PREVIEW_SECTION=controls 等）。
            #[cfg(windows)]
            sharing_files: ui_preview
                && std::env::var("FESILENT_UI_PREVIEW_SECTION").as_deref() == Ok("files"),
            section: if ui_preview {
                views::Section::from_preview_env()
            } else {
                views::Section::Connection
            },
            motion: views::MotionState::new(),
            manual_connection,
            connection_notice: None,
            form_error: None,
            local_ips: Vec::new(),
            settings_notice: None,
            confirm_forget_devices: false,
            pending_forget_device: None,
            forget_all_pending: false,
            quitting: false,
            activation_pending: false,
            instance_accepting: None,
            ui_preview,
        }
    }

    /// 本机能否从屏幕边缘主动发起控制：非 Mac 可以；Mac 需用户打开「允许这台 Mac 主动
    /// 控制对端」，或对端也是 Mac（两台 Mac 互连时没有 Windows 作主控，自动允许）。
    fn can_initiate_here(&self, cfg: &Config) -> bool {
        !self.is_mac_ui()
            || cfg.mac_control
            || self.handle.status.peer_os() == Some(ms_proto::OS_MACOS)
    }

    fn is_mac_ui(&self) -> bool {
        if self.ui_preview {
            preview_platform(std::env::var("FESILENT_UI_PREVIEW").ok().as_deref())
                .unwrap_or(cfg!(target_os = "macos"))
        } else {
            cfg!(target_os = "macos")
        }
    }

    /// 显示设置窗口。mac 上置顶但**不抢键盘焦点**（orderFrontRegardless，T-611）：
    /// winit `set_visible(true)` 在 mac 是 makeKeyAndOrderFront，窗口一显示即成
    /// key window，对端控制本机时注入按键全被面板捕获、无法向其他应用输入；
    /// 想在面板内输入时点击面板即可正常获焦。其余平台保持 set_visible+focus。
    fn show_window(&mut self) {
        if self.gl_window.is_none() {
            return;
        }
        self.window_visible = true;
        self.window_occluded = false;
        let Some(w) = &self.gl_window else { return };
        // T-613 取证：窗口显隐落日志，便于与「键盘链路计数」按时间对齐
        tracing::info!(target: "mouseshare::ui", "设置窗口显示");
        #[cfg(target_os = "macos")]
        {
            use winit::raw_window_handle::RawWindowHandle;
            if let Ok(h) = w.window().window_handle()
                && let RawWindowHandle::AppKit(ah) = h.as_raw()
            {
                ms_platform_macos::window::order_front_without_focus(ah.ns_view.as_ptr());
                return;
            }
            w.window().set_visible(true);
        }
        #[cfg(not(target_os = "macos"))]
        {
            w.window().set_visible(true);
            w.window().focus_window();
        }
    }

    /// 主动重开与自动通知分开处理：仅用户动作恢复最小化并请求键盘焦点。
    fn activate_window(&mut self) {
        if self.quitting {
            return;
        }
        if self.gl_window.is_none() {
            self.activation_pending = true;
            return;
        }
        self.activation_pending = false;
        self.window_visible = true;
        self.window_occluded = false;
        let Some(window) = &self.gl_window else {
            return;
        };
        window.window().set_minimized(false);
        window.window().set_visible(true);
        window.window().focus_window();
        window.window().request_redraw();
        tracing::info!(target: "mouseshare::ui", "再次打开：已恢复现有设置窗口");
    }

    /// 处理一次菜单动作（托盘或自测触发，均在主线程）。
    fn on_menu(&mut self, id: &str) {
        match id {
            "toggle" => {
                if self.quitting || self.pending_forget_device.is_some() || self.forget_all_pending
                {
                    return;
                }
                let running = if self.handle.is_running() {
                    self.handle.stop();
                    false
                } else {
                    self.handle.start();
                    self.handle.is_running()
                };
                self.set_toggle_text(running);
            }
            "capsule" => {
                let mode = self
                    .config
                    .lock()
                    .map(|c| c.capsule_mode)
                    .unwrap_or(config::CapsuleMode::AlwaysVisible);
                if let Some(capsule) = self.status_capsule.as_mut() {
                    let effective = if mode == config::CapsuleMode::Off {
                        config::CapsuleMode::EventOnly
                    } else {
                        mode
                    };
                    capsule.toggle_expanded(effective);
                }
            }
            "settings" => {
                self.activate_window();
                // 主动渲染一帧：不等系统 RedrawRequested，规避"被遮挡窗口不重绘"导致的空白
                self.redraw();
            }
            "quit" => {
                if self.quitting || self.pending_forget_device.is_some() || self.forget_all_pending
                {
                    return;
                }
                self.quitting = true;
                if let Some(accepting) = &self.instance_accepting {
                    accepting.store(false, Ordering::Release);
                }
                self.handle.stop();
                let previous = self.handle.thread.take();
                let proxy = self.proxy.clone();
                std::thread::spawn(move || {
                    if let Some(thread) = previous {
                        let _ = thread.join();
                    }
                    let _ = proxy.send_event(UserEvent::QuitReady);
                });
            }
            _ => {}
        }
    }

    fn set_toggle_text(&mut self, running: bool) {
        let label = if running {
            "暂停连接"
        } else {
            "连接设备"
        };
        if self.toggle_label == label {
            return;
        }
        self.toggle_label = label;
        // 整体重建菜单替换（见 build_tray_menu 注释：set_text 真机不可靠）
        if let Some(tray) = &self.tray {
            tray.set_menu(Some(Box::new(build_tray_menu(running))));
        }
    }

    /// 渲染一帧设置界面。
    fn redraw(&mut self) {
        if let Some(outcome) = self.handle.take_operation_result() {
            match outcome {
                Ok(message) => {
                    if let Some(fingerprint) = self.pending_forget_device.take() {
                        let mut cfg = self
                            .config
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .clone();
                        let selected =
                            cfg.devices.active_target.as_deref() == Some(fingerprint.as_str());
                        cfg.devices.remove(&fingerprint);
                        if selected {
                            cfg.connect = None;
                            self.manual_connection = false;
                            self.peer_ip.clear();
                        }
                        self.store_config(&cfg);
                    }
                    if self.forget_all_pending {
                        let mut cfg = self
                            .config
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .clone();
                        cfg.devices = crate::devices::DeviceCatalog::default();
                        cfg.connect = None;
                        self.store_config(&cfg);
                        self.manual_connection = false;
                        self.peer_ip.clear();
                        self.forget_all_pending = false;
                    }
                    self.settings_notice = Some((message, std::time::Instant::now()));
                }
                Err(error) => {
                    self.pending_forget_device = None;
                    self.forget_all_pending = false;
                    self.form_error = Some(error);
                }
            }
        }
        self.apply_name_sync();
        if !self.window_visible || self.window_occluded {
            // 窗口隐藏或被完全遮挡：只同步托盘菜单与后台操作结果，不跑布局、不拷贝帧缓冲。
            self.set_toggle_text(self.handle.is_running());
            return;
        }
        let (Some(mut egui_glow), Some(gl_window)) = (self.egui_glow.take(), self.gl_window.take())
        else {
            return;
        };
        if self.current_overlay.is_some() {
            gl_window.make_current();
            self.current_overlay = None;
        }
        egui_glow.run(gl_window.window(), |ctx| self.draw(ctx));
        if let Some(gl) = &self.gl {
            use egui_glow::glow::HasContext as _;
            // SAFETY: gl 由 resumed 初始化，当前上下文有效
            unsafe {
                if gl_window.native_material {
                    gl.clear_color(0.0, 0.0, 0.0, 0.0);
                } else if views::is_dark_theme() {
                    gl.clear_color(0.055, 0.067, 0.102, 1.0);
                } else {
                    gl.clear_color(0.961, 0.965, 0.973, 1.0);
                }
                gl.clear(egui_glow::glow::COLOR_BUFFER_BIT);
            }
        }
        egui_glow.paint(gl_window.window());
        // 托盘面板打开时截图请求留给面板（预览检查面板样式）。
        if self.ui_preview && !self.panel.as_ref().is_some_and(|p| p.is_open()) {
            capture_frame_if_requested(self.gl.as_deref(), gl_window.window());
        }
        gl_window.swap_buffers();
        if self.hide_requested {
            self.hide_requested = false;
            tracing::info!(target: "mouseshare::ui", "设置窗口隐藏（快捷键）");
            gl_window.window().set_visible(false);
            self.window_visible = false;
        }
        self.egui_glow = Some(egui_glow);
        self.gl_window = Some(gl_window);
    }
}

/// 托盘菜单（初始「启用互控」；切换时整体重建，见 set_toggle_text）。
fn build_tray() -> Option<TrayIcon> {
    let mut tb = TrayIconBuilder::new()
        .with_menu(Box::new(build_tray_menu(false)))
        // 左键弹快捷面板，右键仍是菜单（F-1068）。
        .with_menu_on_left_click(false)
        .with_tooltip("Fesilent Mouse");
    if let Some(ic) = load_tray_icon() {
        tb = tb.with_icon(ic);
    }
    match tb.build() {
        Ok(t) => {
            // mac 菜单栏：模板图标，系统按深/浅色模式自动反色（只用 alpha 形状）
            #[cfg(target_os = "macos")]
            t.set_icon_as_template(true);
            Some(t)
        }
        Err(e) => {
            tracing::error!(target: "mouseshare::ui", error = %e, "托盘创建失败");
            None
        }
    }
}

impl App {
    /// 用已创建的 GL 窗口初始化 egui；返回是否需要立即显示设置窗口。
    fn init_gui(&mut self, event_loop: &ActiveEventLoop, gl_window: GlutinWindowContext) -> bool {
        // SAFETY: 用 glutin 的 proc 加载器构造 glow 上下文
        let gl = unsafe {
            egui_glow::glow::Context::from_loader_function(|s| {
                std::ffi::CString::new(s)
                    .map(|c| gl_window.get_proc_address(&c))
                    .unwrap_or(std::ptr::null())
            })
        };
        crossing_overlay::log_gl_renderer(&gl, "主窗口");
        let gl = Arc::new(gl);
        let egui_glow = egui_glow::EguiGlow::new(event_loop, gl.clone(), None, None, true);
        install_cjk_font(&egui_glow.egui_ctx);
        // 预览素材采集：FESILENT_UI_ZOOM=2 以 2 倍像素渲染同一布局（1x 显示器上取得高清素材）。
        if self.ui_preview
            && let Some(zoom) = std::env::var("FESILENT_UI_ZOOM")
                .ok()
                .and_then(|v| v.parse::<f32>().ok())
                .filter(|z| (0.5..=4.0).contains(z))
        {
            egui_glow.egui_ctx.set_zoom_factor(zoom);
        }
        let dark = effective_dark_mode(
            self.config
                .lock()
                .map(|c| c.theme_mode)
                .unwrap_or(config::ThemeMode::System),
        );
        apply_main_window_dark_native(gl_window.window(), dark);
        views::install_theme(&egui_glow.egui_ctx, gl_window.native_material, dark);

        // egui 请求重绘 → 经 proxy 转成 UserEvent::Repaint
        let proxy = self.proxy.clone();
        egui_glow
            .egui_ctx
            .set_request_repaint_callback(move |info| {
                let _ = proxy.send_event(UserEvent::Repaint(info.delay));
            });

        let show_window = self.ui_preview
            || self.first_run
            || std::env::var("FESILENT_SHOW_WINDOW").is_ok_and(|value| value == "1");
        if show_window {
            gl_window.window().set_visible(true);
            self.window_visible = true;
        }

        self.gl_window = Some(gl_window);
        self.gl = Some(gl);
        self.egui_glow = Some(egui_glow);
        show_window
    }
}

impl App {
    /// 应用守护线程收到的名称同步：对方报来的自己的名字、对方给本机起的新名字。
    /// 窗口隐藏时也在后台轮询里执行，直接保存设置。
    fn apply_name_sync(&mut self) {
        let peer = self.handle.status.take_peer_reported_name();
        let local = self.handle.status.take_local_rename();
        if peer.is_none() && local.is_none() {
            return;
        }
        let mut cfg = self
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mut changed = false;
        if let Some((fingerprint, name)) = peer {
            changed |= cfg.devices.apply_peer_name(fingerprint, &name);
        }
        if let Some(name) = local {
            if cfg.device_name.as_deref() != Some(name.as_str()) {
                cfg.device_name = Some(name.clone());
                changed = true;
                self.connection_notice = Some(format!("对方把本机改名为「{name}」。"));
            }
            // 采用后以新名字回报，对方据此确认同步完成。
            self.handle.status.queue_name(ms_proto::DeviceName {
                name: cfg.local_display_name(),
                yours: false,
            });
        }
        if changed {
            self.store_config(&cfg);
        }
    }

    /// 懒启动后台显示器亮度/DDC 与外设电量服务（供胶囊、主窗口与托盘面板共用）。
    pub(super) fn ensure_brightness_service(&mut self) {
        if self.brightness.is_some() {
            return;
        }
        let proxy = std::sync::Mutex::new(self.proxy.clone());
        let preview = self.ui_preview;
        let service = crate::brightness::BrightnessService::spawn(
            move || {
                if preview {
                    Some(crate::brightness::preview_backend())
                } else {
                    platform_brightness()
                }
            },
            move || {
                if preview {
                    Some(crate::brightness::preview_batteries())
                } else {
                    platform_batteries()
                }
            },
            move || {
                if let Ok(proxy) = proxy.lock() {
                    let _ = proxy.send_event(UserEvent::PanelRepaint);
                }
            },
        );
        service.refresh();
        self.brightness = Some(service);
    }

    /// 预先创建顶部液态玻璃状态胶囊窗口，并按用户设置同步常驻或隐藏形态。
    fn ensure_status_capsule(&mut self, event_loop: &ActiveEventLoop) {
        self.ensure_brightness_service();
        if self.status_capsule.is_none() && !self.status_capsule_failed && self.gl_window.is_some()
        {
            // SAFETY: 在事件循环回调（主线程、循环活跃）中创建胶囊 GL 上下文。
            match unsafe { status_capsule::StatusCapsule::new(event_loop) } {
                Ok(mut capsule) => {
                    let (mode, edge, anchor_x, keep_awake) = self
                        .config
                        .lock()
                        .map(|c| {
                            (
                                c.capsule_mode,
                                c.capsule_edge,
                                c.capsule_anchor_x,
                                c.keep_awake,
                            )
                        })
                        .unwrap_or((
                            config::CapsuleMode::AlwaysVisible,
                            config::CapsuleEdge::Top,
                            0.5,
                            false,
                        ));
                    if keep_awake && !self.ui_preview {
                        let _ = crate::brightness::set_keep_awake(true);
                    }
                    capsule.sync_anchor(edge, anchor_x);
                    capsule.sync_mode(mode);
                    if self.ui_preview
                        && let Ok(val) = std::env::var("FESILENT_UI_PREVIEW_CAPSULE")
                    {
                        capsule.apply_preview_override(val.trim());
                    }
                    self.status_capsule = Some(capsule);
                    self.current_overlay = Some(OverlayKind::Capsule);
                }
                Err(error) => {
                    tracing::warn!(target: "mouseshare::ui", %error, "顶部状态胶囊不可用，本次运行不再尝试");
                    self.status_capsule_failed = true;
                    self.current_overlay = Some(OverlayKind::Capsule);
                }
            }
        }
    }

    /// 合并本机与对端的外设，Windows 保留不同来源的同名设备。
    pub(super) fn merged_peripherals(
        &self,
        active_id: Option<&str>,
    ) -> Vec<status_capsule::CapsulePeripheral> {
        let local = self
            .brightness
            .as_ref()
            .map(|service| service.snapshot().peripherals)
            .unwrap_or_default();
        self.combine_peripherals(active_id, local)
    }

    fn combine_peripherals(
        &self,
        active_id: Option<&str>,
        local: Vec<ms_platform::battery::Peripheral>,
    ) -> Vec<status_capsule::CapsulePeripheral> {
        let mut out = Vec::with_capacity(local.len());
        {
            for p in local {
                out.push(status_capsule::CapsulePeripheral {
                    name: p.name,
                    percent: p.percent,
                    estimated: p.estimated,
                    wired: p.wired,
                    #[cfg(windows)]
                    stale: p.stale,
                    from_peer: false,
                });
            }
        }
        for p in self.handle.status.peer_peripherals(active_id) {
            if cfg!(windows)
                || !out
                    .iter()
                    .any(|existing| existing.name.eq_ignore_ascii_case(&p.name))
            {
                out.push(status_capsule::CapsulePeripheral {
                    name: p.name,
                    percent: p.percent,
                    estimated: p.estimated,
                    wired: p.wired,
                    #[cfg(windows)]
                    stale: !self.handle.status.connected(),
                    from_peer: true,
                });
            }
        }
        out
    }

    fn capsule_snapshot(&self) -> status_capsule::CapsuleSnapshot {
        let cfg = self
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let active_id = cfg.devices.active_target.clone();
        let active_name = active_id
            .as_deref()
            .and_then(|id| cfg.devices.record(id))
            .map(|r| r.name.clone())
            .or_else(|| cfg.connect.clone());
        #[cfg(windows)]
        let peer = self.handle.status.peer_fingerprint();
        #[cfg(windows)]
        let active_id = peer
            .map(|fp| ms_core::topology::DeviceId::from_fingerprint(fp).to_string())
            .or(active_id);
        #[cfg(windows)]
        let active_name = if peer.is_some() {
            active_id
                .as_deref()
                .and_then(|id| cfg.devices.record(id))
                .map(|r| r.name.clone())
                .or_else(|| self.handle.status.peer_address())
        } else {
            active_name
        };
        let devices = cfg
            .devices
            .records
            .iter()
            .map(|r| status_capsule::CapsuleDevice {
                id: r.fingerprint.clone(),
                name: r.name.clone(),
                battery: self.handle.status.battery_for_fingerprint(&r.fingerprint),
                #[cfg(windows)]
                busy: self.handle.status.peer_busy(&r.fingerprint),
            })
            .collect();
        #[cfg(windows)]
        let devices = windows_ui::active_first(devices, active_id.as_deref());
        let active_device_battery = self.handle.status.active_peer_battery().or_else(|| {
            active_id
                .as_deref()
                .and_then(|fp| self.handle.status.battery_for_fingerprint(fp))
        });
        let dark = effective_dark_mode(cfg.theme_mode);
        let shelf_items = crate::shelf::snapshot(self.ui_preview);
        let panel_state = self
            .brightness
            .as_ref()
            .map(|s| s.snapshot())
            .unwrap_or_default();
        #[cfg(windows)]
        let peripherals = self.combine_peripherals(active_id.as_deref(), panel_state.peripherals);
        #[cfg(not(windows))]
        let peripherals = self.merged_peripherals(active_id.as_deref());
        status_capsule::CapsuleSnapshot {
            dark,
            mode: cfg.capsule_mode,
            edge: cfg.capsule_edge,
            anchor_x: cfg.capsule_anchor_x,
            click_action: cfg.clip_click_action,
            shortcut_label: cfg.capsule_shortcut.label(),
            running: self.handle.is_running(),
            phase: self.handle.status.phase(),
            control_state: self.handle.status.control_state(),
            locked: self.handle.status.local_locked(),
            auto_lock_reason: self.handle.status.auto_lock_reason(),
            rtt_ms: self.handle.status.rtt_ms(),
            #[cfg(windows)]
            peer,
            active_device_id: active_id,
            active_device_name: active_name,
            active_device_battery,
            devices,
            shelf_items,
            displays: panel_state.displays,
            displays_loading: panel_state.loading,
            peripherals,
            #[cfg(windows)]
            local_read: panel_state.local_read,
            peripherals_loading: panel_state.batteries_loading,
            keep_awake: cfg.keep_awake,
            physical_align: cfg.physical_align,
        }
    }

    /// 执行用户在胶囊或主工作台触发的剪贴板直贴/复制动作。
    pub(super) fn trigger_clip_action(
        &mut self,
        id: u64,
        paste: bool,
        plain_text: bool,
        from_capsule: bool,
    ) {
        let Some(entry) = cliphist::snapshot().into_iter().find(|e| e.id == id) else {
            return;
        };
        let Some(content) = entry.refill else {
            self.clip_result = Some("该条目超过大小上限，仅保留预览。".into());
            return;
        };
        let (mode, toasts_on) = self
            .config
            .lock()
            .map(|c| (c.capsule_mode, c.capsule_toasts))
            .unwrap_or((config::CapsuleMode::AlwaysVisible, true));
        if from_capsule
            && paste
            && let Some(capsule) = self.status_capsule.as_mut()
        {
            capsule.collapse_for_paste(mode);
        }
        if self.ui_preview {
            let msg = if paste {
                "预览模式：已模拟一键直贴。".to_owned()
            } else {
                "预览模式：未写入系统剪贴板。".to_owned()
            };
            self.clip_result = Some(msg.clone());
            if toasts_on && let Some(capsule) = self.status_capsule.as_mut() {
                capsule.show_toast(
                    status_capsule::CapsuleToast::info(
                        "预览",
                        "剪贴板操作",
                        msg,
                        egui::Color32::from_rgb(79, 70, 229),
                    ),
                    mode,
                );
            }
            return;
        }
        let outcome: Result<String, String> = if paste {
            match daemon::paste_clipboard(&content, plain_text) {
                Ok(true) => Ok(if plain_text {
                    "已以纯文本直贴到原窗口。".into()
                } else {
                    "已一键直贴到原窗口。".into()
                }),
                Ok(false) => Ok("已复制到剪贴板（授予辅助功能权限后可自动粘贴）。".into()),
                Err(error) => Err(format!("粘贴失败：{error}")),
            }
        } else {
            let payload = if plain_text {
                match &content {
                    ms_platform::ClipboardContent::Html(h) => {
                        ms_platform::ClipboardContent::Text(ms_platform::html_to_text(h))
                    }
                    other => other.clone(),
                }
            } else {
                content
            };
            daemon::write_clipboard(&payload)
                .map(|()| "已复制到本机剪贴板，可以粘贴。".into())
                .map_err(|error| format!("复制失败：{error}"))
        };
        match outcome {
            Ok(msg) => {
                self.clip_result = Some(msg.clone());
                if !from_capsule
                    && toasts_on
                    && let Some(capsule) = self.status_capsule.as_mut()
                {
                    capsule.show_toast(
                        status_capsule::CapsuleToast::info(
                            "剪贴板",
                            "操作完成",
                            msg,
                            egui::Color32::from_rgb(22, 163, 74),
                        ),
                        mode,
                    );
                }
            }
            Err(err) => {
                self.clip_result = Some(err.clone());
                if toasts_on && let Some(capsule) = self.status_capsule.as_mut() {
                    capsule.show_toast(
                        status_capsule::CapsuleToast::info(
                            "失败",
                            "剪贴板失败",
                            err,
                            egui::Color32::from_rgb(220, 38, 38),
                        ),
                        mode,
                    );
                }
            }
        }
    }

    fn handle_capsule_action(
        &mut self,
        action: status_capsule::CapsuleAction,
        _snapshot: &status_capsule::CapsuleSnapshot,
    ) {
        use status_capsule::CapsuleAction;
        match action {
            CapsuleAction::None => {}
            CapsuleAction::ToggleLock => {
                let next = !self.handle.status.local_locked();
                self.handle.status.request_local_lock(next);
            }
            CapsuleAction::ToggleRunning => {
                self.on_menu("toggle");
            }
            CapsuleAction::SelectDevice(id) => {
                #[cfg(windows)]
                {
                    let mut cfg = self
                        .config
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    let mut dirty = false;
                    self.connect_saved_device(&mut cfg, &mut dirty, &id);
                    if self.form_error.is_some() {
                        self.section = views::Section::Connection;
                        self.activate_window();
                        self.redraw();
                    }
                }
                #[cfg(not(windows))]
                {
                    let mut cfg = self
                        .config
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    if cfg.devices.select(&id).is_ok() {
                        if let Some(rec) = cfg.devices.record(&id) {
                            if let Some(placement) = rec.placement {
                                cfg.side = match placement.side {
                                    ms_proto::Edge::Left => "left",
                                    ms_proto::Edge::Top => "top",
                                    ms_proto::Edge::Bottom => "bottom",
                                    ms_proto::Edge::Right => "right",
                                }
                                .to_owned();
                                cfg.display_offset = placement.offset_px;
                            }
                            cfg.connect = rec.address.clone();
                            self.peer_ip = cfg.connect.clone().unwrap_or_default();
                            self.manual_connection = !self.peer_ip.is_empty();
                        }
                        self.store_config(&cfg);
                        if self.handle.is_running() {
                            self.handle.stop();
                            self.handle.start();
                        }
                    }
                }
            }
            CapsuleAction::OpenWorkspace => {
                #[cfg(windows)]
                {
                    self.section = views::Section::Connection;
                }
                self.activate_window();
                self.redraw();
            }
            CapsuleAction::OpenAlignCard => {
                self.section = views::Section::Connection;
                self.align_card_open = true;
                self.activate_window();
                self.redraw();
            }
            CapsuleAction::PasteClip { id, plain_text } => {
                self.trigger_clip_action(id, true, plain_text, true);
            }
            CapsuleAction::CopyClip { id, plain_text } => {
                self.trigger_clip_action(id, false, plain_text, true);
            }
            CapsuleAction::DecideTransfer(id, approve) => {
                transfers::center().decide(id, approve);
            }
            CapsuleAction::CancelTransfer(id) => {
                transfers::center().cancel(id);
            }
            CapsuleAction::SendShelfFile(id) => {
                let paths = crate::shelf::path_by_id(id).into_iter().collect();
                #[cfg(windows)]
                self.send_shelf_to(_snapshot.peer, paths);
                #[cfg(not(windows))]
                self.send_shelf_paths(paths);
            }
            #[cfg(windows)]
            CapsuleAction::SendBatch(paths) => self.send_shelf_to(_snapshot.peer, paths),
            #[cfg(not(windows))]
            CapsuleAction::SendAllShelf => {
                self.send_shelf_paths(crate::shelf::all_sendable_paths());
            }
            CapsuleAction::MoveAnchor { edge, anchor_x } => {
                let mut cfg = self
                    .config
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                cfg.capsule_edge = edge;
                cfg.capsule_anchor_x = anchor_x.clamp(0.05, 0.95);
                self.store_config(&cfg);
            }
            CapsuleAction::SetMode(mode) => {
                let mut cfg = self
                    .config
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                cfg.capsule_mode = mode;
                self.store_config(&cfg);
                if let Some(capsule) = self.status_capsule.as_mut() {
                    capsule.sync_mode(mode);
                }
            }
            #[cfg(windows)]
            CapsuleAction::RefreshBatteries => {
                self.ensure_brightness_service();
                if let Some(service) = &self.brightness {
                    service.refresh_batteries(true);
                }
            }
            CapsuleAction::RefreshDisplays => {
                self.ensure_brightness_service();
                if let Some(service) = &self.brightness {
                    service.refresh();
                }
            }
            CapsuleAction::DisplayBrightnessDrag { id, percent } => {
                self.ensure_brightness_service();
                if let Some(service) = &self.brightness {
                    service.drag(&id, percent);
                }
            }
            CapsuleAction::DisplayBrightnessRelease { id, percent } => {
                self.ensure_brightness_service();
                if let Some(service) = &self.brightness {
                    service.release(&id, percent);
                }
            }
            CapsuleAction::AllDisplaysBrightness { percent, release } => {
                self.ensure_brightness_service();
                if let Some(service) = &self.brightness {
                    let ids: Vec<String> = service
                        .snapshot()
                        .displays
                        .into_iter()
                        .filter(|d| d.unsupported.is_none())
                        .map(|d| d.id)
                        .collect();
                    for id in ids {
                        if release {
                            service.release(&id, percent);
                        } else {
                            service.drag(&id, percent);
                        }
                    }
                }
            }
            CapsuleAction::DisplayContrastDrag { id, percent } => {
                self.ensure_brightness_service();
                if let Some(service) = &self.brightness {
                    service.drag_contrast(&id, percent);
                }
            }
            CapsuleAction::DisplayContrast { id, percent } => {
                self.ensure_brightness_service();
                if let Some(service) = &self.brightness {
                    service.set_contrast(&id, percent);
                }
            }
            CapsuleAction::DisplayVolumeDrag { id, percent } => {
                self.ensure_brightness_service();
                if let Some(service) = &self.brightness {
                    service.drag_volume(&id, percent);
                }
            }
            CapsuleAction::DisplayVolume { id, percent } => {
                self.ensure_brightness_service();
                if let Some(service) = &self.brightness {
                    service.set_volume(&id, percent);
                }
            }
            CapsuleAction::DisplayInputSource { id, code } => {
                self.ensure_brightness_service();
                if let Some(service) = &self.brightness {
                    service.set_input_source(&id, code);
                }
            }
            CapsuleAction::ToggleKeepAwake => {
                let mut cfg = self
                    .config
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                cfg.keep_awake = !cfg.keep_awake;
                if !self.ui_preview {
                    let _ = crate::brightness::set_keep_awake(cfg.keep_awake);
                }
                self.store_config(&cfg);
            }
            CapsuleAction::SleepDisplay => {
                if !self.ui_preview {
                    crate::brightness::sleep_display();
                }
            }
        }
    }

    /// 将文件中转架选定文件通过既有 QUIC 后台通道直传对端。
    #[cfg(not(windows))]
    pub(super) fn send_shelf_paths(&mut self, paths: Vec<PathBuf>) {
        self.send_shelf_to(None, paths);
    }
    fn send_shelf_to(&mut self, _peer: Option<[u8; 32]>, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let (mode, toasts_on) = self
            .config
            .lock()
            .map(|c| (c.capsule_mode, c.capsule_toasts))
            .unwrap_or((config::CapsuleMode::AlwaysVisible, true));
        if self.ui_preview {
            let msg = format!("预览模式：已模拟发送 {} 个中转架文件。", paths.len());
            self.settings_notice = Some((msg.clone(), std::time::Instant::now()));
            if toasts_on && let Some(capsule) = self.status_capsule.as_mut() {
                capsule.show_toast(
                    status_capsule::CapsuleToast::info(
                        "中转架",
                        "预览发送",
                        msg,
                        egui::Color32::from_rgb(79, 70, 229),
                    ),
                    mode,
                );
            }
            return;
        }
        if !self.handle.status.connected() {
            self.form_error = Some("请先连接对端设备，再发送中转架文件。".into());
            return;
        }
        let count = paths.len();
        #[cfg(windows)]
        if paths.iter().any(|p| !p.is_file())
            || !_peer.is_some_and(|fp| self.handle.status.queue_for_peer(fp, paths))
        {
            self.form_error = Some("文件或连接目标已变化，请核对中转架后再发送。".into());
            self.section = views::Section::Sharing;
            self.activate_window();
            self.redraw();
            return;
        }
        #[cfg(not(windows))]
        self.handle.status.queue_shelf_send(paths);
        if toasts_on && let Some(capsule) = self.status_capsule.as_mut() {
            capsule.show_toast(
                status_capsule::CapsuleToast::info(
                    "发送中",
                    "开始发送中转架文件",
                    format!("正在发往对端（{count} 个文件）"),
                    egui::Color32::from_rgb(79, 70, 229),
                ),
                mode,
            );
        }
    }

    pub(super) fn sync_theme_from_config(&mut self) {
        let mode = self
            .config
            .lock()
            .map(|c| c.theme_mode)
            .unwrap_or(config::ThemeMode::System);
        let dark = effective_dark_mode(mode);
        if let (Some(egui_glow), Some(gl_window)) = (&self.egui_glow, &self.gl_window) {
            apply_main_window_dark_native(gl_window.window(), dark);
            views::install_theme(&egui_glow.egui_ctx, gl_window.native_material, dark);
            gl_window.window().request_redraw();
        }
        if let Some(capsule) = self.status_capsule.as_mut() {
            capsule.request_frame();
        }
    }

    fn update_edge_tension(&mut self, event_loop: &ActiveEventLoop, x: f64, y: f64, tension: f32) {
        let enabled = self
            .config
            .lock()
            .map(|c| c.edge_tension_effect)
            .unwrap_or(true);
        if !enabled || self.crossing_overlay_failed {
            return;
        }
        if tension <= 0.01 && self.crossing_overlay.is_none() {
            return;
        }
        if self.crossing_overlay.is_none() {
            // SAFETY: 在事件循环回调（主线程、循环活跃）中创建浮层 GL 上下文。
            match unsafe { crossing_overlay::CrossingOverlay::new(event_loop) } {
                Ok(overlay) => {
                    self.crossing_overlay = Some(overlay);
                    self.current_overlay = Some(OverlayKind::Crossing);
                }
                Err(error) => {
                    tracing::warn!(target: "mouseshare::ui", %error, "穿越/蓄力浮层不可用，本次运行不再尝试");
                    self.crossing_overlay_failed = true;
                    self.current_overlay = Some(OverlayKind::Crossing);
                    return;
                }
            }
        }
        let reduced = prefers_reduced_motion_now();
        if let Some(overlay) = self.crossing_overlay.as_mut() {
            overlay.set_tension(x, y, tension, reduced);
        }
    }

    fn sync_capsule_mode_from_config(&mut self) {
        let (mode, edge, anchor_x) = self
            .config
            .lock()
            .map(|c| (c.capsule_mode, c.capsule_edge, c.capsule_anchor_x))
            .unwrap_or((
                config::CapsuleMode::AlwaysVisible,
                config::CapsuleEdge::Top,
                0.5,
            ));
        if let Some(capsule) = self.status_capsule.as_mut() {
            capsule.sync_anchor(edge, anchor_x);
            capsule.sync_mode(mode);
        }
    }

    /// 预先创建拖放图标窗口：首次拖到本机时不必当场建 GL 上下文（会卡一下）。
    /// 左键托盘图标：打开 / 收起快捷面板。面板与亮度服务第一次打开时创建（F-1068）。
    fn toggle_panel(&mut self, event_loop: &ActiveEventLoop, icon: egui::Rect) {
        if let Some(panel) = self.panel.as_mut()
            && panel.is_open()
        {
            panel.hide();
            return;
        }
        if self.gl_window.is_none() {
            return;
        }
        if self.panel.is_none() && !self.panel_failed {
            // SAFETY: 在事件循环回调（主线程、循环活跃）中创建面板 GL 上下文。
            match unsafe { views::tray_panel::TrayPanel::new(event_loop, self.proxy.clone()) } {
                Ok(panel) => {
                    tracing::info!(target: "mouseshare::ui", "托盘面板已创建");
                    self.panel = Some(panel);
                }
                Err(error) => {
                    tracing::warn!(target: "mouseshare::ui", %error, "托盘面板不可用，本次运行不再尝试");
                    self.panel_failed = true;
                }
            }
            // 创建会切换当前 GL 上下文：让主窗口下次绘制前切回。
            self.current_overlay = Some(OverlayKind::Panel);
        }
        self.ensure_brightness_service();
        if let (Some(panel), Some(service)) = (self.panel.as_mut(), &self.brightness) {
            service.refresh();
            panel.show_near(event_loop, icon);
        }
    }

    fn ensure_drag_badge(&mut self, event_loop: &ActiveEventLoop) {
        // 主窗口建好之前不建：各窗口 GL 上下文的切换以主窗口为基准。
        if self.drag_badge.is_none() && !self.drag_badge_failed && self.gl_window.is_some() {
            // SAFETY: 在事件循环回调（主线程、循环活跃）中创建图标窗口的 GL 上下文。
            match unsafe { drag_badge::DragBadge::new(event_loop) } {
                Ok(badge) => {
                    self.drag_badge = Some(badge);
                    self.current_overlay = Some(OverlayKind::Badge);
                }
                Err(error) => {
                    tracing::warn!(target: "mouseshare::ui", %error, "拖放图标不可用，本次运行不再尝试");
                    self.drag_badge_failed = true;
                    // 失败前可能已切到新窗口的 GL 上下文：让主窗口下次绘制前切回。
                    self.current_overlay = Some(OverlayKind::Badge);
                }
            }
        }
    }

    /// 显示 / 收起参考线；浮层第一次用到时创建，失败则本次运行不再尝试（F-1067 二期）。
    fn apply_guide(&mut self, event_loop: &ActiveEventLoop, command: GuideCommand) {
        match command {
            GuideCommand::Hide => {
                if let Some(guide) = self.align_guide.as_mut() {
                    guide.hide();
                }
            }
            GuideCommand::Show {
                placement,
                hold_until,
            } => {
                // 与拖动图标相同：主窗口 GL 初始化前不建浮层（否则会抢先占用 GL 上下文，
                // 预览冒烟实测偶发 GL_INVALID_OPERATION），请求留到下一轮。
                if self.gl_window.is_none() {
                    self.pending_guide = Some(command);
                    return;
                }
                if self.align_guide.is_none() && !self.align_guide_failed {
                    // SAFETY: 在事件循环回调（主线程、循环活跃）中创建浮层 GL 上下文。
                    match unsafe { align_guide::AlignGuide::new(event_loop) } {
                        Ok(guide) => {
                            tracing::info!(target: "mouseshare::ui", "对齐参考线浮层已创建");
                            self.align_guide = Some(guide);
                        }
                        Err(error) => {
                            tracing::warn!(target: "mouseshare::ui", %error, "对齐参考线浮层不可用，本次运行不再尝试");
                            self.align_guide_failed = true;
                        }
                    }
                    // 创建会切换当前 GL 上下文：让主窗口下次绘制前切回。
                    self.current_overlay = Some(OverlayKind::Guide);
                }
                if let Some(guide) = self.align_guide.as_mut() {
                    guide.show(placement, hold_until);
                }
            }
        }
    }

    fn show_drag_badge(
        &mut self,
        event_loop: &ActiveEventLoop,
        state: crate::status::DragBadgeState,
    ) {
        if state == crate::status::DragBadgeState::Hidden && self.drag_badge.is_none() {
            return;
        }
        self.ensure_drag_badge(event_loop);
        if let Some(badge) = self.drag_badge.as_mut() {
            badge.set(state);
        }
    }

    fn play_crossing(&mut self, event_loop: &ActiveEventLoop, x: f64, y: f64) {
        let enabled = self
            .config
            .lock()
            .map(|c| c.crossing_effect)
            .unwrap_or(true);
        if !enabled || self.crossing_overlay_failed {
            return;
        }
        if self.crossing_overlay.is_none() {
            // SAFETY: 在事件循环回调（主线程、循环活跃）中创建浮层 GL 上下文。
            match unsafe { crossing_overlay::CrossingOverlay::new(event_loop) } {
                Ok(overlay) => {
                    // 创建时浮层上下文已设为当前。
                    self.crossing_overlay = Some(overlay);
                    self.current_overlay = Some(OverlayKind::Crossing);
                }
                Err(error) => {
                    tracing::warn!(target: "mouseshare::ui", %error, "穿越提示浮层不可用，本次运行不再尝试");
                    self.crossing_overlay_failed = true;
                    // 失败前可能已切到新窗口的 GL 上下文：让主窗口下次绘制前切回。
                    self.current_overlay = Some(OverlayKind::Crossing);
                    return;
                }
            }
        }
        let reduced = prefers_reduced_motion_now();
        if let Some(overlay) = self.crossing_overlay.as_mut() {
            overlay.trigger(x, y, reduced);
        }
    }
}

/// 拥有独立 GL 上下文的浮层窗口。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OverlayKind {
    Crossing,
    Badge,
    Capsule,
    Guide,
    Panel,
}

/// 本机参考线的显示请求（空间排列拖动时由界面发出）。
#[derive(Debug, Clone, Copy, PartialEq)]
enum GuideCommand {
    Show {
        placement: align_guide::GuidePlacement,
        hold_until: Option<std::time::Instant>,
    },
    Hide,
}

/// 对端发来的参考线 → 本机屏幕上的贴边点（入口边 + 比例，语义同 EnterScreen）。
fn guide_placement_on(
    rect: &ms_platform::Rect,
    edge: ms_proto::Edge,
    ratio: f32,
) -> align_guide::GuidePlacement {
    let r = f64::from(ratio.clamp(0.0, 1.0));
    let (x, y) = match edge {
        ms_proto::Edge::Left => (rect.x, rect.y + r * rect.h),
        ms_proto::Edge::Right => (rect.x + rect.w, rect.y + r * rect.h),
        ms_proto::Edge::Top => (rect.x + r * rect.w, rect.y),
        ms_proto::Edge::Bottom => (rect.x + r * rect.w, rect.y + rect.h),
    };
    align_guide::GuidePlacement { edge, x, y }
}

fn prefers_reduced_motion_now() -> bool {
    #[cfg(target_os = "macos")]
    {
        ms_platform_macos::window::prefers_reduced_motion()
    }
    #[cfg(target_os = "windows")]
    {
        ms_platform_windows::window::prefers_reduced_motion()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        false
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.egui_glow.is_some() || self.tray.is_some() {
            return;
        }
        // SAFETY: 在 resumed（事件循环活跃）中创建 GL 上下文
        let show_window = match unsafe { GlutinWindowContext::new(event_loop) } {
            Ok(gl_window) => self.init_gui(event_loop, gl_window),
            Err(error) => {
                // 显卡驱动/远程桌面等环境下 GL 不可用：保留托盘与互控，不崩溃。
                tracing::error!(target: "mouseshare::ui", %error, "设置窗口无法创建，继续以托盘运行");
                false
            }
        };
        self.tray = build_tray();
        if self.gl_window.is_some() {
            self.ensure_drag_badge(event_loop);
            self.ensure_status_capsule(event_loop);
        }
        // 预览：FESILENT_UI_PREVIEW_PANEL=1 启动即打开托盘面板（假装点了主显示器右上角的图标）。
        if self.ui_preview
            && std::env::var("FESILENT_UI_PREVIEW_PANEL").ok().as_deref() == Some("1")
            && let Some(monitor) = event_loop.primary_monitor()
        {
            let (p, s) = (monitor.position(), monitor.size());
            let icon = egui::Rect::from_min_size(
                egui::pos2((p.x + s.width as i32 - 160) as f32, p.y as f32 + 2.0),
                egui::vec2(44.0, 44.0),
            );
            self.toggle_panel(event_loop, icon);
        }
        #[cfg(target_os = "macos")]
        {
            match drop_catcher::DropCatcher::new(event_loop) {
                Ok(catcher) => self.drop_catcher = Some(catcher),
                Err(error) => {
                    tracing::warn!(target: "mouseshare::ui", %error, "拖放接收窗口不可用，源端改为取消拖放");
                }
            }
        }
        if self.activation_pending && self.gl_window.is_some() {
            self.activate_window();
        }
        // args 已用于首启 config，之后不再需要
        let _ = &self.args;

        // 任务2：非首启且用户曾启用过 → 打开软件即自动开始互控，免手动点「启用」
        if !self.first_run && !self.ui_preview {
            let auto = self.config.lock().map(|c| c.auto_start).unwrap_or(false);
            if auto {
                tracing::info!(target: "mouseshare::ui", "auto_start 已开，自动启动互控");
                self.handle.start();
                self.set_toggle_text(self.handle.is_running());
            }
        }

        // 首启：主动渲染一帧，确保窗口立即有内容（不等系统重绘事件）
        if show_window {
            self.redraw();
        }
    }

    fn window_event(&mut self, _event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some(overlay) = self.crossing_overlay.as_mut()
            && overlay.id() == id
        {
            match event {
                WindowEvent::RedrawRequested => {
                    #[cfg(target_os = "windows")]
                    if !overlay.frame_due(std::time::Instant::now()) {
                        return;
                    }
                    overlay.draw(self.current_overlay != Some(OverlayKind::Crossing));
                    self.current_overlay = Some(OverlayKind::Crossing);
                }
                WindowEvent::Resized(size) => overlay.resized(size),
                _ => {}
            }
            return;
        }
        #[cfg(target_os = "macos")]
        if let Some(catcher) = self.drop_catcher.as_mut()
            && catcher.id() == id
        {
            match event {
                WindowEvent::HoveredFile(_) => catcher.on_hovered(),
                WindowEvent::DroppedFile(_) => catcher.on_dropped(),
                _ => {}
            }
            return;
        }
        if let Some(panel) = self.panel.as_mut()
            && panel.id() == id
        {
            match event {
                WindowEvent::RedrawRequested => {
                    if let Some(service) = &self.brightness {
                        let close =
                            panel.draw(self.current_overlay != Some(OverlayKind::Panel), service);
                        self.current_overlay = Some(OverlayKind::Panel);
                        if close {
                            panel.hide();
                        }
                    }
                }
                WindowEvent::Focused(focused) => panel.on_focus(focused),
                WindowEvent::CloseRequested => panel.hide(),
                WindowEvent::Resized(size) => {
                    panel.resize(size);
                    panel.request_redraw();
                }
                other => {
                    if panel.on_window_event(&other) {
                        panel.request_redraw();
                    }
                }
            }
            return;
        }
        if let Some(guide) = self.align_guide.as_mut()
            && guide.id() == id
        {
            match event {
                WindowEvent::RedrawRequested => {
                    guide.draw(self.current_overlay != Some(OverlayKind::Guide));
                    self.current_overlay = Some(OverlayKind::Guide);
                }
                WindowEvent::Resized(size) => guide.resized(size),
                _ => {}
            }
            return;
        }
        if let Some(badge) = self.drag_badge.as_mut()
            && badge.id() == id
        {
            match event {
                WindowEvent::RedrawRequested => {
                    badge.draw(self.current_overlay != Some(OverlayKind::Badge));
                    self.current_overlay = Some(OverlayKind::Badge);
                }
                WindowEvent::Resized(size) => badge.resized(size),
                #[cfg(target_os = "windows")]
                WindowEvent::ScaleFactorChanged { .. } | WindowEvent::Occluded(false) => {
                    badge.refresh_if_visible();
                }
                _ => {}
            }
            return;
        }
        if self.status_capsule.as_ref().is_some_and(|c| c.id() == id) {
            let (mode, hover_expand) = self
                .config
                .lock()
                .map(|c| (c.capsule_mode, c.capsule_hover_expand))
                .unwrap_or((config::CapsuleMode::AlwaysVisible, true));
            match event {
                WindowEvent::RedrawRequested => {
                    let snap = self.capsule_snapshot();
                    let make_current = self.current_overlay != Some(OverlayKind::Capsule);
                    let action = self
                        .status_capsule
                        .as_mut()
                        .map(|c| c.draw(&snap, make_current))
                        .unwrap_or(status_capsule::CapsuleAction::None);
                    self.current_overlay = Some(OverlayKind::Capsule);
                    self.handle_capsule_action(action, &snap);
                }
                WindowEvent::Resized(size) => {
                    let make_current = self.current_overlay != Some(OverlayKind::Capsule);
                    if let Some(capsule) = self.status_capsule.as_ref() {
                        capsule.resized(size, make_current);
                        self.current_overlay = Some(OverlayKind::Capsule);
                    }
                }
                other => {
                    if let Some(capsule) = self.status_capsule.as_mut() {
                        capsule.on_window_event(&other, mode, hover_expand);
                    }
                }
            }
            return;
        }
        match event {
            // 关窗 = 隐藏到托盘（不退出）
            WindowEvent::CloseRequested => {
                if let Some(w) = &self.gl_window {
                    tracing::info!(target: "mouseshare::ui", "设置窗口隐藏（关闭按钮）");
                    w.window().set_visible(false);
                }
                self.window_visible = false;
            }
            WindowEvent::Occluded(occluded) => {
                self.window_occluded = occluded;
                if !occluded && let Some(w) = &self.gl_window {
                    w.window().request_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                self.redraw();
            }
            WindowEvent::Resized(size) => {
                if let Some(w) = &self.gl_window {
                    w.resize(size);
                }
            }
            WindowEvent::DroppedFile(path) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "文件".into());
                let _ = crate::shelf::add_paths([path]);
                #[cfg(windows)]
                {
                    self.sharing_files = true;
                }
                self.settings_notice = Some((
                    if cfg!(windows) {
                        format!("已加入文件中转架：{name}")
                    } else {
                        format!("已加入零拷贝文件中转架：{name}")
                    },
                    std::time::Instant::now(),
                ));
                if let Some(w) = &self.gl_window {
                    w.window().request_redraw();
                }
            }
            other => {
                let resp = match (self.egui_glow.as_mut(), self.gl_window.as_ref()) {
                    (Some(eg), Some(w)) => Some(eg.on_window_event(w.window(), &other)),
                    _ => None,
                };
                if let (Some(resp), Some(w)) = (resp, &self.gl_window)
                    && resp.repaint
                {
                    w.window().request_redraw();
                }
            }
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::QuitReady => event_loop.exit(),
            UserEvent::Menu(id) => self.on_menu(&id),
            UserEvent::TrayClick(_icon) => {
                self.ensure_status_capsule(event_loop);
                let mode = self
                    .config
                    .lock()
                    .map(|c| c.capsule_mode)
                    .unwrap_or(config::CapsuleMode::AlwaysVisible);
                if let Some(capsule) = self.status_capsule.as_mut() {
                    capsule.toggle_screen_tab(mode);
                    #[cfg(windows)]
                    if capsule.screen_open()
                        && let Some(service) = &self.brightness
                    {
                        service.refresh_batteries(false);
                    }
                }
            }
            UserEvent::OpenCapsuleScreen => {
                self.ensure_status_capsule(event_loop);
                let mode = self
                    .config
                    .lock()
                    .map(|c| c.capsule_mode)
                    .unwrap_or(config::CapsuleMode::AlwaysVisible);
                if let Some(capsule) = self.status_capsule.as_mut() {
                    #[cfg(windows)]
                    if !capsule.screen_open() {
                        capsule.toggle_screen_tab(mode);
                    }
                    #[cfg(not(windows))]
                    capsule.toggle_screen_tab(mode);
                    #[cfg(windows)]
                    if let Some(service) = &self.brightness {
                        service.refresh_batteries(false);
                    }
                }
            }
            UserEvent::PanelRepaint => {
                if let Some(panel) = &self.panel {
                    panel.request_redraw();
                }
                if let Some(capsule) = self.status_capsule.as_mut() {
                    capsule.request_frame();
                }
                if self.window_visible
                    && !self.window_occluded
                    && let Some(w) = &self.gl_window
                {
                    w.window().request_redraw();
                }
            }
            UserEvent::Repaint(delay) => {
                self.repaint_after = delay;
                if delay.is_zero()
                    && self.window_visible
                    && !self.window_occluded
                    && let Some(w) = &self.gl_window
                {
                    w.window().request_redraw();
                }
            }
            UserEvent::Crossing(x, y) => self.play_crossing(event_loop, x, y),
            UserEvent::EdgeTension(x, y, tension) => {
                self.update_edge_tension(event_loop, x, y, tension)
            }
            UserEvent::DragBadge(files) => self.show_drag_badge(event_loop, files),
            UserEvent::ToggleCapsule => {
                self.ensure_status_capsule(event_loop);
                let mode = self
                    .config
                    .lock()
                    .map(|c| c.capsule_mode)
                    .unwrap_or(config::CapsuleMode::AlwaysVisible);
                if let Some(capsule) = self.status_capsule.as_mut() {
                    capsule.toggle_expanded(mode);
                }
            }
            UserEvent::ClipSynced(notice) => {
                let (mode, toasts_on) = self
                    .config
                    .lock()
                    .map(|c| (c.capsule_mode, c.capsule_toasts))
                    .unwrap_or((config::CapsuleMode::AlwaysVisible, true));
                if toasts_on && mode != config::CapsuleMode::Off {
                    self.ensure_status_capsule(event_loop);
                    if let Some(capsule) = self.status_capsule.as_mut() {
                        capsule.show_toast(status_capsule::CapsuleToast::from_clip(&notice), mode);
                    }
                }
            }
            UserEvent::CapsuleNotice {
                badge,
                title,
                detail,
                accent_kind,
            } => {
                let (mode, toasts_on) = self
                    .config
                    .lock()
                    .map(|c| (c.capsule_mode, c.capsule_toasts))
                    .unwrap_or((config::CapsuleMode::AlwaysVisible, true));
                if toasts_on && mode != config::CapsuleMode::Off {
                    self.ensure_status_capsule(event_loop);
                    let accent = match accent_kind {
                        1 => egui::Color32::from_rgb(22, 163, 74),
                        2 => egui::Color32::from_rgb(217, 119, 6),
                        3 => egui::Color32::from_rgb(220, 38, 38),
                        _ => egui::Color32::from_rgb(79, 70, 229),
                    };
                    if let Some(capsule) = self.status_capsule.as_mut() {
                        capsule.show_toast(
                            status_capsule::CapsuleToast::info(badge, title, detail, accent),
                            mode,
                        );
                    }
                }
            }
            UserEvent::AlignGuide(guide) => {
                let command = if guide.on {
                    self.handle
                        .status
                        .physical_layout()
                        .map(|(layout, _)| GuideCommand::Show {
                            placement: guide_placement_on(
                                &layout.own_rect,
                                guide.edge,
                                guide.ratio,
                            ),
                            // 接收端 3 秒无更新自动收起（断线兜底）。
                            hold_until: Some(std::time::Instant::now() + crate::status::GUIDE_HOLD),
                        })
                        .unwrap_or(GuideCommand::Hide)
                } else {
                    GuideCommand::Hide
                };
                self.apply_guide(event_loop, command);
            }
            #[cfg(target_os = "macos")]
            UserEvent::CatchDrop => match self.drop_catcher.as_mut() {
                Some(catcher) => catcher.catch(),
                None => ms_platform_macos::drag::abort_held_drag(),
            },
            UserEvent::TrayActivity(activity) => {
                if let Some(tray) = &self.tray {
                    let _ = tray.set_icon(tray_icon_for(activity));
                    #[cfg(target_os = "macos")]
                    tray.set_icon_as_template(true);
                    let _ = tray.set_tooltip(Some(activity.tooltip()));
                }
            }
            UserEvent::ShowWindow => {
                // 直接显示（不依赖刷新循环，隐藏态也能弹出大文件确认）；mac 不抢键盘焦点
                self.show_window();
                self.redraw();
            }
            UserEvent::ActivateWindow => {
                self.activate_window();
                self.redraw();
            }
            UserEvent::LocalAddressesChanged(addresses) => {
                // 宣传片场景不露出真实局域网地址。
                let addresses = if self.ui_preview && preview_promo() {
                    vec!["192.168.1.20".to_owned()]
                } else {
                    addresses
                };
                if self.local_ips != addresses {
                    self.local_ips = addresses;
                    self.redraw();
                }
            }
            UserEvent::PairingRequested => {
                if self.handle.status.pending_pairing().is_some() {
                    self.section = views::Section::Connection;
                    self.show_window();
                    self.redraw();
                }
            }
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(accepting) = &self.instance_accepting {
            accepting.store(false, Ordering::Release);
        }
        self.handle.stop();
        if let Some(thread) = self.handle.thread.take() {
            let _ = thread.join();
        }
    }

    /// 每轮事件处理完、即将休眠前：穿越浮层到期就请求一帧，并把下一帧时间并入唤醒时间。
    /// 放在这里而不是 new_events：trigger/draw 都发生在 new_events 之后，且 Windows 上
    /// 事件循环常因其他消息醒来（WaitCancelled），这里每轮都会检查。
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = std::time::Instant::now();
        if let Some(command) = self.pending_guide.take() {
            self.apply_guide(event_loop, command);
        }
        if let Some(guide) = self.align_guide.as_mut() {
            guide.tick(now);
            if guide.needs_draw() {
                guide.draw(self.current_overlay != Some(OverlayKind::Guide));
                self.current_overlay = Some(OverlayKind::Guide);
            }
        }
        #[cfg(not(target_os = "windows"))]
        let mut wakes = Vec::new();
        #[cfg(not(target_os = "windows"))]
        wakes.extend(self.align_guide.as_ref().and_then(|g| g.next_wake()));
        if let Some(badge) = self.drag_badge.as_mut() {
            badge.tick(now);
            #[cfg(not(target_os = "windows"))]
            wakes.extend(badge.next_wake());
        }
        #[cfg(target_os = "macos")]
        if let Some(catcher) = self.drop_catcher.as_mut() {
            catcher.tick(now);
            wakes.extend(catcher.next_wake());
        }
        if let Some(overlay) = self.crossing_overlay.as_mut() {
            if overlay.frame_due(now) {
                // Windows 消息繁忙时 WM_PAINT 可能迟迟不到。到期直接绘制一帧，
                // 不在重绘队列中等待，也不改变主窗口的休眠策略。
                #[cfg(target_os = "windows")]
                {
                    overlay.draw(self.current_overlay != Some(OverlayKind::Crossing));
                    self.current_overlay = Some(OverlayKind::Crossing);
                }
                #[cfg(not(target_os = "windows"))]
                overlay.request_frame();
            }
            #[cfg(not(target_os = "windows"))]
            wakes.extend(overlay.next_wake());
        }
        let (capsule_mode, capsule_hover, same_edge) = self
            .config
            .lock()
            .map(|c| {
                let same = self.handle.is_running()
                    && matches!(
                        (c.capsule_edge, c.side.as_str()),
                        (config::CapsuleEdge::Top, "top") | (config::CapsuleEdge::Bottom, "bottom")
                    );
                (c.capsule_mode, c.capsule_hover_expand, same)
            })
            .unwrap_or((config::CapsuleMode::AlwaysVisible, true, false));
        if let Some(capsule) = self.status_capsule.as_mut() {
            capsule.tick(now, capsule_mode, capsule_hover, same_edge);
            #[cfg(not(target_os = "windows"))]
            wakes.extend(capsule.next_wake());
        }
        // Windows 直接取各浮层最早期限，避免每轮消息处理都分配 Vec。
        #[cfg(target_os = "windows")]
        let wake = [
            self.align_guide.as_ref().and_then(|g| g.next_wake()),
            self.drag_badge.as_ref().and_then(|b| b.next_wake()),
            self.crossing_overlay.as_ref().and_then(|o| o.next_wake()),
            self.status_capsule.as_ref().and_then(|c| c.next_wake()),
        ]
        .into_iter()
        .flatten()
        .min();
        #[cfg(not(target_os = "windows"))]
        let wake = wakes.into_iter().min();
        if let Some(wake) = wake {
            let cf = match event_loop.control_flow() {
                ControlFlow::Poll => ControlFlow::Poll,
                ControlFlow::Wait => ControlFlow::WaitUntil(wake),
                ControlFlow::WaitUntil(at) => ControlFlow::WaitUntil(at.min(wake)),
            };
            event_loop.set_control_flow(cf);
        }
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        let hidden = !self.window_visible || self.window_occluded;
        let now = std::time::Instant::now();
        let main_due = self.main_wake_at.is_none_or(|at| now >= at);
        // 只是穿越浮层的定时器到期：主窗口保持原排期，不重绘也不推迟。
        if matches!(cause, StartCause::ResumeTimeReached { .. }) && !main_due {
            if let Some(at) = self.main_wake_at {
                event_loop.set_control_flow(ControlFlow::WaitUntil(at));
            }
            return;
        }
        if let StartCause::ResumeTimeReached { .. } = cause {
            if hidden {
                // 隐藏态不请求系统重绘，只做轻量同步（redraw 内部会提前返回）。
                self.redraw();
            } else if let Some(w) = &self.gl_window {
                w.window().request_redraw();
            }
        }
        // 控制流：隐藏时低频唤醒做托盘同步；显示时按 egui 请求的延迟重绘。
        let cf = if hidden {
            std::time::Instant::now()
                .checked_add(HIDDEN_HOUSEKEEPING_INTERVAL)
                .map_or(ControlFlow::Wait, ControlFlow::WaitUntil)
        } else if self.repaint_after.is_zero() {
            ControlFlow::Poll
        } else if let Some(t) = std::time::Instant::now().checked_add(self.repaint_after) {
            ControlFlow::WaitUntil(t)
        } else {
            ControlFlow::Wait
        };
        self.main_wake_at = match cf {
            ControlFlow::WaitUntil(at) => Some(at),
            ControlFlow::Poll => Some(now),
            ControlFlow::Wait => None,
        };
        event_loop.set_control_flow(cf);
    }
}

/// 窗口隐藏时的低频同步间隔：只更新托盘菜单与后台操作结果，不渲染界面。
const HIDDEN_HOUSEKEEPING_INTERVAL: Duration = Duration::from_secs(2);

/// 字节数 → 人类可读（B/KB/MB/GB）。
fn human_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < KB * KB {
        format!("{:.1} KB", b / KB)
    } else if b < KB * KB * KB {
        format!("{:.1} MB", b / (KB * KB))
    } else {
        format!("{:.2} GB", b / (KB * KB * KB))
    }
}

/// 秒 → 可读时长（T-809）："45秒"、"3分12秒"、"1时08分"。
fn human_secs(s: u64) -> String {
    if s < 60 {
        format!("{s}秒")
    } else if s < 3600 {
        format!("{}分{:02}秒", s / 60, s % 60)
    } else {
        format!("{}时{:02}分", s / 3600, (s % 3600) / 60)
    }
}

/// 本地自测控制通道（仅 debug）：读 `MS_UI_CONTROL` 指向的文件，把内容当菜单动作触发。
#[cfg(debug_assertions)]
fn spawn_control_listener(proxy: EventLoopProxy<UserEvent>) {
    let Some(path) = std::env::var_os("MS_UI_CONTROL") else {
        return;
    };
    let path = PathBuf::from(path);
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(100));
            if let Ok(s) = std::fs::read_to_string(&path) {
                let cmd = s.trim().to_string();
                if !cmd.is_empty() {
                    let _ = std::fs::write(&path, "");
                    if proxy.send_event(UserEvent::Menu(cmd)).is_err() {
                        return;
                    }
                }
            }
        }
    });
}

/// 运行 UI（托盘 + 设置窗口）。返回是否正常结束。
pub fn run(
    args: Args,
    activation: Option<std::sync::mpsc::Receiver<()>>,
    instance_accepting: Option<Arc<AtomicBool>>,
) -> bool {
    let first_run =
        ui_preview_enabled() || config::config_path().map(|p| !p.exists()).unwrap_or(true);
    let event_loop = match EventLoop::<UserEvent>::with_user_event().build() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("创建事件循环失败: {e}");
            return false;
        }
    };
    let proxy = event_loop.create_proxy();

    #[cfg(target_os = "windows")]
    if !ui_preview_enabled() {
        check_windows_autostart(args.tray);
        let _ = refresh_taskbar_theme();
        tracing::info!(target: "mouseshare::ui", light_taskbar = LIGHT_TASKBAR.load(Ordering::Relaxed), "托盘图标配色");
    }

    #[cfg(target_os = "macos")]
    if !ui_preview_enabled() {
        let reopen_proxy = proxy.clone();
        if let Err(error) = ms_platform_macos::gui_reopen::install_reopen_handler(move || {
            let _ = reopen_proxy.send_event(UserEvent::ActivateWindow);
        }) {
            tracing::warn!(target: "mouseshare::ui", %error, "未能安装Dock重开处理");
        }
    }

    if let Some(activation) = activation {
        let activation_proxy = proxy.clone();
        std::thread::spawn(move || {
            while activation.recv().is_ok() {
                if activation_proxy
                    .send_event(UserEvent::ActivateWindow)
                    .is_err()
                {
                    break;
                }
            }
        });
    }

    // 网卡查询在后台进行；通过事件唤醒静止或隐藏的窗口，不在GUI线程运行系统命令。
    let local_addresses = views::spawn_local_ip_monitor();
    let address_proxy = proxy.clone();
    std::thread::spawn(move || {
        for addresses in local_addresses {
            if address_proxy
                .send_event(UserEvent::LocalAddressesChanged(addresses))
                .is_err()
            {
                break;
            }
        }
    });

    // 托盘菜单事件 → proxy（不在回调里碰 MenuItem，muda MenuItem 非 Send+Sync）
    let p_menu = proxy.clone();
    MenuEvent::set_event_handler(Some(move |ev: MenuEvent| {
        let _ = p_menu.send_event(UserEvent::Menu(ev.id.as_ref().to_string()));
    }));
    // 左键托盘图标（松开时）→ 快捷面板（F-1068）。
    let p_tray = std::sync::Mutex::new(proxy.clone());
    TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            rect,
            ..
        } = ev
            && let Ok(proxy) = p_tray.lock()
        {
            let icon = egui::Rect::from_min_size(
                egui::pos2(rect.position.x as f32, rect.position.y as f32),
                egui::vec2(rect.size.width as f32, rect.size.height as f32),
            );
            let _ = proxy.send_event(UserEvent::TrayClick(icon));
        }
    }));

    #[cfg(debug_assertions)]
    if !ui_preview_enabled() {
        spawn_control_listener(proxy.clone());
    }
    let mut app = App::new(args, first_run, proxy.clone());
    app.instance_accepting = instance_accepting;
    {
        // 守护线程在光标穿越时回调；EventLoopProxy 经互斥锁共享给回调。
        let crossing_proxy = std::sync::Mutex::new(proxy.clone());
        app.handle
            .status
            .set_crossing_listener(Some(Box::new(move |x, y| {
                if let Ok(proxy) = crossing_proxy.lock() {
                    let _ = proxy.send_event(UserEvent::Crossing(x, y));
                }
            })));
        #[cfg(target_os = "macos")]
        {
            let catch_proxy = std::sync::Mutex::new(proxy.clone());
            ms_platform_macos::drag::set_drop_catcher(Some(Box::new(move || {
                catch_proxy
                    .lock()
                    .map(|proxy| proxy.send_event(UserEvent::CatchDrop).is_ok())
                    .unwrap_or(false)
            })));
        }
        let guide_proxy = std::sync::Mutex::new(proxy.clone());
        app.handle
            .status
            .set_align_guide_listener(Some(Box::new(move |guide| {
                if let Ok(proxy) = guide_proxy.lock() {
                    let _ = proxy.send_event(UserEvent::AlignGuide(guide));
                }
            })));
        let badge_proxy = std::sync::Mutex::new(proxy.clone());
        app.handle
            .status
            .set_drag_badge_listener(Some(Box::new(move |files| {
                if let Ok(proxy) = badge_proxy.lock() {
                    let _ = proxy.send_event(UserEvent::DragBadge(files));
                }
            })));
        let capsule_proxy = std::sync::Mutex::new(proxy.clone());
        app.handle
            .status
            .set_capsule_listener(Some(Box::new(move || {
                if let Ok(proxy) = capsule_proxy.lock() {
                    let _ = proxy.send_event(UserEvent::ToggleCapsule);
                }
            })));
        let tension_proxy = std::sync::Mutex::new(proxy.clone());
        app.handle
            .status
            .set_tension_listener(Some(Box::new(move |x, y, t| {
                if let Ok(proxy) = tension_proxy.lock() {
                    let _ = proxy.send_event(UserEvent::EdgeTension(x, y, t));
                }
            })));
        let clip_proxy = std::sync::Mutex::new(proxy.clone());
        cliphist::set_listener(Some(Box::new(move |notice| {
            if let Ok(proxy) = clip_proxy.lock() {
                let _ = proxy.send_event(UserEvent::ClipSynced(notice));
            }
        })));
    }
    // 演示用：FESILENT_DEMO_DRAG_BADGE=文件数 启动后在光标旁显示拖放图标（单机检查效果）。
    if let Some(files) = std::env::var("FESILENT_DEMO_DRAG_BADGE")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
    {
        let _ = proxy.send_event(UserEvent::DragBadge(crate::status::DragBadgeState::Carry(
            files,
        )));
        // 2.5 秒后演示落地动画。
        let landing = proxy.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(2500));
            let _ =
                landing.send_event(UserEvent::DragBadge(crate::status::DragBadgeState::Landing));
        });
    }
    // 演示用：FESILENT_DEMO_ALIGN_GUIDE="x,y" 在该点（贴右边）显示对齐参考线 3 秒（单机检查浮层）。
    if let Some((x, y)) = std::env::var("FESILENT_DEMO_ALIGN_GUIDE")
        .ok()
        .and_then(|v| {
            let mut it = v.split(',').filter_map(|x| x.trim().parse::<f64>().ok());
            Some((it.next()?, it.next()?))
        })
    {
        let w = (x * 2.0).max(1.0);
        app.handle.status.set_physical_layout(Some((
            ms_core::physical::LayoutSnapshot {
                own: Vec::new(),
                peer: Vec::new(),
                own_rect: ms_platform::Rect {
                    x: 0.0,
                    y: 0.0,
                    w,
                    h: y * 2.0,
                },
                peer_rect: ms_platform::Rect {
                    x: 0.0,
                    y: 0.0,
                    w,
                    h: y * 2.0,
                },
                side: ms_proto::Edge::Right,
            },
            true,
        )));
        let _ = proxy.send_event(UserEvent::AlignGuide(ms_proto::AlignGuide {
            edge: ms_proto::Edge::Right,
            ratio: 0.5,
            on: true,
        }));
    }
    // 演示用：FESILENT_DEMO_CROSSING="x,y" 每 2.5 秒在该点播放一次穿越提示（单机检查效果）。
    if let Some((x, y)) = std::env::var("FESILENT_DEMO_CROSSING").ok().and_then(|v| {
        let mut it = v.split(',').filter_map(|x| x.trim().parse::<f64>().ok());
        Some((it.next()?, it.next()?))
    }) {
        let demo_proxy = proxy.clone();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(2500));
                if demo_proxy.send_event(UserEvent::Crossing(x, y)).is_err() {
                    return;
                }
            }
        });
    }
    if !app.ui_preview {
        spawn_transfer_watcher(proxy, Arc::clone(&app.handle.status));
    }
    event_loop.run_app(&mut app).is_ok()
}

/// 后台轮询传输中心：有大文件待确认时请求弹出设置窗口（隐藏态也能弹），
/// 并在有进行中传输时驱动窗口重绘以刷新进度。
fn spawn_transfer_watcher(proxy: EventLoopProxy<UserEvent>, status: Arc<ConnStatus>) {
    std::thread::spawn(move || {
        let mut pairing_shown = None;
        let mut activity_shown = TrayActivity::Idle;
        let mut locked_shown = status.local_locked();
        let mut last_history_count = crate::transfers::center().history().len();
        #[cfg(target_os = "windows")]
        let mut tick: u32 = 0;
        loop {
            std::thread::sleep(Duration::from_millis(200));
            let activity = TrayActivity::from_status(status.connected(), status.control_state());
            // 每 2 秒看一次任务栏深浅色；用户切换主题后图标随之换色。
            #[cfg(target_os = "windows")]
            let theme_changed = {
                tick = tick.wrapping_add(1);
                tick.is_multiple_of(10) && refresh_taskbar_theme()
            };
            #[cfg(not(target_os = "windows"))]
            let theme_changed = false;
            if activity != activity_shown || theme_changed {
                if proxy.send_event(UserEvent::TrayActivity(activity)).is_err() {
                    return;
                }
                activity_shown = activity;
            }
            let locked_now = status.local_locked();
            if locked_now != locked_shown {
                locked_shown = locked_now;
                let auto_why = status.auto_lock_reason();
                let (badge, title, detail, accent_kind) = if locked_now {
                    if let Some(reason) = auto_why {
                        ("自动锁定", "已自动锁在本机", reason, 2)
                    } else {
                        (
                            "锁定",
                            "已锁在本机",
                            "暂时锁定，鼠标不会穿越到对端".into(),
                            2,
                        )
                    }
                } else {
                    ("已解锁", "已解除锁定", "恢复边缘穿越与跨屏互控".into(), 1)
                };
                if proxy
                    .send_event(UserEvent::CapsuleNotice {
                        badge: badge.into(),
                        title: title.into(),
                        detail,
                        accent_kind,
                    })
                    .is_err()
                {
                    return;
                }
            }
            let center = crate::transfers::center();
            let hist = center.history();
            if hist.len() != last_history_count {
                if hist.len() > last_history_count
                    && let Some(newest) = hist.first()
                {
                    let (badge, title, accent_kind) = match newest.outcome {
                        Phase::Done => (
                            if newest.dir == Dir::Recv {
                                "已接收"
                            } else {
                                "已发送"
                            },
                            "文件传输完成",
                            1,
                        ),
                        Phase::Failed => ("传输失败", "文件传输失败", 3),
                        _ => ("已取消", "传输已取消", 2),
                    };
                    if proxy
                        .send_event(UserEvent::CapsuleNotice {
                            badge: badge.into(),
                            title: title.into(),
                            detail: format!("{} · {}", newest.name, human_size(newest.bytes)),
                            accent_kind,
                        })
                        .is_err()
                    {
                        return;
                    }
                }
                last_history_count = hist.len();
            }
            let pairing_pending = status.pending_pairing();
            if pairing_pending.is_some()
                && pairing_pending != pairing_shown
                && proxy.send_event(UserEvent::PairingRequested).is_err()
            {
                return;
            }
            pairing_shown = pairing_pending;
            if center.take_show_request() && proxy.send_event(UserEvent::ShowWindow).is_err() {
                return;
            }
            if center.has_active()
                && proxy
                    .send_event(UserEvent::Repaint(Duration::ZERO))
                    .is_err()
            {
                return;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(clippy::unwrap_used)]
    fn 托盘状态_跨机使用时亮点_其余不变() {
        use ms_core::control::ControlState;
        assert_eq!(
            TrayActivity::from_status(false, ControlState::Remote),
            TrayActivity::Idle
        );
        assert_eq!(
            TrayActivity::from_status(true, ControlState::Controlled),
            TrayActivity::Controlled
        );
        assert!(TrayActivity::Controlling.shows_dot() && TrayActivity::Controlled.shows_dot());
        assert!(!TrayActivity::Connected.shows_dot() && !TrayActivity::Idle.shows_dot());

        let (plain, width, height) = load_icon_rgba(include_bytes!("../icons/tray.png")).unwrap();
        let mut inked = plain.clone();
        tint_shape(&mut inked, TRAY_INK_ON_LIGHT);
        for (a, b) in plain
            .as_chunks::<4>()
            .0
            .iter()
            .zip(inked.as_chunks::<4>().0)
        {
            assert_eq!(a[3], b[3], "换色不改透明度");
            assert_eq!(b[..3], TRAY_INK_ON_LIGHT, "图形换成深色");
        }
        let mut dotted = plain.clone();
        draw_activity_dot(&mut dotted, width, height);
        assert_eq!(dotted.len(), plain.len());
        let alpha = |rgba: &[u8], x: u32, y: u32| rgba[((y * width + x) * 4 + 3) as usize];
        let (cx, cy) = (width - 1 - width * 13 / 100, height - 1 - height * 13 / 100);
        assert_eq!(alpha(&dotted, cx, cy), 255, "右下角圆点不透明");
        assert_eq!(
            alpha(&dotted, 1, 1),
            alpha(&plain, 1, 1),
            "其余区域保持原图"
        );
    }

    #[test]
    fn 预览必须显式选择且启停和解除配对不创建真实后台线程() {
        assert_eq!(preview_platform(Some("windows")), Some(false));
        assert_eq!(preview_platform(Some("mac")), Some(true));
        assert_eq!(preview_platform(Some("false")), None);
        assert_eq!(preview_platform(None), None);

        let mut handle = DaemonHandle::new(Arc::new(Mutex::new(Config::default())), None);
        handle.ui_preview = true;
        handle.start();
        assert!(handle.is_running());
        assert!(!handle.status.connected());
        assert!(
            handle.thread.is_none(),
            "隔离预览不能创建会执行捕获和联网的守护线程"
        );
        handle.stop();
        assert!(!handle.is_running());
        assert_eq!(handle.status.phase(), ConnectionPhase::Idle);
        handle.forget_devices();
        assert!(handle.thread.is_none(), "预览解除配对不能启动文件清理线程");
        assert!(
            handle
                .take_operation_result()
                .is_some_and(|result| result.is_ok())
        );
    }
}
