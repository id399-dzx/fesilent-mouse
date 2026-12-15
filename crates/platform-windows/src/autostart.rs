//! Windows 开机自启（T-604，FR-805）。
//!
//! 在 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 写一个名为 `FesilentMouse`
//! 的 `REG_SZ` 值，数据为带引号的可执行路径加 `--tray`。该位置无需管理员权限、
//! 随当前用户登录时自动拉起托盘进程。删除该值即关闭自启。
//!
//! 「已开启」须同时满足（F-1065，用户回报开关显示已开、开机却不启动）：
//! - Run 值指向**当前这份**程序（换过位置、先用免安装版后装安装版时会指向旧路径）；
//! - 没被 Windows「启动应用」（任务管理器启动页、设置→应用→启动，或安全软件）禁用：
//!   禁用状态记在 `…\Explorer\StartupApproved\Run` 的同名二进制值里，首字节为奇数即禁用。

use std::path::Path;

/// 生成 Run 值的命令行：`"<exe>" --tray`（路径加引号以容纳空格）。
pub fn autostart_command(exe: &Path) -> String {
    format!("\"{}\" --tray", exe.display())
}

/// Run 值是否就是期望的命令行（Windows 路径不区分大小写，忽略首尾空白）。
pub fn same_command(found: &str, expected: &str) -> bool {
    found.trim().eq_ignore_ascii_case(expected.trim())
}

/// `StartupApproved\Run` 记录是否允许启动：没有记录 = 允许；首字节偶数（02/06）= 允许，
/// 奇数（03/07）= 被禁用。
pub fn approved_allows(record: Option<&[u8]>) -> bool {
    match record.and_then(|bytes| bytes.first()) {
        Some(flag) => flag % 2 == 0,
        None => true,
    }
}

/// 启动时的自启检查结果（写日志与界面提示用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutostartCheck {
    /// Run 里现有的命令行；没有则为 None（未开启）。
    pub run: Option<String>,
    /// 当前这份程序对应的命令行。
    pub expected: String,
    /// Windows「启动应用」是否允许它启动。
    pub approved: bool,
    /// 是否把指向别处的 Run 值改成了当前程序。
    pub repaired: bool,
}

impl AutostartCheck {
    /// 开机时会不会真正启动当前这份程序。
    pub fn effective(&self) -> bool {
        self.run
            .as_deref()
            .is_some_and(|run| same_command(run, &self.expected))
            && self.approved
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use std::path::PathBuf;

    use ms_platform::{Autostart, PlatformError, Result};
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_BINARY, REG_SAM_FLAGS, REG_SZ,
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    };
    use windows::core::{PCWSTR, w};

    use super::{AutostartCheck, approved_allows, autostart_command, same_command};

