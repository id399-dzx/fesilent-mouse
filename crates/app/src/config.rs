//! 配置持久化（SPEC §4，T-602）：`config.json`。
//!
//! 顶层带 `config_ver`，所有字段 serde default，保证旧配置可读、新增字段不破坏。
//! 路径：mac `~/Library/Application Support/FesilentMouse/config.json`，
//! Windows `%APPDATA%\FesilentMouse\config.json`。

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutConfig {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
    pub key: u16,
}

impl ShortcutConfig {
    pub fn binding(self) -> ms_core::input_map::Shortcut {
        ms_core::input_map::Shortcut {
            ctrl: self.ctrl,
            alt: self.alt,
            shift: self.shift,
            meta: self.meta,
            key: self.key,
        }
    }
    pub fn label(self) -> String {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl".to_owned());
        }
        if self.alt {
            parts.push("Alt".to_owned());
        }
        if self.shift {
            parts.push("Shift".to_owned());
        }
        if self.meta {
            parts.push("Win/⌘".to_owned());
        }
        parts.push(match self.key {
            4..=29 => char::from(b'A' + (self.key - 4) as u8).to_string(),
            0x3A..=0x45 => format!("F{}", self.key - 0x39),
            0x2C => "空格".into(),
            _ => format!("HID {:02X}", self.key),
        });
        parts.join(" + ")
    }
}

fn default_switch_shortcut() -> ShortcutConfig {
    ShortcutConfig {
        ctrl: true,
        alt: true,
        shift: false,
        meta: false,
        key: 0x2C,
    }
}
fn default_lock_shortcut() -> ShortcutConfig {
    ShortcutConfig {
        key: 0x0F,
        ..default_switch_shortcut()
    }
}
fn default_capsule_shortcut() -> ShortcutConfig {
    ShortcutConfig {
        key: 0x19, // V
        ..default_switch_shortcut()
    }
}

/// 液态玻璃状态胶囊的显示形态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapsuleMode {
    /// 常驻屏幕边缘极简胶囊，悬停或快捷键展开。
    #[default]
    AlwaysVisible,
    /// 平时隐藏，鼠标触碰胶囊所在屏幕边界时丝滑浮现，离开自动收起。
    EdgePeek,
    /// 平时隐藏，仅在跨机复制/传输/锁定微提示或按快捷键时浮现。
    EventOnly,
    /// 完全隐藏状态胶囊。
    Off,
}

impl CapsuleMode {
    pub const ALL: [Self; 4] = [
        Self::AlwaysVisible,
        Self::EdgePeek,
        Self::EventOnly,
        Self::Off,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::AlwaysVisible => "常驻显示",
            Self::EdgePeek => "触碰边界",
            Self::EventOnly => "仅事件",
            Self::Off => "隐藏",
        }
    }
}

/// 液态玻璃状态胶囊停靠的屏幕边。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapsuleEdge {
    #[default]
    Top,
    Bottom,
    Left,
    Right,
}

impl CapsuleEdge {
    pub fn is_vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    pub fn opposite(self) -> Self {
        match self {
            Self::Top => Self::Bottom,
            Self::Bottom => Self::Top,
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Top => "屏幕顶部",
            Self::Bottom => "屏幕底部",
            Self::Left => "屏幕左侧",
            Self::Right => "屏幕右侧",
        }
    }
}

fn default_capsule_anchor_x() -> f32 {
    0.5
}

/// 界面外观主题模式（Phase 1：支持浅色/深色液态玻璃及跟随系统）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "跟随系统",
            Self::Light => "浅色玻璃",
            Self::Dark => "深色玻璃",
        }
    }
}

/// 点击剪贴板历史条目时的默认行为（Phase 2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipClickAction {
    /// 写入剪贴板并自动收起胶囊，向原窗口注入 Cmd+V / Ctrl+V。
    #[default]
    Paste,
    /// 仅写入本机剪贴板，由用户自行粘贴。
    CopyOnly,
}

