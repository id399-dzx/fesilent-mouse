//! 手机屏能选哪些型号（F-1096）。
//!
//! 名单是 Snug 的 `device-models.json`，编译时放进程序里，Mac 上的组件带的是同一份：界面列得出的组件一定认得。
//! 只列手机：这块屏就是给手机用的。

use serde::Deserialize;

const BUNDLED: &str =
    include_str!("../../../helpers/phone-screen/upstream/Assets/device-models.json");

/// 一个型号。
#[derive(Debug, PartialEq, Eq)]
pub struct Model {
    /// 「品牌 型号」，让组件换型号时用它
    pub full: String,
    /// 品牌的每个叫法各接上型号名，去掉空格、转成小写，搜索时比对
    haystack: String,
    /// 屏幕有多大；Mac 上由组件自己查
    #[cfg(any(target_os = "windows", test))]
    pub phone: ms_platform_windows::phone_display::Phone,
}

impl Model {
    /// 组件报来的型号名：Apple 的不带品牌，别家的都带（上游 `DeviceChoice.title`）。
    pub fn title(&self) -> &str {
        self.full.strip_prefix("Apple ").unwrap_or(&self.full)
    }
}

/// 按文件里的顺序：一个品牌接一个品牌，新的在前。
pub struct Models(Vec<Model>);

impl Models {
    pub fn bundled() -> Self {
        Self::parse(BUNDLED).unwrap_or_else(|error| {
            tracing::error!(target: "mouseshare::phone", %error, "型号名单读不出来");
            Self(Vec::new())
        })
    }

    fn parse(json: &str) -> serde_json::Result<Self> {
        let file: File = serde_json::from_str(json)?;
        let models = file.phone.iter().flat_map(|brand| {
            brand.models.iter().map(|model| Model {
                full: format!("{} {}", brand.name, model.name),
                haystack: std::iter::once(&brand.name)
                    .chain(&brand.aliases)
                    .map(|alias| normalized(alias) + &normalized(&model.name) + "\n")
                    .collect(),
                #[cfg(any(target_os = "windows", test))]
                phone: ms_platform_windows::phone_display::Phone {
                    screen: model.screen,
                    points: model.points,
                    native_ratio: model.uses_native_aspect_ratio,
                },
            })
        });
        Ok(Self(models.collect()))
    }

    /// 名字正好是「品牌 型号」的那一个。
    #[cfg(any(target_os = "windows", test))]
    pub fn named(&self, full: &str) -> Option<&Model> {
        self.0.iter().find(|model| model.full == full)
    }

    /// 按品牌、别名和型号找，不分大小写、不看空格；每个词都要对得上。空着就列出全部。
    pub fn search(&self, query: &str) -> Vec<&Model> {
        let words: Vec<String> = query.split_whitespace().map(normalized).collect();
        let hit = |model: &&Model| words.iter().all(|word| model.haystack.contains(word));
        self.0.iter().filter(hit).collect()
    }
}

fn normalized(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

/// 文件里我们用得到的部分，其余字段是组件用的。
#[derive(Deserialize)]
struct File {
    phone: Vec<BrandEntry>,
}

#[derive(Deserialize)]
struct BrandEntry {
    name: String,
    #[serde(default)]
    aliases: Vec<String>,
    models: Vec<ModelEntry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModelEntry {
    name: String,
    #[cfg(any(target_os = "windows", test))]
    screen: (u32, u32),
    #[cfg(any(target_os = "windows", test))]
    points: Option<u32>,
    #[cfg(any(target_os = "windows", test))]
    #[serde(default)]
    uses_native_aspect_ratio: bool,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn found(models: &Models, query: &str) -> Vec<String> {
        let hits = models.search(query).into_iter();
        hits.map(|model| model.full.clone()).collect()
    }

    #[test]
    fn 随包的型号库读得出来_只列手机() {
        let models = Models::bundled();
        let all = found(&models, "");
        assert!(all.len() > 500, "只读到 {} 个", all.len());
        assert!(all.iter().any(|m| m == "Apple iPhone 17 Pro Max"));
        assert!(all.iter().any(|m| m == "华为 Mate 70 Pro"));
        assert!(
            !all.iter()
                .any(|m| m.contains("iPad") || m.contains("MacBook")),
            "平板和电脑不能给手机屏用"
        );
    }

    #[test]
    fn 按品牌别名和型号搜_不看空格和大小写() {
        let models = Models::bundled();
        for (query, expected) in [
            ("17promax", "Apple iPhone 17 Pro Max"),
            ("IPHONE 17 pro", "Apple iPhone 17 Pro"),
            ("苹果 17", "Apple iPhone 17 Pro Max"),
            ("huawei mate 70", "华为 Mate 70 Pro"),
            ("huaweimate70", "华为 Mate 70 Pro"),
            ("  Mate70  ", "华为 Mate 70 Pro"),
        ] {
            let hits = found(&models, query);
            assert!(
                hits.iter().any(|m| m == expected),
                "搜「{query}」要有 {expected}，得到 {hits:?}"
            );
            assert!(hits.len() < 60, "搜「{query}」列出 {} 个，太多", hits.len());
        }
        assert!(found(&models, "没有这种手机").is_empty());
    }

    #[test]
    fn 照文件里的先后列_品牌命中就列出它的全部() {
        let models = Models::parse(
            r#"{"phone":[
                {"name":"甲","aliases":["Jia"],"models":[{"name":"一号","screen":[1,2]},{"name":"二号","screen":[1,2]}]},
                {"name":"乙","models":[{"name":"一号","screen":[1,2]}]}],
              "tablet":[{"name":"甲","models":[{"name":"平板","screen":[1,2]}]}]}"#,
        )
        .unwrap();
        assert_eq!(found(&models, ""), ["甲 一号", "甲 二号", "乙 一号"]);
        assert_eq!(found(&models, "jia"), ["甲 一号", "甲 二号"]);
        assert_eq!(found(&models, "二"), ["甲 二号"]);
        assert_eq!(found(&models, "甲乙"), [""; 0]);
    }

    #[test]
    fn 名字和组件报来的一致() {
        let models = Models::parse(
            r#"{"phone":[{"name":"Apple","models":[{"name":"iPhone 17","screen":[1,2]}]},
                         {"name":"华为","models":[{"name":"Mate 70","screen":[1,2]}]}]}"#,
        )
        .unwrap();
        let all = models.search("");
        let titles: Vec<_> = all.iter().map(|model| model.title()).collect();
        assert_eq!(titles, ["iPhone 17", "华为 Mate 70"]);
    }

    #[test]
    fn 每个型号都带着屏幕大小() {
        let models = Models::bundled();
        let pro_max = models.named("Apple iPhone 17 Pro Max").unwrap().phone;
        assert_eq!((pro_max.screen, pro_max.points), ((1320, 2868), Some(440)));
        let duo = models.named("Apple iPhone Duo 内屏").unwrap();
        assert!(duo.phone.native_ratio);
        let sane = |m: &&Model| m.phone.screen.0 >= 700 && m.phone.screen.1 >= m.phone.screen.0;
        let all = models.search("");
        assert_eq!(all.iter().filter(|m| !sane(m)).count(), 0);
    }
}
