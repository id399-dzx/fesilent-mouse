//! EDID 物理尺寸解析（纯逻辑，可在任何平台单测；F-1067）。
//!
//! 优先取第一个详细时序描述符（字节 54 起，像素时钟非 0 时字节 66–68 为毫米宽高），
//! 没有则取基本参数（字节 21–22，厘米）。两者都为 0 视为未知（EDID 1.4 允许只给宽高比）。

/// 解析出的宽、高（毫米）与来源说明；头不对、长度不足或尺寸为 0 时返回 None。
pub fn edid_size_mm(edid: &[u8]) -> Option<(f64, f64, &'static str)> {
    const HEADER: [u8; 8] = [0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00];
    if edid.len() < 128 || edid[..8] != HEADER {
        return None;
    }
    // 详细时序描述符：像素时钟（字节 54–55）非 0 才是时序，尺寸 12 位毫米。
    if edid[54] != 0 || edid[55] != 0 {
        let width = u16::from(edid[66]) | (u16::from(edid[68] >> 4) << 8);
        let height = u16::from(edid[67]) | (u16::from(edid[68] & 0x0F) << 8);
        if width > 0 && height > 0 {
            return Some((f64::from(width), f64::from(height), "EDID 时序"));
        }
    }
    let (width_cm, height_cm) = (edid[21], edid[22]);
    (width_cm > 0 && height_cm > 0).then(|| {
        (
            f64::from(width_cm) * 10.0,
            f64::from(height_cm) * 10.0,
            "EDID 基本参数",
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 按 EDID 1.3 规范构造的 128 字节样本：27 寸 2560×1440，时序描述符 597×336 mm，
    /// 基本参数 60×34 cm。
    fn sample() -> Vec<u8> {
        let mut edid = vec![0u8; 128];
        edid[..8].copy_from_slice(&[0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00]);
        edid[18] = 1; // EDID 1.3
        edid[19] = 3;
        edid[21] = 60;
        edid[22] = 34;
        // 第一个详细时序描述符：像素时钟 241.5 MHz（0x5E56，小端），尺寸 597×336 mm。
        edid[54] = 0x56;
        edid[55] = 0x5E;
        edid[66] = (597 & 0xFF) as u8;
        edid[67] = (336 & 0xFF) as u8;
        edid[68] = (((597 >> 8) << 4) | (336 >> 8)) as u8;
        edid
    }

    #[test]
    fn 优先取时序描述符毫米值() {
        assert_eq!(edid_size_mm(&sample()), Some((597.0, 336.0, "EDID 时序")));
    }

    #[test]
    fn 时序描述符为空时退回基本参数() {
        let mut edid = sample();
        edid[54] = 0;
        edid[55] = 0;
        assert_eq!(edid_size_mm(&edid), Some((600.0, 340.0, "EDID 基本参数")));
    }

    #[test]
    fn 时序尺寸为零也退回基本参数() {
        let mut edid = sample();
        edid[66] = 0;
        edid[67] = 0;
        edid[68] = 0;
        assert_eq!(edid_size_mm(&edid), Some((600.0, 340.0, "EDID 基本参数")));
    }

    #[test]
    fn 全部为零_头错误_长度不足都视为未知() {
        let mut empty = sample();
        empty[21] = 0;
        empty[22] = 0;
        empty[54] = 0;
        empty[55] = 0;
        assert_eq!(edid_size_mm(&empty), None);
        let mut bad_header = sample();
        bad_header[0] = 0x12;
        assert_eq!(edid_size_mm(&bad_header), None);
        assert_eq!(edid_size_mm(&sample()[..100]), None);
    }
}