use crate::cli::Args;

pub(crate) const DEFAULT_PEER_PORT: u16 = 53728;

/// 空地址启用自动发现；IPv4 缺端口或冒号后留空时补默认端口。
/// 显式端口必须为 1..=65535，多余冒号和非法端口不做猜测修正。
/// 不把无效输入拼进错误文案，避免把误粘贴的内容显示到日志或界面。
pub(crate) fn normalize_peer_address(input: &str) -> Result<Option<String>, String> {
    let input = input.trim();
    if input.is_empty() {
        return Ok(None);
    }
    if let Some(host) = input.strip_suffix(':')
        && let Ok(ip) = host.trim().parse::<Ipv4Addr>()
    {
        return Ok(Some(
            SocketAddr::new(ip.into(), DEFAULT_PEER_PORT).to_string(),
        ));
    }
    if let Ok(addr) = input.parse::<SocketAddr>() {
        if addr.is_ipv6() {
            return Err(
                "请使用局域网 IPv4 地址，例如 192.168.1.20。当前连接服务暂不支持 IPv6。".into(),
            );
        }
        if addr.port() == 0 {
            return Err("对端端口必须为 1–65535，默认端口是 53728。".into());
        }
        return Ok(Some(addr.to_string()));
    }
    if let Ok(ip) = input.parse::<IpAddr>() {
        if ip.is_ipv6() {
            return Err(
                "请使用局域网 IPv4 地址，例如 192.168.1.20。当前连接服务暂不支持 IPv6。".into(),
            );
        }
        return Ok(Some(SocketAddr::new(ip, DEFAULT_PEER_PORT).to_string()));
    }
    Err("请使用有效的局域网 IPv4 地址，例如 192.168.1.20 或 192.168.1.20:53728。Mac 端可留空并启用互控。".into())
}

fn default_config_ver() -> u32 {
    1
}
fn default_side() -> String {
    "right".to_string()
}
fn default_align_pos() -> f64 {
    0.5
}

fn default_true() -> bool {
    true
}
fn default_edge_push() -> f64 {
    100.0
}
fn default_return_push() -> f64 {
    60.0
}
fn default_clip_history() -> usize {
    crate::cliphist::DEFAULT_CAP
}
fn default_scroll_speed() -> f64 {
    1.0
}

/// 把纵向滚轮倍率规范到 `1.0..=3.0` 的 0.1 档位。
impl Config {
    /// 本机显示名：用户命名优先，否则用电脑名。
    pub fn local_display_name(&self) -> String {
        self.device_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map_or_else(
                || crate::device_model::computer_name().to_owned(),
                str::to_owned,
            )
    }
}

pub(crate) fn normalize_scroll_speed(value: f64) -> f64 {
    if !value.is_finite() {
        return default_scroll_speed();
    }
    ((value * 10.0).round() / 10.0).clamp(1.0, 3.0)
}

