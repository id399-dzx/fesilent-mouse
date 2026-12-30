//! Fesilent Mouse 主程序：组装各层 + 托盘（DEVELOPMENT.md §2.2）。
//!
//! Windows 发布构建用 GUI 子系统：双击/启动**不弹控制台黑窗**，纯托盘运行、托盘退出。
//! 调试构建保留控制台，便于看 println/日志。

// Windows release：GUI 子系统，不弹控制台窗口（纯托盘）。
#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod auto_lock;
mod battery;
mod brightness;
mod cli;
mod cliphist;
mod config;
mod daemon;
mod device_model;
mod devices;
mod diag;
mod display_settings;
mod drag;
mod input_activity;
mod input_metrics;
mod input_transport;
mod layout_profiles;
mod logging;
mod nearby;
#[cfg(any(target_os = "windows", test))]
mod phone_helper;
mod phone_models;
mod phone_screen;
mod record;
mod screen_settle;
mod selftest;
mod session_safety;
mod share;
mod shelf;
mod single_instance;
mod status;
mod ui;
mod updater;

use std::process::ExitCode;

/// 正在传的和最近传过的文件：后台写，界面读。
pub static TRANSFERS: share::Transfers = share::Transfers::new();

fn main() -> ExitCode {
    // Windows：进程一启动就声明 Per-Monitor DPI 感知，统一坐标系为物理像素，
    // 消除低级钩子 pt(物理) 与 GetSystemMetrics/SetCursorPos(逻辑) 混用导致的
    // 边缘误判与 grab 漂移。必须在任何坐标/窗口 API 之前（即 main 最早）。
    #[cfg(target_os = "windows")]
    {
        // 手机屏组件要往标准输出写状态，得赶在重定向之前。
        ms_platform_windows::set_process_dpi_aware();
        let given: Vec<String> = std::env::args().skip(1).collect();
        match given.first().map(String::as_str) {
            Some(phone_screen::HELPER) => return phone_helper::run(&given[1..]),
            Some(phone_screen::DRIVER) => {
                return phone_helper::change_driver(given.get(1).map_or("", String::as_str));
            }
            _ => {}
        }
        // GUI 子系统下无有效 stdout/stderr：先把标准流重定向到 NUL，避免 println! panic。
        // 调试构建有真实控制台，保留输出不重定向。
        // 离线预览保留重定向的 stderr，便于在发布构建中核对动画帧统计。
        if !cfg!(debug_assertions) && !ui::ui_preview_enabled() {
            ms_platform_windows::redirect_std_to_null();
        }
    }

    let args = match cli::parse(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            eprintln!(
                "用法: fesilent-mouse [--no-tray] [--loopback] [--port <u16>] \
                 [--log-dir <dir>] [--record <file>|--replay <file>] [--trust-first-peer]"
            );
            return ExitCode::from(2);
        }
    };

    // 隔离预览先于所有副作用入口：不初始化文件日志，也不能意外进入自检、录制或 daemon。
    if ui::ui_preview_enabled() {
        // 预览只把日志打到标准错误，不写日志文件，便于单机查看渲染帧统计等诊断信息。
        let _ = tracing_subscriber::fmt()
            .with_env_filter(logging::filter())
            .with_writer(std::io::stderr)
            .with_ansi(false)
            .try_init();
        return if ui::run(args, None, None) {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }

    // 自检模式：不需要日志/平台装配，直接跑并按结果设退出码
    if args.selftest {
        return if selftest::run() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }

    // 手机屏组件的自检：同样不碰日志与平台装配。要用 `open` 启动 App 包来跑，
    // 直接在终端里运行时，系统查的是终端的权限（用法见 helpers/phone-screen/README.md）。
    #[cfg(target_os = "macos")]
    if args.phone_screen_check || args.phone_screen_preview {
        let passed = phone_screen::Spec::current(args.log_dir.clone()).is_some_and(|spec| {
            if args.phone_screen_preview {
                phone_screen::run_preview(&spec, std::time::Duration::from_secs(10))
            } else {
                phone_screen::run_check(&spec)
            }
        });
        return if passed {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }

    // GUI 单实例必须先于日志、配置和输入后台。守卫保留到整个 GUI 调用返回，
    // 重复启动只通知原窗口，不产生第二份托盘、日志写入器或 QUIC/输入会话。
    let mut instance_guard = if single_instance::protects_gui(&args) {
        match single_instance::acquire_or_activate() {
            Ok(single_instance::Launch::Primary(guard)) => Some(guard),
            Ok(single_instance::Launch::Activated) => return ExitCode::SUCCESS,
            Err(error) => {
                #[cfg(target_os = "windows")]
                ms_platform_windows::window::show_startup_error(&format!(
                    "无法打开 Fesilent Mouse：{error}"
                ));
                eprintln!("无法启动工作空间：{error}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        None
    };
    let instance_accepting = instance_guard
        .as_ref()
        .map(single_instance::InstanceGuard::activation_accepting);
    let activation_receiver = instance_guard
        .as_mut()
        .and_then(single_instance::InstanceGuard::take_activation_receiver);

    let log_dir = args
        .log_dir
        .clone()
        .or_else(logging::default_log_dir)
        .unwrap_or_else(|| "./logs".into());
    let _log_guard = match logging::init(&log_dir) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("日志初始化失败（目录 {}）: {e}", log_dir.display());
            return ExitCode::FAILURE;
        }
    };

    tracing::info!(
        target: "mouseshare::app",
        version = env!("CARGO_PKG_VERSION"),
        proto_ver = ms_proto::PROTO_VER,
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH,
        ?args,
        "Fesilent Mouse 启动"
    );

    // 录制/回放模式（T-110，开发工具；触发 H-1/H-5 实测）
    if let Some(path) = args.record.clone() {
        return match record::run_record(&path) {
            Ok(_) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("录制失败：{e}");
                ExitCode::FAILURE
            }
        };
    }
    if let Some(path) = args.replay.clone() {
        return match record::run_replay(&path) {
            Ok(_) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("回放失败：{e}");
                ExitCode::FAILURE
            }
        };
    }

    // headless/回环必须真正不进入GUI，不能仅绕过实例锁后再创建额外窗口。
    if !single_instance::protects_gui(&args) {
        return if daemon::run(&args) {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }

    // 普通双击和显式 --tray 共用同一GUI分支，保证实例判定与实际执行一致。
    if ui::run(args, activation_receiver, instance_accepting) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
