//! 主设置窗口的 OpenGL 上下文与系统原生材质（macOS NSVisualEffectView / Windows 11 Mica）。
//!
//! 从 `ui.rs` 拆出，隔离 glutin 窗口/上下文创建与系统深浅色原生外观适配。

use std::num::NonZeroU32;

use glutin::config::GlConfig as _;
use glutin::context::NotCurrentGlContext as _;
use glutin::display::{GetGlDisplay as _, GlDisplay as _};
use glutin::prelude::GlSurface as _;
use winit::event_loop::ActiveEventLoop;
use winit::raw_window_handle::HasWindowHandle as _;
use winit::window::Window;

use crate::config;

use super::tray::load_window_icon;
use super::{capturing, quiet_corner, ui_preview_enabled};

pub(super) struct GlutinWindowContext {
    window: Window,
    gl_context: glutin::context::PossiblyCurrentContext,
    gl_display: glutin::display::Display,
    gl_surface: glutin::surface::Surface<glutin::surface::WindowSurface>,
    /// 窗口背后已铺系统原生材质：清屏为全透明。
    pub(super) native_material: bool,
}

/// 查询当前是否应使用深色液态玻璃主题（支持显式浅/深色与跟随系统）。
pub(super) fn effective_dark_mode(mode: config::ThemeMode) -> bool {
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
fn install_native_material(window: &Window, dark: bool) -> bool {
    #[cfg(target_os = "macos")]
    {
        let _ = dark;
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
            return ms_platform_windows::window::install_window_material(win32.hwnd.get(), dark);
        }
        false
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (window, dark);
        false
    }
}

pub(super) fn apply_main_window_dark_native(window: &Window, dark: bool) {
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
    pub(super) unsafe fn new(event_loop: &ActiveEventLoop, dark: bool) -> Result<Self, String> {
        let mut win_attrs = Window::default_attributes()
            .with_resizable(true)
            .with_inner_size(winit::dpi::LogicalSize::new(920.0, 700.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(640.0, 540.0))
            .with_title("Fesilent Mouse")
            .with_window_icon(load_window_icon())
            .with_visible(false);
        // macOS（NSVisualEffectView）与 Windows 11（Mica）：透明窗口 + 8-bit alpha GL 表面。
        // 预览截图模式在 Windows 下保持不透明，确保离屏抓帧背景稳定。
        let want_material =
            cfg!(target_os = "macos") || (cfg!(target_os = "windows") && !ui_preview_enabled());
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
        if capturing()
            && let Some(screen) = event_loop.primary_monitor()
        {
            let (pos, size) = (screen.position(), screen.size());
            let (x, y) = quiet_corner(
                (f64::from(pos.x), f64::from(pos.y)),
                (f64::from(size.width), f64::from(size.height)),
            );
            win_attrs = win_attrs.with_position(winit::dpi::PhysicalPosition::new(x, y));
        }

        // SAFETY: 同本函数约定。
        let created =
            unsafe { Self::new_with(event_loop, win_attrs, want_material, want_material, dark) }?;
        if capturing() {
            let _ = created.window.set_cursor_hittest(false);
        }
        Ok(created)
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
        dark: bool,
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
                if !transparent {
                    return first;
                }
                // Windows WGL 下 supports_transparency() 常返回 None，改认 8-bit alpha（同 F-1044）。
                let good = |c: &glutin::config::Config| {
                    c.supports_transparency() == Some(true)
                        || (cfg!(target_os = "windows") && c.alpha_size() >= 8)
                };
                if good(&first) {
                    first
                } else {
                    it.find(good).unwrap_or(first)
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

        let alpha_ready = gl_config.supports_transparency() == Some(true)
            || (cfg!(target_os = "windows") && gl_config.alpha_size() >= 8);
        let native_material =
            want_material && alpha_ready && install_native_material(&window, dark);
        if want_material {
            tracing::info!(
                target: "mouseshare::ui",
                native_material,
                alpha = gl_config.alpha_size(),
                "主窗口原生材质初始化"
            );
        }
        Ok(Self {
            window,
            gl_context,
            gl_display,
            gl_surface,
            native_material,
        })
    }

    pub(super) fn window(&self) -> &Window {
        &self.window
    }

    pub(super) fn resize(&self, size: winit::dpi::PhysicalSize<u32>) {
        self.gl_surface.resize(
            &self.gl_context,
            NonZeroU32::new(size.width).unwrap_or(NonZeroU32::MIN),
            NonZeroU32::new(size.height).unwrap_or(NonZeroU32::MIN),
        );
    }

    pub(super) fn swap_buffers(&self) {
        let _ = self.gl_surface.swap_buffers(&self.gl_context);
    }

    /// 穿越浮层有自己的 GL 上下文；主窗口每次绘制前切回自己的上下文。
    pub(super) fn make_current(&self) {
        use glutin::context::PossiblyCurrentGlContext as _;
        let _ = self.gl_context.make_current(&self.gl_surface);
    }

    pub(super) fn get_proc_address(&self, addr: &std::ffi::CStr) -> *const std::ffi::c_void {
        self.gl_display.get_proc_address(addr)
    }
}