/// 持久化的用户设置（对应 daemon 的可配置项）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_config_ver")]
    pub config_ver: u32,
    /// 本机监听端口；缺失时使用协议约定的默认端口。
    #[serde(default)]
    pub port: Option<u16>,
    /// 对端 IPv4 或 `IPv4:端口`；为空则本端监听（serve），否则主动连接。
    #[serde(default)]
    pub connect: Option<String>,
    /// 对端方位 right/left/top/bottom。
    #[serde(default = "default_side")]
    pub side: String,
    /// 从属端：只被控、不主动夺取控制。
    #[serde(default)]
    pub no_takeover: bool,
    /// Mac 主控须显式开启，兼容旧Mac始终从属的配置。
    #[serde(default)]
    pub mac_control: bool,
    #[serde(default)]
    pub display_offset: f64,
    #[serde(default = "default_true")]
    pub shortcuts_enabled: bool,
    #[serde(default = "default_switch_shortcut")]
    pub switch_shortcut: ShortcutConfig,
    #[serde(default = "default_lock_shortcut")]
    pub lock_shortcut: ShortcutConfig,
    /// 呼出/收起顶部液态玻璃快捷胶囊的组合键（默认 Ctrl+Alt+V）。
    #[serde(default = "default_capsule_shortcut")]
    pub capsule_shortcut: ShortcutConfig,
    /// 顶部液态玻璃状态胶囊显示模式（默认常驻）。
    #[serde(default)]
    pub capsule_mode: CapsuleMode,
    /// 胶囊停靠边（顶部 / 底部，支持直接拖动胶囊吸附切换）。
    #[serde(default)]
    pub capsule_edge: CapsuleEdge,
    /// 胶囊沿停靠边的水平位置比例（0.0 靠左，0.5 居中，1.0 靠右）。
    #[serde(default = "default_capsule_anchor_x")]
    pub capsule_anchor_x: f32,
    /// 胶囊停靠的本机显示器名称（None 表示默认主显示器；副屏断开时自动回退主屏）。
    #[serde(default)]
    pub capsule_monitor: Option<String>,
    /// 鼠标悬停顶部胶囊时自动展开快捷面板（默认开）。
    #[serde(default = "default_true")]
    pub capsule_hover_expand: bool,
    /// 跨机复制、传输完成、临时锁定时在顶部胶囊播放轻提示（默认开）。
    #[serde(default = "default_true")]
    pub capsule_toasts: bool,
    /// 保持本机屏幕常亮防休眠（默认关）。
    #[serde(default)]
    pub keep_awake: bool,
    /// 点击剪贴板条目时的默认行为（默认一键直贴）。
    #[serde(default)]
    pub clip_click_action: ClipClickAction,
    /// 普通剪贴板历史保留策略（默认退出清空；收藏夹始终持久化）。
    #[serde(default)]
    pub clip_retention: crate::cliphist::ClipRetention,
    #[serde(default)]
    pub onboarding_done: bool,
    #[serde(default)]
    pub devices: crate::devices::DeviceCatalog,
    /// 命名设备布局；只保存身份、相邻方位/偏移和连接目标，不保存信任或旧地址。
    #[serde(default)]
    pub layout_profiles: Vec<crate::layout_profiles::LayoutProfile>,
    /// 反转滚轮上下方向。
    #[serde(default)]
    pub invert_scroll: bool,
    /// Windows 控制 Mac 时的纵向滚轮倍率；与反转滚轮独立。
    #[serde(default = "default_scroll_speed")]
    pub scroll_speed: f64,
    /// 交换 Ctrl↔Cmd（默认开）。
    #[serde(default = "default_true")]
    pub swap_modifiers: bool,
    /// 两端都能读到显示器尺寸时，光标按真实物理高度穿屏（F-1067，默认开）。
    #[serde(default = "default_true")]
    pub physical_align: bool,
    /// 物理对齐时两端沿相邻边的对齐位置：0 顶/左边对齐，0.5 居中（默认），1 底/右边对齐。
    #[serde(default = "default_align_pos")]
    pub physical_align_pos: f64,
    /// 作为被控端时，普通滚轮平滑滚动（总量不变，默认开）。
    #[serde(default = "default_true")]
    pub smooth_scroll: bool,
    /// 光标穿过屏幕边界时在落点播放穿越提示动画（默认开）。
    #[serde(default = "default_true")]
    pub crossing_effect: bool,
    /// 用户给本机起的名字（空间排列、附近设备广播使用）；未设置时用电脑名。
    #[serde(default)]
    pub device_name: Option<String>,
    /// 打开软件即自动开始互控，由设置中的复选框决定。
    #[serde(default)]
    pub auto_start: bool,
    /// 剪贴板同步开关（FR-404，默认开）。
    #[serde(default = "default_true")]
    pub clipboard: bool,
    /// 边缘"刻意触发"推挤距离（像素，T-511/FR-205/207）：贴边后须继续朝该边推够此距离
    /// 才穿越，避免一碰边就穿越。0 = 贴边即穿越。默认 100。
    #[serde(default = "default_edge_push")]
    pub edge_push: f64,
    /// 交还控制权"刻意触发"推挤距离（像素，T-515）：作为控制方时，光标回到返回边后须
    /// 继续朝该边推够此距离才交还控制权，避免贴对端那条边就瞬间弹回（够不着对端菜单栏）。
    /// 0 = 贴边即交还。默认 60。仅在本端作为控制方（反控对端）时生效。
    #[serde(default = "default_return_push")]
    pub return_push: f64,
    /// 剪贴板历史保留条数（T-808，仅内存不落盘；0 = 关闭历史）。
    #[serde(default = "default_clip_history")]
    pub clip_history: usize,
    /// 界面外观主题（Phase 1：默认跟随系统浅/深色液态玻璃）。
    #[serde(default)]
    pub theme_mode: ThemeMode,
    /// 检测到全屏独占应用/游戏/视频时自动临时锁在本机（Phase 1，默认开）。
    #[serde(default = "default_true")]
    pub auto_lock_fullscreen: bool,
    /// 按前台应用名称自动临时锁在本机的列表（不区分大小写子串匹配，如 Parsec、Valorant）。
    #[serde(default)]
    pub auto_lock_apps: Vec<String>,
    /// 边缘推挤蓄力时在屏幕边显示液态光弧反馈（Phase 3，默认开）。
    #[serde(default = "default_true")]
    pub edge_tension_effect: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            config_ver: 1,
            port: None,
            connect: None,
            side: default_side(),
            no_takeover: false,
            mac_control: false,
            display_offset: 0.0,
            shortcuts_enabled: true,
            switch_shortcut: default_switch_shortcut(),
            lock_shortcut: default_lock_shortcut(),
            capsule_shortcut: default_capsule_shortcut(),
            capsule_mode: CapsuleMode::AlwaysVisible,
            capsule_edge: CapsuleEdge::Top,
            capsule_anchor_x: default_capsule_anchor_x(),
            capsule_monitor: None,
            capsule_hover_expand: true,
            capsule_toasts: true,
            keep_awake: false,
            clip_click_action: ClipClickAction::Paste,
            clip_retention: crate::cliphist::ClipRetention::SessionOnly,
            onboarding_done: false,
            devices: crate::devices::DeviceCatalog::default(),
            layout_profiles: Vec::new(),
            invert_scroll: false,
            scroll_speed: default_scroll_speed(),
            swap_modifiers: true,
            physical_align: true,
            physical_align_pos: default_align_pos(),
            smooth_scroll: true,
            crossing_effect: true,
            device_name: None,
            auto_start: false,
            clipboard: true,
            edge_push: default_edge_push(),
            return_push: default_return_push(),
            clip_history: default_clip_history(),
            theme_mode: ThemeMode::System,
            auto_lock_fullscreen: true,
            auto_lock_apps: Vec::new(),
            edge_tension_effect: true,
        }
    }
}

