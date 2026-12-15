//! 显示器亮度（F-1068）：平台无关的类型、接口与 DDC/CI 数值换算。

use crate::{PlatformError, Result};

/// DDC/CI VCP 常用功能码。
pub const VCP_BRIGHTNESS: u8 = 0x10;
pub const VCP_CONTRAST: u8 = 0x12;
pub const VCP_INPUT_SOURCE: u8 = 0x60;
pub const VCP_VOLUME: u8 = 0x62;

/// 常见显示器输入信号源（MCCS VCP 0x60 常用标准码）。
pub const INPUT_SOURCES: &[(u16, &str)] = &[
    (0x0F, "DP 1"),
    (0x10, "DP 2"),
    (0x11, "HDMI 1"),
    (0x12, "HDMI 2"),
    (0x1B, "USB-C"),
];

/// 一块显示器的亮度与扩展 DDC/CI 状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayBrightness {
    /// 平台内部标识（写入时原样传回）。
    pub id: String,
    /// 显示给用户的名字。
    pub name: String,
    /// 当前亮度百分比；读不到为 None。
    pub percent: Option<u8>,
    /// 当前值是估计（如 DDC 读回失败、用的是上次写入值）。
    pub estimated: bool,
    /// 不支持软件调节时的原因（给用户看）；支持时为 None。
    pub unsupported: Option<String>,
    /// 是否外接显示器（支持扩展 DDC/CI 对比度/音量/输入源）。
    pub is_external: bool,
    /// 当前对比度百分比（VCP 0x12，外接显示器支持时提供）。
    pub contrast: Option<u8>,
    /// 当前显示器内置扬声器/音频口音量（VCP 0x62，支持时提供）。
    pub volume: Option<u8>,
    /// 当前信号源编号（VCP 0x60，支持时提供）。
    pub input_source: Option<u16>,
}

/// 读写本机各显示器亮度与扩展 DDC 参数。实现可能较慢（DDC 一次数十毫秒），调用方应放在后台线程。
pub trait Brightness: Send {
    /// 枚举显示器并读当前亮度与 DDC 参数。
    fn list(&mut self) -> Vec<DisplayBrightness>;
    /// 设置某块显示器的亮度（0–100）。
    fn set(&mut self, id: &str, percent: u8) -> Result<()>;
    /// 设置某块外接显示器的对比度（0–100，VCP 0x12）。
    fn set_contrast(&mut self, _id: &str, _percent: u8) -> Result<()> {
        Err(PlatformError::Api("该显示器暂不支持软件调节对比度".into()))
    }
    /// 设置某块外接显示器的音量（0–100，VCP 0x62）。
    fn set_volume(&mut self, _id: &str, _percent: u8) -> Result<()> {
        Err(PlatformError::Api("该显示器暂不支持软件调节音量".into()))
    }
    /// 切换某块外接显示器的输入信号源（VCP 0x60）。
    fn set_input_source(&mut self, _id: &str, _code: u16) -> Result<()> {
        Err(PlatformError::Api("该显示器暂不支持软件切换信号源".into()))
    }
}

/// DDC/CI VCP 当前值 → 百分比；最大值为 0 时按 100 处理。
pub fn percent_from_vcp(cur: u32, max: u32) -> u8 {
    let max = if max == 0 { 100 } else { max };
    ((u64::from(cur.min(max)) * 100 + u64::from(max) / 2) / u64::from(max)) as u8
}

/// 百分比 → DDC/CI VCP 值（四舍五入，不超过最大值）。
pub fn vcp_from_percent(percent: u8, max: u32) -> u32 {
    let max = if max == 0 { 100 } else { max };
    ((u64::from(percent.min(100)) * u64::from(max) + 50) / 100) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vcp与百分比换算() {
        assert_eq!(percent_from_vcp(50, 100), 50);
        assert_eq!(percent_from_vcp(32, 64), 50);
        assert_eq!(percent_from_vcp(70, 0), 70, "最大值 0 按 100");
        assert_eq!(percent_from_vcp(150, 100), 100, "超出最大值夹紧");
        assert_eq!(vcp_from_percent(50, 100), 50);
        assert_eq!(vcp_from_percent(50, 64), 32);
        assert_eq!(vcp_from_percent(100, 64), 64);
        assert_eq!(vcp_from_percent(150, 100), 100);
        assert_eq!(vcp_from_percent(30, 0), 30);
        for max in [64, 100, 255] {
            for p in [0u8, 1, 33, 50, 99, 100] {
                let back = percent_from_vcp(vcp_from_percent(p, max), max);
                assert!(back.abs_diff(p) <= 1, "max={max} p={p} back={back}");
            }
        }
    }
}
