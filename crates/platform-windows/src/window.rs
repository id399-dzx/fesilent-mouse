//! 用户重复启动时，把前台激活权限交给已运行实例。

/// 用户刚启动的副实例可以将自己的前台权限转给同一用户的主实例。
/// 仅在校验本机实例记录后调用；失败时仍发送激活请求，由系统决定焦点。
pub fn allow_existing_instance_foreground(process_id: u32) -> bool {
    if process_id == 0 {
        return false;
    }
    // SAFETY: Win32只接收进程ID标量，不传指针、不持有句柄；失败返回错误。
    unsafe { windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(process_id).is_ok() }
}

/// GUI 子系统没有控制台，启动阶段错误用系统对话框给出可见原因。
pub fn show_startup_error(message: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use windows::core::{PCWSTR, w};
    let text: Vec<u16> = message
        .encode_utf16()
        .filter(|value| *value != 0)
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: text在调用期间保持有效且以NUL结尾，标题为静态宽字符串；系统不保留指针。
    unsafe {
        let _ = MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            w!("Fesilent Mouse"),
            MB_OK | MB_ICONERROR,
        );
    }
}

/// 查询 Windows 系统是否关闭了客户端区域动画（辅助功能 → 视觉效果 → 动画效果）。
/// 关闭动画时返回 `true`（即启用减弱动态效果）；查询失败时返回 `false`。
pub fn prefers_reduced_motion() -> bool {
    use std::ffi::c_void;
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    let mut enabled: i32 = 1;
    // SAFETY: 传入指向局部有效 i32 的指针接收 Win32 BOOL 标志，系统在调用返回前写入完毕且不保留指针。
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut enabled as *mut i32).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok() && enabled == 0
}
