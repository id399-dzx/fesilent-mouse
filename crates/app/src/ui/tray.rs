//! 系统托盘、图标渲染、开机自启与平台外设后端工厂（从 `ui.rs` 拆出）。

use std::sync::atomic::{AtomicBool, Ordering};

use tray_icon::menu::{Menu, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

/// 主窗口与托盘共用 RGBA 解码，展开调色板和透明色，兼容不同 PNG 导出格式。
pub(super) fn load_icon_rgba(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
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
pub(super) fn load_window_icon() -> Option<winit::window::Icon> {
    let (rgba, width, height) = load_icon_rgba(include_bytes!("../../icons/icon.png"))?;
    winit::window::Icon::from_rgba(rgba, width, height).ok()
}

pub(super) fn load_tray_icon() -> Option<Icon> {
    tray_icon_for(TrayActivity::Idle)
}

/// 菜单栏/托盘图标所表达的连接与控制状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TrayActivity {
    Idle,
    Connected,
    Controlling,
    Controlled,
}

impl TrayActivity {
    pub(super) fn from_status(connected: bool, state: ms_core::control::ControlState) -> Self {
        use ms_core::control::ControlState;
        match (connected, state) {
            (false, _) => Self::Idle,
            (true, ControlState::Remote) => Self::Controlling,
            (true, ControlState::Controlled) => Self::Controlled,
            (true, ControlState::Local) => Self::Connected,
        }
    }

    pub(super) fn tooltip(self) -> &'static str {
        match self {
            Self::Idle => "Fesilent Mouse · 未连接",
            Self::Connected => "Fesilent Mouse · 已连接，键鼠在本机",
            Self::Controlling => "Fesilent Mouse · 正在控制另一台电脑",
            Self::Controlled => "Fesilent Mouse · 正被另一台电脑控制",
        }
    }

    /// 键鼠正在跨机使用时图标右下角亮一个小圆点，一眼可见当前输入落在哪台电脑。
    pub(super) fn shows_dot(self) -> bool {
        matches!(self, Self::Controlling | Self::Controlled)
    }
}

/// Windows 任务栏为浅色（F-1066）：白色托盘图形在浅色底上看不清，改画深色。
/// mac 菜单栏用模板图标由系统反色，不受影响。
pub(super) static LIGHT_TASKBAR: AtomicBool = AtomicBool::new(false);
/// 浅色任务栏上的图形颜色（接近 Windows 浅色模式图标的墨色）。
pub(super) const TRAY_INK_ON_LIGHT: [u8; 3] = [28, 28, 30];

/// 只换图形颜色、保留透明度（原图为白色图形 + 透明背景）。
pub(super) fn tint_shape(rgba: &mut [u8], rgb: [u8; 3]) {
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel[..3].copy_from_slice(&rgb);
    }
}

/// Windows：读一次任务栏深浅色，变化时返回 true（托盘图标需重画）。
#[cfg(target_os = "windows")]
pub(super) fn refresh_taskbar_theme() -> bool {
    let light = ms_platform_windows::system_info::taskbar_is_light();
    let changed = LIGHT_TASKBAR.swap(light, Ordering::Relaxed) != light;
    if changed {
        tracing::info!(target: "mouseshare::ui", light_taskbar = light, "托盘图标按任务栏深浅色切换");
    }
    changed
}

pub(super) fn tray_icon_for(activity: TrayActivity) -> Option<Icon> {
    let (mut rgba, width, height) = load_icon_rgba(include_bytes!("../../icons/tray.png"))?;
    if LIGHT_TASKBAR.load(Ordering::Relaxed) {
        tint_shape(&mut rgba, TRAY_INK_ON_LIGHT);
    }
    if activity.shows_dot() {
        draw_activity_dot(&mut rgba, width, height);
    }
    Icon::from_rgba(rgba, width, height).ok()
}

/// 在图标右下角画实心圆点，外圈留透明间隙与原图形分开（mac 模板图标只用 alpha）。
pub(super) fn draw_activity_dot(rgba: &mut [u8], width: u32, height: u32) {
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
pub(super) fn build_tray_menu(running: bool) -> Menu {
    let toggle_label = if running {
        "暂停连接"
    } else {
        "连接设备"
    };
    let toggle = MenuItem::with_id("toggle", toggle_label, true, None);
    let settings = MenuItem::with_id("settings", "打开工作空间…", true, None);
    let quit = MenuItem::with_id("quit", "退出 Fesilent Mouse", true, None);
    let menu = Menu::new();
    let _ = menu.append_items(&[&toggle, &settings, &PredefinedMenuItem::separator(), &quit]);
    menu
}

/// 托盘菜单（初始「启用互控」；切换时整体重建，见 set_toggle_text）。
pub(super) fn build_tray() -> Option<TrayIcon> {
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

pub(super) fn platform_batteries() -> Option<Box<dyn ms_platform::battery::Batteries>> {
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

pub(super) fn platform_display_modes() -> Option<Box<dyn ms_platform::display_modes::DisplayModes>>
{
    use ms_platform::Platform as _;
    #[cfg(target_os = "macos")]
    {
        ms_platform_macos::MacPlatform::new().display_modes()
    }
    #[cfg(target_os = "windows")]
    {
        ms_platform_windows::WinPlatform::new().display_modes()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

pub(super) fn platform_brightness() -> Option<Box<dyn ms_platform::brightness::Brightness>> {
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

pub(super) fn platform_autostart() -> Option<Box<dyn ms_platform::Autostart>> {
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
pub(super) fn check_windows_autostart(launched_at_login: bool) {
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

pub(super) fn autostart_enabled() -> bool {
    platform_autostart()
        .and_then(|mut a| a.is_enabled().ok())
        .unwrap_or(false)
}
