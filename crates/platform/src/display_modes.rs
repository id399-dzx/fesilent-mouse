//! 显示设置（用户要求，2026-12-16）：分辨率、刷新率、方向、HDR 的平台无关类型与接口。
//!
//! 能调什么由平台决定：macOS 公开接口只能改分辨率与刷新率；Windows 还能改方向与 HDR。
//! 不支持的项用 `None` 表示，界面据此隐藏或给出说明，不假装可调。

/// 一个显示模式。`width`/`height` 为桌面尺寸（macOS 为「看起来像」的点数），
/// `pixel_width`/`pixel_height` 为实际像素；两者不同即 HiDPI 缩放模式。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DisplayMode {
    pub width: u32,
    pub height: u32,
    pub pixel_width: u32,
    pub pixel_height: u32,
    /// 刷新率（Hz）；0 表示未知（部分内建屏）。
    pub refresh_hz: f64,
}

impl DisplayMode {
    pub fn hidpi(&self) -> bool {
        self.pixel_width > self.width
    }

    /// 同一分辨率（不看刷新率）。
    pub fn same_size(&self, other: &Self) -> bool {
        self.width == other.width
            && self.height == other.height
            && self.pixel_width == other.pixel_width
            && self.pixel_height == other.pixel_height
    }

    /// 「2560 × 1440」或 HiDPI「1920 × 1080（HiDPI）」。
    pub fn size_label(&self) -> String {
        if self.hidpi() {
            format!("{} × {}（HiDPI）", self.width, self.height)
        } else {
            format!("{} × {}", self.width, self.height)
        }
    }

    /// 「60 Hz」「59.94 Hz」；未知为「默认」。
    pub fn refresh_label(&self) -> String {
        if self.refresh_hz <= 0.0 {
            "默认".to_string()
        } else if (self.refresh_hz - self.refresh_hz.round()).abs() < 0.01 {
            format!("{} Hz", self.refresh_hz.round() as u32)
        } else {
            format!("{:.2} Hz", self.refresh_hz)
        }
    }
}

/// 屏幕方向（顺时针旋转角度）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rotation {
    Landscape,
    Portrait,
    LandscapeFlipped,
    PortraitFlipped,
}

impl Rotation {
    pub const ALL: [Self; 4] = [
        Self::Landscape,
        Self::Portrait,
        Self::LandscapeFlipped,
        Self::PortraitFlipped,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Landscape => "横向",
            Self::Portrait => "纵向",
            Self::LandscapeFlipped => "横向（翻转）",
            Self::PortraitFlipped => "纵向（翻转）",
        }
    }
}

/// 一块显示器当前的显示设置与可选项。
#[derive(Debug, Clone, PartialEq)]
pub struct DisplaySettings {
    pub id: String,
    pub name: String,
    pub current: DisplayMode,
    /// 可选模式（已去重、按尺寸从大到小、同尺寸刷新率从高到低）。
    pub modes: Vec<DisplayMode>,
    /// 当前方向；None 表示本平台不能调方向。
    pub rotation: Option<Rotation>,
    /// HDR 是否开启；None 表示这块屏不支持或本平台不能调。
    pub hdr: Option<bool>,
}

impl DisplaySettings {
    /// 去重的分辨率列表（按 `modes` 的顺序）。
    pub fn sizes(&self) -> Vec<DisplayMode> {
        let mut out: Vec<DisplayMode> = Vec::new();
        for mode in &self.modes {
            if !out.iter().any(|m| m.same_size(mode)) {
                out.push(*mode);
            }
        }
        out
    }

    /// 与 `size` 同分辨率的各刷新率模式（从高到低）。
    pub fn refreshes_for(&self, size: &DisplayMode) -> Vec<DisplayMode> {
        self.modes
            .iter()
            .filter(|m| m.same_size(size))
            .copied()
            .collect()
    }
}

/// 把平台返回的模式整理成界面用的顺序，并去掉重复（同尺寸同刷新率只留一个）。
pub fn normalize_modes(mut modes: Vec<DisplayMode>) -> Vec<DisplayMode> {
    modes.sort_by(|a, b| {
        (b.width * b.height)
            .cmp(&(a.width * a.height))
            .then(b.width.cmp(&a.width))
            .then(b.pixel_width.cmp(&a.pixel_width))
            .then(b.refresh_hz.total_cmp(&a.refresh_hz))
    });
    modes.dedup_by(|a, b| a.same_size(b) && (a.refresh_hz - b.refresh_hz).abs() < 0.05);
    modes
}

/// 读取与修改显示设置。修改都是立即生效；「保留 / 恢复」由调用方负责。
pub trait DisplayModes: Send {
    fn list(&mut self) -> Vec<DisplaySettings>;
    fn set_mode(&mut self, id: &str, mode: &DisplayMode) -> crate::Result<()>;
    fn set_rotation(&mut self, id: &str, rotation: Rotation) -> crate::Result<()>;
    fn set_hdr(&mut self, id: &str, on: bool) -> crate::Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(w: u32, h: u32, pw: u32, hz: f64) -> DisplayMode {
        DisplayMode {
            width: w,
            height: h,
            pixel_width: pw,
            pixel_height: pw * h / w,
            refresh_hz: hz,
        }
    }

    #[test]
    fn 模式排序去重_尺寸从大到小_刷新率从高到低() {
        let modes = normalize_modes(vec![
            mode(1920, 1080, 1920, 60.0),
            mode(2560, 1440, 2560, 60.0),
            mode(1920, 1080, 1920, 144.0),
            mode(1920, 1080, 3840, 60.0),
            mode(2560, 1440, 2560, 60.0),
            mode(1920, 1080, 1920, 59.94),
        ]);
        let labels: Vec<String> = modes
            .iter()
            .map(|m| format!("{} {}", m.size_label(), m.refresh_label()))
            .collect();
        assert_eq!(
            labels,
            [
                "2560 × 1440 60 Hz",
                "1920 × 1080（HiDPI） 60 Hz",
                "1920 × 1080 144 Hz",
                "1920 × 1080 60 Hz",
                "1920 × 1080 59.94 Hz",
            ]
        );
    }

    #[test]
    fn 分辨率与刷新率分组() {
        let settings = DisplaySettings {
            id: "a".into(),
            name: "A".into(),
            current: mode(1920, 1080, 1920, 60.0),
            modes: normalize_modes(vec![
                mode(1920, 1080, 1920, 60.0),
                mode(1920, 1080, 1920, 144.0),
                mode(1280, 720, 1280, 60.0),
            ]),
            rotation: None,
            hdr: None,
        };
        assert_eq!(settings.sizes().len(), 2);
        let hz: Vec<f64> = settings
            .refreshes_for(&settings.current)
            .iter()
            .map(|m| m.refresh_hz)
            .collect();
        assert_eq!(hz, [144.0, 60.0]);
        assert_eq!(mode(1, 1, 1, 0.0).refresh_label(), "默认");
    }
}