    /// Run 子键路径。
    const RUN_SUBKEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    /// Windows「启动应用」开关记录（任务管理器启动页 / 设置→应用→启动）。
    const APPROVED_SUBKEY: PCWSTR =
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
    /// 值名（与产品名一致；两处同名）。
    const VALUE_NAME: PCWSTR = w!("FesilentMouse");
    /// 「允许启动」记录：首字节 02，其余为 0。
    const APPROVED_ENABLED: [u8; 12] = [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    pub struct WinAutostart {
        program: PathBuf,
    }

    impl WinAutostart {
        pub fn new() -> Result<Self> {
            let program = std::env::current_exe().map_err(PlatformError::Io)?;
            Ok(Self { program })
        }

        fn expected(&self) -> String {
            autostart_command(&self.program)
        }

        /// 读取现状；Run 值指向别的位置时改成当前程序（用户开过自启，意图明确）。
        /// 不改「启动应用」的禁用状态：那是用户或系统在别处做的选择，只报告。
        pub fn check_and_repair(&mut self) -> AutostartCheck {
            let expected = self.expected();
            let mut run = read_value(RUN_SUBKEY).map(|bytes| utf16_string(&bytes));
            let approved = approved_allows(read_value(APPROVED_SUBKEY).as_deref());
            let mut repaired = false;
            if let Some(found) = run.as_deref()
                && !same_command(found, &expected)
            {
                match write_run(&expected) {
                    Ok(()) => {
                        tracing::warn!(target: "mouseshare::win", old = %found, new = %expected, "开机自启指向的不是当前程序，已改为当前程序");
                        repaired = true;
                    }
                    Err(error) => {
                        tracing::warn!(target: "mouseshare::win", old = %found, %error, "开机自启指向的不是当前程序，修正失败");
                    }
                }
            }
            if repaired {
                run = Some(expected.clone());
            }
            AutostartCheck {
                run,
                expected,
                approved,
                repaired,
            }
        }
    }

    impl Autostart for WinAutostart {
        fn set_enabled(&mut self, on: bool) -> Result<()> {
            if on {
                write_run(&self.expected())?;
                // 用户在本软件里明确打开：一并解除「启动应用」里的禁用，否则开关打开了也不会启动。
                if !approved_allows(read_value(APPROVED_SUBKEY).as_deref()) {
                    match set_value(APPROVED_SUBKEY, REG_BINARY, &APPROVED_ENABLED) {
                        Ok(()) => {
                            tracing::info!(target: "mouseshare::win", "已解除 Windows「启动应用」对本程序的禁用")
                        }
                        Err(error) => {
                            tracing::warn!(target: "mouseshare::win", %error, "解除「启动应用」禁用失败")
                        }
                    }
                }
            } else {
                let hkey = open_key(RUN_SUBKEY, KEY_SET_VALUE)?;
                // SAFETY: hkey 有效；VALUE_NAME 静态宽串
                let r = unsafe { RegDeleteValueW(hkey, VALUE_NAME) };
                // SAFETY: 关闭句柄
                unsafe {
                    let _ = RegCloseKey(hkey);
                }
                if r != ERROR_FILE_NOT_FOUND {
                    // 不存在视作成功（幂等）
                    r.ok()
                        .map_err(|e| PlatformError::Api(format!("删 Run 值失败: {e}")))?;
                }
            }
            Ok(())
        }

        /// 只有开机真的会启动当前这份程序才算开启。
        fn is_enabled(&mut self) -> Result<bool> {
            let expected = self.expected();
            let run = read_value(RUN_SUBKEY).map(|bytes| utf16_string(&bytes));
            Ok(AutostartCheck {
                run,
                expected,
                approved: approved_allows(read_value(APPROVED_SUBKEY).as_deref()),
                repaired: false,
            }
            .effective())
        }
    }

    fn write_run(command: &str) -> Result<()> {
        // REG_SZ 需 UTF-16LE 且以 NUL 结尾
        let bytes: Vec<u8> = command
            .encode_utf16()
            .chain(std::iter::once(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        set_value(RUN_SUBKEY, REG_SZ, &bytes)
    }

    fn set_value(
        subkey: PCWSTR,
        kind: windows::Win32::System::Registry::REG_VALUE_TYPE,
        bytes: &[u8],
    ) -> Result<()> {
        let hkey = open_key(subkey, KEY_SET_VALUE)?;
        // SAFETY: hkey 为上面成功打开的句柄；VALUE_NAME 为静态宽串；bytes 为调用方切片
        let r = unsafe { RegSetValueExW(hkey, VALUE_NAME, None, kind, Some(bytes)) };
        // SAFETY: 关闭刚打开的句柄
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        r.ok()
            .map_err(|e| PlatformError::Api(format!("写注册表值失败: {e}")))
    }

    /// 读取子键下的同名值原始字节；子键或值不存在、读取失败都返回 None。
    fn read_value(subkey: PCWSTR) -> Option<Vec<u8>> {
        let hkey = open_key(subkey, KEY_QUERY_VALUE).ok()?;
        let mut size: u32 = 0;
        // SAFETY: hkey 有效；先只查询大小（lpdata 为 None）
        let r = unsafe { RegQueryValueExW(hkey, VALUE_NAME, None, None, None, Some(&mut size)) };
        let mut data = vec![0u8; size as usize];
        let ok = r == ERROR_SUCCESS && {
            // SAFETY: data 长度为上一步返回的 size；size 回写实际字节数
            let r = unsafe {
                RegQueryValueExW(
                    hkey,
                    VALUE_NAME,
                    None,
                    None,
                    Some(data.as_mut_ptr()),
                    Some(&mut size),
                )
            };
            r == ERROR_SUCCESS
        };
        // SAFETY: 关闭句柄
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        data.truncate(size as usize);
        ok.then_some(data)
    }

    fn utf16_string(bytes: &[u8]) -> String {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .take_while(|unit| *unit != 0)
            .collect();
        String::from_utf16_lossy(&units)
    }

    /// 以指定权限打开（已存在的）子键。
    fn open_key(subkey: PCWSTR, access: REG_SAM_FLAGS) -> Result<HKEY> {
        let mut hkey = HKEY::default();
        // SAFETY: 子键为静态宽串，phkresult 指向栈上 HKEY
        let r = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey, Some(0), access, &mut hkey) };
        r.ok()
            .map_err(|e| PlatformError::Api(format!("打开注册表键失败: {e}")))?;
        Ok(hkey)
    }
}

#[cfg(target_os = "windows")]
pub use imp::WinAutostart;

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn 命令行带引号与tray参数() {
        let cmd = autostart_command(&PathBuf::from(
            r"C:\Program Files\MouseShare\mouseshare.exe",
        ));
        assert_eq!(
            cmd,
            r#""C:\Program Files\MouseShare\mouseshare.exe" --tray"#
        );
    }

    #[test]
    fn 启动应用记录_无记录或偶数首字节为允许() {
        assert!(approved_allows(None));
        assert!(approved_allows(Some(&[])));
        assert!(approved_allows(Some(&[2, 0, 0])));
        assert!(approved_allows(Some(&[6, 0, 0])));
        assert!(!approved_allows(Some(&[3, 1, 2])));
        assert!(!approved_allows(Some(&[7, 0, 0])));
    }

    #[test]
    fn 只有指向当前程序且未被禁用才算开启() {
        let expected = autostart_command(&PathBuf::from(r"C:\Apps\Fesilent\fesilent-mouse.exe"));
        let check = |run: Option<&str>, approved| AutostartCheck {
            run: run.map(str::to_string),
            expected: expected.clone(),
            approved,
            repaired: false,
        };
        assert!(check(Some(&expected), true).effective());
        assert!(
            check(Some(&expected.to_uppercase()), true).effective(),
            "路径大小写不同仍是同一程序"
        );
        assert!(!check(Some(&expected), false).effective(), "被启动应用禁用");
        assert!(
            !check(
                Some(r#""C:\Users\a\Downloads\fesilent-mouse.exe" --tray"#),
                true
            )
            .effective(),
            "指向旧位置"
        );
        assert!(!check(None, true).effective(), "没写 Run 值");
    }
}
