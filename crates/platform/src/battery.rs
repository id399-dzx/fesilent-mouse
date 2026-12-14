//! 外设电量（F-1068 二期）：平台无关的类型与接口。读取方式移植自 PaneDuo（MIT）。

/// 一个外设的电量读数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peripheral {
    pub id: String,
    pub name: String,
    /// 剩余电量；设备没报告时为 None。
    pub percent: Option<u8>,
    /// 由电压估算（不是设备报告的百分比）。
    pub estimated: bool,
    /// 有线供电（如罗技有线模式），没有电量。
    pub wired: bool,
    /// 上次读数（接收器还在、设备暂时没回应）。
    pub stale: bool,
}

/// 读取本机外设电量。可能较慢（逐个询问设备），调用方应放在后台线程。
pub trait Batteries: Send {
    fn read(&mut self) -> Vec<Peripheral>;
}

/// 设备图标类别（按名字判断，规则同 PaneDuo `batteryIcon`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeripheralKind {
    Headphones,
    Keyboard,
    Mouse,
    Gamepad,
    Other,
}

pub fn kind_of(name: &str) -> PeripheralKind {
    let lower = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    // 型号要整词匹配（同 PaneDuo 的 \bG(?:316|913|915)\b）。
    let model = |models: &[&str]| {
        name.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|token| models.iter().any(|m| token.eq_ignore_ascii_case(m)))
    };
    if has(&["airpods", "headset", "headphones", "耳机"]) {
        PeripheralKind::Headphones
    } else if has(&["keyboard", "键盘"]) || model(&["G316", "G913", "G915"]) {
        PeripheralKind::Keyboard
    } else if has(&["mouse", "鼠标"]) || model(&["G502", "G903"]) {
        PeripheralKind::Mouse
    } else if has(&["xbox", "gamepad", "controller", "手柄"]) {
        PeripheralKind::Gamepad
    } else {
        PeripheralKind::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 按名字判断设备图标() {
        assert_eq!(kind_of("AirPods Pro"), PeripheralKind::Headphones);
        assert_eq!(
            kind_of("Sony WH-1000XM5 Headphones"),
            PeripheralKind::Headphones
        );
        assert_eq!(kind_of("蓝牙耳机"), PeripheralKind::Headphones);
        assert_eq!(kind_of("MX Keys Keyboard"), PeripheralKind::Keyboard);
        assert_eq!(kind_of("G915 TKL"), PeripheralKind::Keyboard);
        assert_eq!(kind_of("NuPhy 键盘"), PeripheralKind::Keyboard);
        assert_eq!(kind_of("MX Master 3S Mouse"), PeripheralKind::Mouse);
        assert_eq!(kind_of("G502 X PLUS"), PeripheralKind::Mouse);
        assert_eq!(kind_of("Xbox Wireless Controller"), PeripheralKind::Gamepad);
        assert_eq!(kind_of("Pencil"), PeripheralKind::Other);
        assert_eq!(kind_of("G5020"), PeripheralKind::Other, "型号要完整匹配");
    }
}
