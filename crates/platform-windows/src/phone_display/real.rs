//! 在真 Windows 上装一遍驱动。平时跳过：要管理员权限，会改这台机器的显示设置，还得先信任驱动的发布者
//! （不然 Windows 弹窗问人）。CI 的「Test the phone display driver」这一步专门跑它，用的是一次性的虚拟机。

use std::error::Error;
use std::process::Command;

use windows::Win32::Graphics::Gdi::{
    DEVMODEW, DISPLAY_DEVICEW, ENUM_DISPLAY_SETTINGS_FLAGS, ENUM_DISPLAY_SETTINGS_MODE,
    EnumDisplayDevicesW, EnumDisplaySettingsExW,
};
use windows::core::PCWSTR;

use super::desktop::monitors;
use super::*;

type TestResult = Result<(), Box<dyn Error>>;

fn text(wide: &[u16]) -> String {
    let end = wide.iter().position(|c| *c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..end])
}

fn devices(adapter: Option<&DISPLAY_DEVICEW>) -> Vec<DISPLAY_DEVICEW> {
    let name = adapter.map_or(PCWSTR::null(), |a| PCWSTR(a.DeviceName.as_ptr()));
    (0..)
        .map_while(|index| {
            let mut found = DISPLAY_DEVICEW {
                cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            // SAFETY: found 的 cb 已填；name 为空或指向仍然有效的适配器名。
            let ok = unsafe { EnumDisplayDevicesW(name, index, &mut found, 0) };
            ok.as_bool().then_some(found)
        })
        .collect()
}

/// 把 Windows 此刻认得的显示器都打印出来：和预想的不一样时，靠它知道实际是什么样。
fn show(when: &str) {
    println!(
        "== {when}：状态 {:?}，手机屏 {:?}",
        state(),
        screen().map(|s| s.area)
    );
    for adapter in devices(None) {
        println!(
            "{} | {} | {} | {:#x}",
            text(&adapter.DeviceName),
            text(&adapter.DeviceString),
            text(&adapter.DeviceID),
            adapter.StateFlags.0
        );
        for monitor in devices(Some(&adapter)) {
            println!(
                "    {} | {} | {:#x}",
                text(&monitor.DeviceString),
                text(&monitor.DeviceID),
                monitor.StateFlags.0
            );
        }
    }
    println!("桌面：{:?}", areas());
}

fn areas() -> Vec<Area> {
    monitors().into_iter().map(|(area, _)| area).collect()
}

fn listed_modes(device: &[u16; 32]) -> Vec<(u32, u32)> {
    (0..)
        .map_while(|index| {
            let mut mode = DEVMODEW {
                dmSize: std::mem::size_of::<DEVMODEW>() as u16,
                ..Default::default()
            };
            // SAFETY: device 以 0 结尾；mode 的 dmSize 已填。
            let ok = unsafe {
                EnumDisplaySettingsExW(
                    PCWSTR(device.as_ptr()),
                    ENUM_DISPLAY_SETTINGS_MODE(index),
                    &mut mode,
                    ENUM_DISPLAY_SETTINGS_FLAGS(0),
                )
            };
            ok.as_bool()
                .then_some((mode.dmPelsWidth, mode.dmPelsHeight))
        })
        .collect()
}

#[test]
#[ignore = "要管理员权限，会装驱动、改显示设置；由 CI 单独跑"]
fn real_phone_display() -> TestResult {
    crate::set_process_dpi_aware();
    show("装之前");
    assert_eq!(state(), DriverState::Missing, "这台机器上不该有这个驱动");
    let before = areas();
    let desktop = bounds(&before).ok_or("这台机器没有桌面")?;

    let installed = install();
    println!("安装记录：\n{}", install_log().unwrap_or_default());
    show("装好以后");
    installed?;
    assert_eq!(state(), DriverState::Ready);

    // 用完一定卸掉，中间断言失败也照样看得到卸载行不行
    let used = std::panic::catch_unwind(|| use_screen(&before, desktop));
    show("用完以后");
    let again = install();
    let removed = uninstall();
    show("卸掉以后");
    match used {
        Ok(result) => result.map_err(|error| error.to_string())?,
        Err(panic) => std::panic::resume_unwind(panic),
    }
    again?;
    removed?;
    assert_eq!(state(), DriverState::Missing);
    assert_eq!(areas(), before, "卸掉以后桌面和原来一样");
    assert!(install_log().is_none(), "文件夹该删掉了");
    let packages = Command::new("pnputil").arg("/enum-drivers").output()?;
    let packages = String::from_utf8_lossy(&packages.stdout).to_lowercase();
    assert!(!packages.contains("mttvdd"), "驱动包还在");
    Ok(())
}

fn run(program: &str, arguments: &[&str]) -> String {
    match Command::new(program).args(arguments).output() {
        Ok(output) => String::from_utf8_lossy(&[output.stdout, output.stderr].concat()).into(),
        Err(error) => error.to_string(),
    }
}

/// 屏没报到时用：换几种设置各重启一次驱动，把 Windows 看到的和驱动自己的日志打印出来。
fn diagnose() -> Result<(), Box<dyn Error>> {
    let folder = super::driver::folder()?;
    let logs = folder.join("Logs");
    std::fs::create_dir_all(&logs)?;
    let grant = [
        folder.to_str().unwrap_or_default(),
        "/grant",
        "*S-1-1-0:(OI)(CI)F",
        "/T",
        "/Q",
    ];
    println!("{}", run("icacls", &grant));
    let ours = settings_xml()
        .replace("<logging>false</logging>", "<logging>true</logging>")
        .replace("<debuglogging>false", "<debuglogging>true");
    let (head, rest) = ours.split_once("<resolutions>").ok_or("设置里没有尺寸")?;
    let (_, tail) = rest.split_once("</resolutions>").ok_or("设置里没有尺寸")?;
    let small = "<resolution><width>1920</width><height>1080</height><refresh_rate>60</refresh_rate></resolution>";
    let few = format!("{head}<resolutions>{small}</resolutions>{tail}");
    let plain = |xml: &str| xml.replace("<CustomEdid>true", "<CustomEdid>false");
    for (what, xml) in [
        ("原样，开着日志", ours.clone()),
        ("不用我们的 EDID", plain(&ours)),
        ("只留一个尺寸", few.clone()),
        ("两样都不用", plain(&few)),
    ] {
        std::fs::write(folder.join("vdd_settings.xml"), xml)?;
        println!(
            "#### {what}\n{}",
            run("pnputil", &["/restart-device", "ROOT\\DISPLAY\\0000"])
        );
        std::thread::sleep(std::time::Duration::from_secs(6));
        show(what);
        println!(
            "报到了：{:?}",
            screen().map(|s| super::desktop::arrived(&s))
        );
        println!(
            "{}",
            run("pnputil", &["/enum-devices", "/class", "Monitor"])
        );
        for file in std::fs::read_dir(&logs)? {
            let path = file?.path();
            let text = String::from_utf8_lossy(&std::fs::read(&path)?).into_owned();
            let told = |line: &&str| !line.contains("Added:") && !line.contains("target mode");
            let lines: Vec<&str> = text.lines().filter(told).collect();
            println!(
                "驱动日志 {} 行，前 60 行：\n{}",
                lines.len(),
                lines[..lines.len().min(60)].join("\n")
            );
            std::fs::remove_file(path)?;
        }
    }
    Ok(())
}

fn use_screen(before: &[Area], desktop: Area) -> Result<(), String> {
    let say = |error: ms_platform::PlatformError| error.to_string();
    std::thread::sleep(std::time::Duration::from_secs(5));
    if !screen().is_some_and(|s| super::desktop::arrived(&s)) {
        diagnose().map_err(|error| error.to_string())?;
    }
    detach().map_err(say)?;
    assert_eq!(
        screen().map(|s| s.area),
        Some(None),
        "断开以后驱动还在，屏不在"
    );
    assert_eq!(areas(), before);

    for (size, right) in [
        ((1080, 1900), true),
        ((1320, 2324), true),
        ((2160, 2160), false),
        ((1080, 1900), false),
    ] {
        let started = std::time::Instant::now();
        let area = attach(size, right).map_err(say)?;
        println!("接上 {size:?}：{area:?}，用了 {:?}", started.elapsed());
        show("接上以后");
        for percent in [150, 200, 250] {
            println!("缩放想要 {percent}%，得到 {:?}", set_scale(percent));
        }
        assert_eq!(
            (area.right - area.left, area.bottom - area.top),
            (size.0 as i32, size.1 as i32)
        );
        let now = areas();
        assert_eq!(now.len(), before.len() + 1);
        assert!(
            before.iter().all(|area| now.contains(area)),
            "原来的屏不能动"
        );
        assert!(
            !before
                .iter()
                .any(|other| bounds(&[area, *other]) == Some(*other)),
            "不能叠着"
        );
        if right {
            assert!(area.right <= desktop.left, "另一台在右边时放左边");
        } else {
            assert!(area.left >= desktop.right);
        }
        let all = bounds(&now).ok_or("没有桌面")?;
        assert_ne!(all, desktop);
        assert_eq!(without_phone_screen(all), desktop, "穿屏用的范围不能变");
    }

    let device = screen().ok_or("手机屏不见了")?.device;
    let listed = listed_modes(&device);
    println!(
        "Windows 列出 {} 个尺寸，我们写了 {} 个",
        listed.len(),
        modes().len()
    );
    let missing: Vec<_> = modes()
        .into_iter()
        .filter(|m| !listed.contains(m))
        .collect();
    assert_eq!(missing, [], "这些尺寸 Windows 没认");
    let named = devices(None)
        .iter()
        .flat_map(|adapter| devices(Some(adapter)))
        .any(|monitor| text(&monitor.DeviceID).contains(MONITOR_ID));
    assert!(named, "没有带上我们的编号");

    let started = std::time::Instant::now();
    detach().map_err(say)?;
    println!("断开用了 {:?}", started.elapsed());
    assert_eq!(areas(), before);
    Ok(())
}
