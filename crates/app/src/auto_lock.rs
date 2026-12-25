//! 自动锁在本机：手机正在远程这台 Mac（F-1097），或前台应用全屏、命中用户填的名单。
//!
//! 只拦本机主动穿出，另一台照样能进来。用户自己解开后，当时的原因消失前不再锁，
//! 否则按了解锁不到一秒又锁上，等于解不开。

use std::sync::Mutex;

use crate::config::Config;

/// 为什么自动锁着。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cause {
    /// 手机正在远程这台 Mac
    Phone,
    /// 前台应用命中规则，附给人看的说明
    Rule(String),
}

impl Cause {
    pub fn text(&self) -> &str {
        match self {
            Self::Phone => "手机正在远程，暂不穿屏",
            Self::Rule(why) => why,
        }
    }
}

/// 从一个原因换到另一个；`None` 是没锁。
#[derive(Debug, PartialEq, Eq)]
pub struct Change {
    pub from: Option<Cause>,
    pub to: Option<Cause>,
}

/// 一类原因：此刻在不在，用户是不是已经作罢。
#[derive(Debug, Default)]
struct Source {
    present: bool,
    dismissed: bool,
}

impl Source {
    fn set(&mut self, present: bool) {
        self.present = present;
        self.dismissed &= present;
    }

    fn dismiss(&mut self) {
        self.dismissed = self.present;
    }

    fn locks(&self) -> bool {
        self.present && !self.dismissed
    }
}

#[derive(Debug, Default)]
pub struct AutoLock {
    phone: Source,
    rule: Source,
    cause: Option<Cause>,
}

impl AutoLock {
    /// 记下此刻有哪些原因。锁的原因变了才返回。
    pub fn update(&mut self, phone: bool, rule: Option<&str>) -> Option<Change> {
        self.phone.set(phone);
        self.rule.set(rule.is_some());
        let to = if self.phone.locks() {
            Some(Cause::Phone)
        } else {
            rule.filter(|_| self.rule.locks())
                .map(|text| Cause::Rule(text.to_owned()))
        };
        if to == self.cause {
            return None;
        }
        let from = std::mem::replace(&mut self.cause, to.clone());
        Some(Change { from, to })
    }

    /// 用户自己解开了：此刻的原因作罢，直到它消失。
    pub fn dismiss(&mut self) {
        self.phone.dismiss();
        self.rule.dismiss();
        self.cause = None;
    }

    /// 换了一轮会话，新的引擎还没上锁，下一次 `update` 要重新锁；作罢的仍作罢。
    pub fn restart(&mut self) {
        self.cause = None;
    }

    pub fn cause(&self) -> Option<&Cause> {
        self.cause.as_ref()
    }
}

/// 前台应用此刻命中了哪条规则。
pub fn current_rule(config: &Mutex<Config>) -> Option<String> {
    let (fullscreen, apps) = config
        .lock()
        .map(|c| (c.auto_lock_fullscreen, c.auto_lock_apps.clone()))
        .unwrap_or((false, Vec::new()));
    if !fullscreen && apps.is_empty() {
        return None;
    }
    let (name, is_fullscreen) = foreground_app_state();
    match_rule(name.as_deref(), is_fullscreen, fullscreen, &apps)
}

/// 前台应用名，以及它是不是全屏。
fn foreground_app_state() -> (Option<String>, bool) {
    #[cfg(target_os = "macos")]
    {
        ms_platform_macos::window::foreground_app_state()
    }
    #[cfg(target_os = "windows")]
    {
        ms_platform_windows::window::foreground_app_state()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        (None, false)
    }
}

