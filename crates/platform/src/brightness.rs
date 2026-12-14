//! 显示器亮度（F-1068）：平台无关的类型、接口与 DDC/CI 数值换算。

use crate::Result;

/// 一块显示器的亮度状态。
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
}

/// 读写本机各显示器亮度。实现可能较慢（DDC 一次数十毫秒），调用方应放在后台线程。
pub trait Brightness: Send {
    /// 枚举显示器并读当前亮度。
    fn list(&mut self) -> Vec<DisplayBrightness>;
    /// 设置某块显示器的亮度（0–100）。
    fn set(&mut self, id: &str, percent: u8) -> Result<()>;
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