impl Config {
    /// 从 CLI 参数提炼一份配置（首次启动用 CLI 值初始化配置文件）。
    pub fn from_args(args: &Args) -> Self {
        Self {
            config_ver: 1,
            port: args.port.filter(|port| *port != 0),
            connect: args.connect.clone(),
            side: args.side.clone(),
            no_takeover: args.no_takeover,
            invert_scroll: args.invert_scroll,
            scroll_speed: default_scroll_speed(),
            swap_modifiers: args.swap_modifiers,
            auto_start: false,
            clipboard: !args.no_clipboard,
            edge_push: args.edge_push,
            return_push: args.return_push,
            clip_history: default_clip_history(),
            ..Self::default()
        }
    }

    /// 把配置转成一份 daemon 运行参数；`log_dir` 单独传入（运行时项不进配置）。
    pub fn to_args(&self, log_dir: Option<PathBuf>) -> Args {
        // 非法值保留到 daemon 启动前统一报错，不能静默退回自动发现。
        let connect = match normalize_peer_address(self.connect.as_deref().unwrap_or_default()) {
            Ok(connect) => connect,
            Err(_) => self.connect.clone(),
        };
        Args {
            port: self.port.filter(|port| *port != 0),
            serve: connect.is_none(),
            connect,
            side: self.side.clone(),
            no_takeover: self.no_takeover,
            invert_scroll: self.invert_scroll,
            swap_modifiers: self.swap_modifiers,
            no_clipboard: !self.clipboard,
            edge_push: self.edge_push,
            return_push: self.return_push,
            log_dir,
            screen: (1920.0, 1080.0),
            peer_screen: (1920.0, 1080.0),
            ..Default::default()
        }
    }
}