/// 根据前台应用名与全屏标志，判断是否命中规则并返回给人看的原因。
fn match_rule(
    app_name: Option<&str>,
    fullscreen: bool,
    auto_fullscreen: bool,
    rules: &[String],
) -> Option<String> {
    if let Some(name) = app_name {
        let lower = name.to_lowercase();
        for rule in rules {
            let trimmed = rule.trim();
            if !trimmed.is_empty() && lower.contains(&trimmed.to_lowercase()) {
                return Some(format!("前台应用「{name}」触发自动锁定"));
            }
        }
    }
    if auto_fullscreen && fullscreen {
        return Some(match app_name {
            Some(name) if !name.trim().is_empty() => format!("「{name}」全屏中，已自动锁在本机"),
            _ => "检测到全屏场景，已自动锁在本机".into(),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 全屏与应用名单自动防误触锁定判定() {
        let apps = vec!["Valorant".to_owned(), "Counter-Strike".to_owned()];
        assert_eq!(
            match_rule(Some("Bilibili"), true, true, &apps),
            Some("「Bilibili」全屏中，已自动锁在本机".to_owned())
        );
        assert_eq!(
            match_rule(Some("Bilibili"), true, false, &apps),
            None,
            "关闭全屏自动锁时不应锁定普通全屏应用"
        );
        assert_eq!(
            match_rule(Some("VALORANT-Win64-Shipping"), false, false, &apps),
            Some("前台应用「VALORANT-Win64-Shipping」触发自动锁定".to_owned()),
            "按应用名单不区分大小写子串匹配"
        );
        assert_eq!(match_rule(Some("Safari"), false, true, &apps), None);
    }

    const FULL: Option<&str> = Some("「Safari」全屏中，已自动锁在本机");

    fn rule() -> Option<Cause> {
        FULL.map(|text| Cause::Rule(text.to_owned()))
    }

    fn change(from: Option<Cause>, to: Option<Cause>) -> Option<Change> {
        Some(Change { from, to })
    }

    #[test]
    fn 原因来了就锁_走了就解() {
        let mut lock = AutoLock::default();
        assert_eq!(lock.update(false, None), None);
        assert_eq!(lock.update(true, None), change(None, Some(Cause::Phone)));
        assert_eq!(lock.cause(), Some(&Cause::Phone));
        assert_eq!(lock.update(true, None), None, "没变就不用再说一遍");
        assert_eq!(lock.update(false, None), change(Some(Cause::Phone), None));
        assert_eq!(lock.update(false, FULL), change(None, rule()));
        assert_eq!(lock.update(false, None), change(rule(), None));
        assert_eq!(lock.cause(), None);
    }

    #[test]
    fn 两个原因都在时先说手机_手机走了接着按规则锁() {
        let mut lock = AutoLock::default();
        lock.update(false, FULL);
        assert_eq!(lock.update(true, FULL), change(rule(), Some(Cause::Phone)));
        assert_eq!(lock.update(false, FULL), change(Some(Cause::Phone), rule()));
    }

    #[test]
    fn 用户解锁后_同一原因消失前不再锁() {
        for (phone, rule) in [(true, None), (false, FULL), (true, FULL)] {
            let mut lock = AutoLock::default();
            lock.update(phone, rule);
            lock.dismiss();
            assert_eq!(lock.cause(), None);
            for _ in 0..3 {
                assert_eq!(lock.update(phone, rule), None, "{phone} {rule:?}");
            }
            assert_eq!(lock.update(false, None), None);
            assert!(
                lock.update(phone, rule).is_some(),
                "消失过一次，再来就是新的一次：{phone} {rule:?}"
            );
        }
    }

    #[test]
    fn 解锁只作罢当时在的原因() {
        let mut lock = AutoLock::default();
        lock.update(false, FULL);
        lock.dismiss();
        assert_eq!(
            lock.update(true, FULL),
            change(None, Some(Cause::Phone)),
            "解锁以后手机才连入，照样要锁"
        );
        assert_eq!(
            lock.update(false, FULL),
            change(Some(Cause::Phone), None),
            "全屏那一份早就作罢了"
        );
    }

    #[test]
    fn 全屏应用之间切换不算消失() {
        let mut lock = AutoLock::default();
        lock.update(false, FULL);
        lock.dismiss();
        assert_eq!(lock.update(false, Some("「Keynote」全屏中")), None);
    }

    #[test]
    fn 换一轮会话要重新锁_作罢的仍作罢() {
        let mut lock = AutoLock::default();
        lock.update(true, None);
        lock.restart();
        assert_eq!(lock.update(true, None), change(None, Some(Cause::Phone)));
        lock.dismiss();
        lock.restart();
        assert_eq!(lock.update(true, None), None);
    }
}