/// 配置文件路径（无法确定平台目录时返回 None）。
pub fn config_path() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join("Library/Application Support/FesilentMouse/config.json"))
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("FesilentMouse\\config.json"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

/// 读取配置；文件缺失/损坏时返回默认值（保证总能启动）。
pub fn load() -> Config {
    let mut cfg: Config = config_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    cfg.scroll_speed = normalize_scroll_speed(cfg.scroll_speed);
    cfg.normalize();
    cfg
}

/// 写入配置（自动建目录）。
pub fn save(cfg: &Config) -> Result<(), String> {
    let path = config_path().ok_or_else(|| "无法确定配置目录".to_string())?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut normalized = cfg.clone();
    normalized.scroll_speed = normalize_scroll_speed(normalized.scroll_speed);
    normalized.normalize();
    let json = serde_json::to_string_pretty(&normalized).map_err(|e| e.to_string())?;
    // 同目录先完整写临时文件，再替换，避免退出/崩溃留下半个JSON。
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, json).map_err(|e| e.to_string())?;
    std::fs::rename(&temporary, &path).map_err(|e| e.to_string())
}

impl Config {
    pub fn normalize(&mut self) {
        // 监听端口 0 会让系统随机分配，不能作为可复制的固定连接入口。
        self.port = self.port.filter(|port| *port != 0);
        // 有效地址统一回写，非法地址保留到连接前明确报错，不能默默改成自动发现。
        if let Ok(connect) = normalize_peer_address(self.connect.as_deref().unwrap_or_default()) {
            self.connect = connect;
        }
        for record in &mut self.devices.records {
            if let Some(address) = &record.address
                && let Ok(normalized) = normalize_peer_address(address)
            {
                record.address = normalized;
            }
        }
        if !self.display_offset.is_finite() {
            self.display_offset = 0.0;
        }
        self.display_offset = self.display_offset.clamp(-100_000.0, 100_000.0);
        if !self.switch_shortcut.binding().valid() {
            self.switch_shortcut = default_switch_shortcut();
        }
        if !self.lock_shortcut.binding().valid() || self.lock_shortcut == self.switch_shortcut {
            self.lock_shortcut = default_lock_shortcut();
            if self.lock_shortcut == self.switch_shortcut {
                self.switch_shortcut = default_switch_shortcut();
            }
        }
        if !self.capsule_shortcut.binding().valid()
            || self.capsule_shortcut == self.switch_shortcut
            || self.capsule_shortcut == self.lock_shortcut
        {
            self.capsule_shortcut = default_capsule_shortcut();
            if self.capsule_shortcut == self.switch_shortcut
                || self.capsule_shortcut == self.lock_shortcut
            {
                self.capsule_shortcut = ShortcutConfig {
                    ctrl: true,
                    alt: true,
                    shift: true,
                    meta: false,
                    key: 0x19,
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn 旧配置兼容新交互且非法快捷键恢复默认() {
        let mut config: Config = serde_json::from_str(r#"{"config_ver":1,"side":"left"}"#).unwrap();
        assert!(!config.mac_control);
        assert!(config.devices.records.is_empty());
        assert!(config.shortcuts_enabled);
        assert_eq!(config.display_offset, 0.0);
        config.switch_shortcut = config.lock_shortcut;
        config.display_offset = f64::INFINITY;
        config.normalize();
        assert_ne!(config.switch_shortcut, config.lock_shortcut);
        assert!(config.switch_shortcut.binding().valid());
        assert!(config.lock_shortcut.binding().valid());
        assert_eq!(config.display_offset, 0.0);
    }

    #[test]
    fn 默认配置可序列化往返() {
        let cfg = Config::default();
        let json = serde_json::to_string(&cfg).unwrap();
        let back: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(back.config_ver, 1);
        assert_eq!(back.side, "right");
        assert!(back.swap_modifiers);
        assert!(!back.no_takeover);
        assert_eq!(back.scroll_speed, 1.0);
    }

    #[test]
    fn 缺字段用默认值补齐() {
        // 仅给部分字段的旧配置，缺失字段应走 serde default
        let json = r#"{"config_ver":1,"side":"top","no_takeover":true}"#;
        let cfg: Config = serde_json::from_str(json).unwrap();
        assert_eq!(cfg.side, "top");
        assert!(cfg.no_takeover);
        assert!(cfg.swap_modifiers, "缺失的 swap_modifiers 应默认 true");
        assert!(
            cfg.physical_align,
            "缺失的 physical_align 应默认 true（F-1067）"
        );
        assert_eq!(cfg.physical_align_pos, 0.5, "缺失的对齐位置应默认居中");
        assert!(
            cfg.smooth_scroll,
            "缺失的 smooth_scroll 应默认 true（旧配置升级后默认平滑）"
        );
        assert!(cfg.crossing_effect, "缺失的 crossing_effect 应默认开启");
        assert_eq!(cfg.device_name, None, "缺失的 device_name 应回落为电脑名");
        assert_eq!(cfg.connect, None);
        assert_eq!(cfg.edge_push, 100.0, "缺失的 edge_push 应默认 100");
        assert_eq!(cfg.return_push, 60.0, "缺失的 return_push 应默认 60");
        assert_eq!(cfg.scroll_speed, 1.0, "旧配置缺倍率时应保持原速");
    }

    #[test]
    fn 滚轮倍率按范围和步进规范化() {
        assert_eq!(normalize_scroll_speed(f64::NAN), 1.0);
        assert_eq!(normalize_scroll_speed(f64::INFINITY), 1.0);
        assert_eq!(normalize_scroll_speed(0.99), 1.0);
        assert_eq!(normalize_scroll_speed(1.04), 1.0);
        assert_eq!(normalize_scroll_speed(1.05), 1.1);
        assert_eq!(normalize_scroll_speed(2.94), 2.9);
        assert_eq!(normalize_scroll_speed(2.95), 3.0);
        assert_eq!(normalize_scroll_speed(3.01), 3.0);
    }

    #[test]
    fn connect有值则to_args为连接模式() {
        let cfg = Config {
            connect: Some("192.168.0.5:53728".into()),
            side: "bottom".into(),
            ..Config::default()
        };
        let args = cfg.to_args(None);
        assert!(!args.serve, "有 connect 应为连接模式");
        assert_eq!(args.connect.as_deref(), Some("192.168.0.5:53728"));
        assert_eq!(args.side, "bottom");

        let serve_cfg = Config::default();
        assert!(serve_cfg.to_args(None).serve, "无 connect 应为监听模式");
    }

    #[test]
    fn 对端地址留空启用自动发现() {
        for input in ["", "   ", "\t\r\n"] {
            assert_eq!(normalize_peer_address(input).unwrap(), None);
            let cfg = Config {
                connect: Some(input.into()),
                ..Config::default()
            };
            let args = cfg.to_args(None);
            assert!(args.serve);
            assert_eq!(args.connect, None);
        }
    }

    #[test]
    fn 裸ipv4补默认端口() {
        for (input, expected) in [
            (" 192.168.1.20 ", "192.168.1.20:53728"),
            ("127.0.0.1", "127.0.0.1:53728"),
        ] {
            assert_eq!(
                normalize_peer_address(input).unwrap().as_deref(),
                Some(expected)
            );
            let cfg = Config {
                connect: Some(input.into()),
                ..Config::default()
            };
            assert_eq!(cfg.to_args(None).connect.as_deref(), Some(expected));
        }
    }

    #[test]
    fn 缺失端口包括冒号后留空时补默认端口() {
        for input in ["192.168.1.20:", " 192.168.1.20:  "] {
            assert_eq!(
                normalize_peer_address(input).unwrap().as_deref(),
                Some("192.168.1.20:53728")
            );
        }
        for input in [
            "192.168.1.20::",
            "192.168.1.20: :53728",
            "192.168.1.20:0",
            "192.168.1.20:65536",
            "192.168.1.20:abc",
        ] {
            assert!(normalize_peer_address(input).is_err(), "应拒绝 {input}");
        }
    }

    #[test]
    fn 配置规范化写回补全端口但不吞掉非法地址() {
        let mut cfg = Config {
            connect: Some(" 192.168.1.20: ".into()),
            ..Config::default()
        };
        cfg.normalize();
        assert_eq!(cfg.connect.as_deref(), Some("192.168.1.20:53728"));
        cfg.connect = Some("192.168.1.20:0".into());
        cfg.normalize();
        assert_eq!(cfg.connect.as_deref(), Some("192.168.1.20:0"));
        cfg.devices.records.push(crate::devices::DeviceRecord {
            address: Some("192.168.1.30:".into()),
            ..crate::devices::DeviceRecord::default()
        });
        cfg.normalize();
        assert_eq!(
            cfg.devices.records[0].address.as_deref(),
            Some("192.168.1.30:53728")
        );
    }

    #[test]
    fn 自定义监听端口往返配置与运行参数() {
        let args = Args {
            port: Some(60000),
            ..Args::default()
        };
        let cfg = Config::from_args(&args);
        assert_eq!(cfg.port, Some(60000));
        let restored: Config = serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(restored.to_args(None).port, Some(60000));
        let legacy: Config = serde_json::from_str(r#"{"config_ver":1}"#).unwrap();
        assert_eq!(legacy.to_args(None).port, None);
        let mut invalid = Config {
            port: Some(0),
            ..Config::default()
        };
        invalid.normalize();
        assert_eq!(invalid.port, None);
        assert_eq!(invalid.to_args(None).port, None);
    }

    #[test]
    fn ipv6提示使用局域网ipv4而非接受无法连接的地址() {
        for input in [
            "::1",
            "2001:db8::123",
            "[::1]:53728",
            "[2001:db8::1]:65535",
            "[::1]:0",
        ] {
            let error = normalize_peer_address(input).unwrap_err();
            assert!(error.contains("请使用局域网 IPv4 地址"), "{input}: {error}");
        }
    }

    #[test]
    fn 显式有效端口保留且拒绝非法地址() {
        for input in ["127.0.0.1:1", "192.168.1.20:65535"] {
            assert_eq!(
                normalize_peer_address(input).unwrap().as_deref(),
                Some(input)
            );
        }
        for input in [
            "127.0.0.1:0",
            "[::1]:0",
            "127.0.0.1:65536",
            "127.0.0.1:-1",
            "999.1.1.1",
            "localhost:53728",
            "https://192.168.1.20",
            "[::1]",
            "[::1]:abc",
            "192.168.1.20:53728:1",
            "private pasted text",
        ] {
            assert!(normalize_peer_address(input).is_err(), "应拒绝 {input}");
        }
        let error = normalize_peer_address("private pasted text").unwrap_err();
        assert!(!error.contains("private pasted text"));
        let cfg = Config {
            connect: Some("invalid".into()),
            ..Config::default()
        };
        let args = cfg.to_args(None);
        assert!(!args.serve, "非法地址不能静默变成监听模式");
        assert_eq!(args.connect.as_deref(), Some("invalid"));
    }
}
