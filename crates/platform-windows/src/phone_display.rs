//! 手机屏用的虚拟显示器（F-1124）：装卸驱动、接上和断开这块屏。
//!
//! 驱动是 Virtual Display Driver（MIT）。它只在加载时读一次设置，装着就一直有一块屏，所以能用的尺寸在安装时
//! 一次列全，平时靠 Windows 自己的「接上、断开显示器」开关这块屏，不用管理员权限。
//! 它的管道命令 `RELOAD_DRIVER` 之类会让驱动宿主崩溃（上游 #545、#547），这里一律不用。
//!
//! 本文件是能在任何系统上测的部分：尺寸、设置文件、屏的身份、放在哪里。

#[cfg(target_os = "windows")]
mod desktop;
#[cfg(target_os = "windows")]
mod driver;
#[cfg(all(target_os = "windows", test))]
mod real;

#[cfg(target_os = "windows")]
pub use desktop::{Screen, attach, detach, in_place, screen, set_scale, without_phone_screen};
#[cfg(target_os = "windows")]
pub use driver::{install, install_log, is_admin, run_as_admin, state, uninstall};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriverState {
    Missing,
    /// 电脑上有别人装的同一个驱动，它用的不是我们的设置
    Foreign,
    /// 装了但没启动，附设备管理器里的问题代码
    Stopped(u32),
    Ready,
}

/// 一个点是几个像素：这块屏按 200% 缩放用。
pub const SCALE: u32 = 2;
/// 高宽比每档差 1/50，从 1 到 2。真实机型最多差半档（0.01），在手机上只是几个像素的黑边。
const RATIO_STEPS: u32 = 50;
/// 宽度从多少点到多少点，每档差多少。
const WIDTHS: (u32, u32, u32) = (540, 1080, 60);
/// 矮于这么多点，不少程序的窗口就放不下。
const MIN_HEIGHT: u32 = 800;
/// 刷新率。远控传到手机上的画面一般不超过它。
const HZ: u32 = 60;
/// UU远程 的工具栏在手机屏上下各占多少点。
const TOOLBAR: f64 = 91.0;
/// 名单里没写逻辑宽度的机型（安卓）按这么宽算。
const USUAL_POINTS: f64 = 400.0;
/// 没有机型时用的高宽比：iPhone 17 Pro Max。
const USUAL_RATIO: u32 = 38;

/// EDID 里的厂商和型号，Windows 拼出来是 `FSM5048`；靠它认出是我们的屏。
pub const MONITOR_ID: &str = "FSM5048";
/// 显示设置里看到的名字。EDID 只能写英文，最多 13 个字。
const MONITOR_NAME: &[u8] = b"Phone Screen";

/// 一台手机的屏幕，来自型号名单。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Phone {
    /// 短边、长边的像素
    pub screen: (u32, u32),
    /// 逻辑宽度，只有苹果的写了
    pub points: Option<u32>,
    /// 画面本来就按屏幕比例铺，不用给工具栏留位置
    pub native_ratio: bool,
}

/// 高宽比是第几档（0 是方的，50 是两倍高）。
fn ratio_step(phone: &Phone) -> u32 {
    let (width, height) = phone.screen;
    if width == 0 {
        return USUAL_RATIO;
    }
    let toolbar = if phone.native_ratio {
        0.0
    } else {
        2.0 * TOOLBAR / phone.points.map_or(USUAL_POINTS, f64::from)
    };
    let ratio = f64::from(height) / f64::from(width) - toolbar;
    ((ratio.clamp(1.0, 2.0) - 1.0) * f64::from(RATIO_STEPS)).round() as u32
}

/// 某一档高宽比能选的各个尺寸（点），从窄到宽。
fn stops_at(step: u32) -> Vec<(u32, u32)> {
    let (from, to, by) = WIDTHS;
    (from..=to)
        .step_by(by as usize)
        .map(|width| {
            let height = (width * (RATIO_STEPS + step) + RATIO_STEPS / 2) / RATIO_STEPS;
            (width, height)
        })
        .filter(|(_, height)| *height >= MIN_HEIGHT)
        .collect()
}

/// 这台手机能选的各个尺寸（点），第一个是默认的。
pub fn stops(phone: &Phone) -> Vec<(u32, u32)> {
    stops_at(ratio_step(phone))
}

/// 驱动要列出的全部尺寸（像素），第一个是装好以后默认的。
pub fn modes() -> Vec<(u32, u32)> {
    let first = stops_at(USUAL_RATIO);
    let rest = (0..=RATIO_STEPS).filter(|step| *step != USUAL_RATIO);
    first
        .into_iter()
        .chain(rest.flat_map(stops_at))
        .map(|(width, height)| (width * SCALE, height * SCALE))
        .collect()
}

/// 驱动的设置文件。
pub fn settings_xml() -> String {
    let resolutions: String = modes()
        .into_iter()
        .map(|(width, height)| {
            format!(
                "    <resolution><width>{width}</width><height>{height}</height>\
                 <refresh_rate>{HZ}</refresh_rate></resolution>\n"
            )
        })
        .collect();
    format!(
        "<?xml version='1.0' encoding='utf-8'?>\n\
         <vdd_settings>\n  \
           <monitors><count>1</count></monitors>\n  \
           <gpu><friendlyname>default</friendlyname></gpu>\n  \
           <resolutions>\n{resolutions}  </resolutions>\n  \
           <logging><SendLogsThroughPipe>false</SendLogsThroughPipe><logging>false</logging>\
         <debuglogging>false</debuglogging></logging>\n  \
           <colour><SDR10bit>false</SDR10bit><HDRPlus>false</HDRPlus><ColourFormat>RGB</ColourFormat></colour>\n  \
           <cursor><HardwareCursor>true</HardwareCursor><CursorMaxX>128</CursorMaxX>\
         <CursorMaxY>128</CursorMaxY><AlphaCursorSupport>true</AlphaCursorSupport>\
         <XorCursorSupportLevel>2</XorCursorSupportLevel></cursor>\n  \
           <edid><CustomEdid>true</CustomEdid><CustomDisplayId>false</CustomDisplayId>\
         <PreventSpoof>true</PreventSpoof><EdidCeaOverride>false</EdidCeaOverride></edid>\n\
         </vdd_settings>\n"
    )
}

/// 这块屏的身份（EDID 1.3，只有 128 字节的基本块）。
pub fn edid() -> [u8; 128] {
    let (width, height) = modes().first().copied().unwrap_or((1080, 1900));
    let mut edid = [0u8; 128];
    edid[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
    // 厂商「FSM」：每个字母 5 位；型号 0x5048，低字节在前；序列号 1
    edid[8..16].copy_from_slice(&[0x1a, 0x6d, 0x48, 0x50, 1, 0, 0, 0]);
    // 第 1 周、2026 年、1.3 版
    edid[16..20].copy_from_slice(&[1, 36, 1, 3]);
    // 数字输入、7×13 厘米、伽马 2.2、sRGB 且第一条时序是首选
    edid[20..25].copy_from_slice(&[0x80, 7, 13, 0x78, 0x06]);
    // sRGB 的三原色和白点
    edid[25..35].copy_from_slice(&[0xee, 0x91, 0xa3, 0x54, 0x4c, 0x99, 0x26, 0x0f, 0x50, 0x54]);
    // 没有别的标准时序
    edid[38..54].fill(1);
    edid[54..72].copy_from_slice(&timing(width, height));
    // 刷新率、行频范围
    edid[72..90].copy_from_slice(&[
        0, 0, 0, 0xfd, 0, 23, 240, 15, 255, 55, 0, 0x0a, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20,
    ]);
    // 名字，以换行结束，后面补空格
    edid[90..95].copy_from_slice(&[0, 0, 0, 0xfc, 0]);
    edid[95..108].fill(0x20);
    edid[95..95 + MONITOR_NAME.len()].copy_from_slice(MONITOR_NAME);
    edid[95 + MONITOR_NAME.len()] = 0x0a;
    // 用不着的一条描述
    edid[108..113].copy_from_slice(&[0, 0, 0, 0x10, 0]);
    let sum = edid.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    edid[127] = sum.wrapping_neg();
    edid
}

/// EDID 的一条详细时序，消隐用最短的；屏的大小按一台手机写（71×125 毫米）。
fn timing(width: u32, height: u32) -> [u8; 18] {
    const BLANK: (u32, u32) = (160, 40);
    let clock = (width + BLANK.0) * (height + BLANK.1) * HZ / 10_000;
    let high = |value: u32, blank: u32| ((value >> 8) << 4 | blank >> 8) as u8;
    let [clock_low, clock_high, ..] = clock.to_le_bytes();
    [
        clock_low,
        clock_high,
        width as u8,
        BLANK.0 as u8,
        high(width, BLANK.0),
        height as u8,
        BLANK.1 as u8,
        high(height, BLANK.1),
        48,
        32,
        0x35,
        0,
        71,
        125,
        0,
        0,
        0,
        0x1e,
    ]
}

/// Windows 能选的缩放比例。
#[cfg(any(target_os = "windows", test))]
const SCALES: [u32; 12] = [100, 125, 150, 175, 200, 225, 250, 300, 350, 400, 450, 500];

/// Windows 用「和推荐值差几档」说缩放：`min` 是最小的（总是 100%）差几档，`max` 是最大的。
/// 返回离 `percent` 最近、又在范围里的那一档差几档，和它的比例。
#[cfg(any(target_os = "windows", test))]
fn scale_steps(min: i32, max: i32, percent: u32) -> (i32, u32) {
    let last = usize::try_from(max - min)
        .unwrap_or(0)
        .min(SCALES.len() - 1);
    let (index, scale) = SCALES[..=last]
        .iter()
        .enumerate()
        .min_by_key(|(_, scale)| scale.abs_diff(percent))
        .unwrap_or((0, &SCALES[0]));
    (index as i32 + min, *scale)
}

/// 一块屏在桌面上的位置（像素），右边和下边不含在内。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Area {
    pub fn new(left: i32, top: i32, width: i32, height: i32) -> Self {
        Self {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    /// 两块屏共用一段边，或者叠在一起；只碰到一个角不算。
    fn joins(&self, other: &Self) -> bool {
        let across = self.right.min(other.right) - self.left.max(other.left);
        let down = self.bottom.min(other.bottom) - self.top.max(other.top);
        across >= 0 && down >= 0 && (across, down) != (0, 0)
    }
}

/// 几块屏合起来占的范围。
pub fn bounds(screens: &[Area]) -> Option<Area> {
    screens.iter().copied().reduce(|a, b| Area {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    })
}

/// 手机屏放在哪：和现有的屏只碰一个角，鼠标沿着边走不会滑进去。
/// `away_from_right` 是另一台电脑在右边，那就先挑左边的角：朝它推的时候最容易斜着蹭进角上那块屏。
pub fn corner(screens: &[Area], size: (i32, i32), away_from_right: bool) -> (i32, i32) {
    let (width, height) = size;
    let mut spots: Vec<Area> = screens
        .iter()
        .flat_map(|screen| {
            [
                (screen.left - width, screen.bottom),
                (screen.left - width, screen.top - height),
                (screen.right, screen.bottom),
                (screen.right, screen.top - height),
            ]
        })
        .map(|(left, top)| Area::new(left, top, width, height))
        .filter(|spot| !screens.iter().any(|screen| spot.joins(screen)))
        .collect();
    // 先看左右，再要靠下的：上面的角常有关闭按钮
    spots.sort_by_key(|spot| {
        let side = if away_from_right {
            spot.left
        } else {
            -spot.left
        };
        (side, -spot.top)
    });
    spots.first().map_or((0, 0), |spot| (spot.left, spot.top))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    const PRO_MAX: Phone = Phone {
        screen: (1320, 2868),
        points: Some(440),
        native_ratio: false,
    };

    #[test]
    fn 默认尺寸和_mac_版一样() {
        // Mac 上 iPhone 17 Pro Max 默认是 540×950 点
        assert_eq!(stops(&PRO_MAX)[0], (540, 950));
        assert_eq!(modes()[0], (1080, 1900), "装好以后就是这个尺寸");
    }

    #[test]
    fn 每台手机能选的尺寸驱动都列了() {
        let listed = modes();
        let phones = [
            PRO_MAX,
            // 安卓：没有逻辑宽度
            Phone {
                screen: (1080, 2400),
                points: None,
                native_ratio: false,
            },
            Phone {
                screen: (1080, 2460),
                points: None,
                native_ratio: false,
            },
            // 折叠屏内屏接近方的
            Phone {
                screen: (1968, 2184),
                points: None,
                native_ratio: false,
            },
            Phone {
                screen: (1878, 2670),
                points: Some(669),
                native_ratio: true,
            },
            // 比例出格的夹回来
            Phone {
                screen: (1080, 3240),
                points: None,
                native_ratio: true,
            },
            Phone {
                screen: (1000, 1000),
                points: None,
                native_ratio: false,
            },
            // 名单坏了
            Phone {
                screen: (0, 0),
                points: None,
                native_ratio: false,
            },
        ];
        for phone in phones {
            let stops = stops(&phone);
            assert!(!stops.is_empty(), "{phone:?}");
            for (width, height) in stops {
                assert!(height >= MIN_HEIGHT, "{phone:?} {width}×{height}");
                let pixels = (width * SCALE, height * SCALE);
                assert!(listed.contains(&pixels), "{phone:?} {pixels:?}");
            }
        }
    }

    #[test]
    fn 比例和手机最多差半档() {
        for height in (2000..=3200).step_by(7) {
            let phone = Phone {
                screen: (1320, height),
                points: Some(440),
                native_ratio: false,
            };
            let wanted = f64::from(height) / 1320.0 - 182.0 / 440.0;
            let (width, height) = stops(&phone)[0];
            let got = f64::from(height) / f64::from(width);
            assert!((got - wanted).abs() < 0.012, "想要 {wanted}，得到 {got}");
        }
    }

    #[test]
    fn 尺寸不重复且都是偶数() {
        let modes = modes();
        let mut unique = modes.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), modes.len());
        assert!(modes.iter().all(|(w, h)| w % 2 == 0 && h % 2 == 0));
        assert!(modes.len() < 512, "驱动要逐个交给 Windows：{}", modes.len());
    }

    #[test]
    fn 设置文件列出全部尺寸并用自己的身份() {
        let xml = settings_xml();
        assert_eq!(xml.matches("<resolution>").count(), modes().len());
        assert_eq!(
            xml.matches("<refresh_rate>60</refresh_rate>").count(),
            modes().len()
        );
        let first = xml.find("<width>").unwrap();
        assert!(xml[first..].starts_with("<width>1080</width><height>1900</height>"));
        for wanted in [
            "<count>1</count>",
            "<CustomEdid>true</CustomEdid>",
            "<PreventSpoof>true</PreventSpoof>",
        ] {
            assert!(xml.contains(wanted), "{wanted}");
        }
        // 每个开始标记都有对应的结束标记
        assert_eq!(xml.matches('<').count(), xml.matches('>').count());
        assert_eq!(xml.matches("</").count() * 2, xml.matches('<').count() - 1);
    }

    #[test]
    fn 身份能被_windows_认出来() {
        let edid = edid();
        assert_eq!(
            edid.iter().fold(0u8, |sum, b| sum.wrapping_add(*b)),
            0,
            "校验和"
        );
        // 照 Windows 的办法拼出编号
        let maker = u16::from_be_bytes([edid[8], edid[9]]);
        let letter = |shift: u16| char::from(b'A' - 1 + (maker >> shift & 0x1f) as u8);
        let product = u16::from_le_bytes([edid[10], edid[11]]);
        let id = format!("{}{}{}{product:04X}", letter(10), letter(5), letter(0));
        assert_eq!(id, MONITOR_ID);
        assert_eq!(&edid[95..108], b"Phone Screen\n");
        // 首选时序就是默认尺寸
        let long = |low: usize, high: usize| u32::from(edid[low]) | u32::from(edid[high] >> 4) << 8;
        assert_eq!((long(56, 58), long(59, 61)), (1080, 1900));
        let clock = u32::from(u16::from_le_bytes([edid[54], edid[55]])) * 10_000;
        let hz = f64::from(clock) / f64::from((1080 + 160) * (1900 + 40));
        assert!((hz - 60.0).abs() < 0.1, "{hz}");
    }

    #[test]
    fn 手机屏只碰一个角() {
        let layouts: [&[Area]; 5] = [
            &[Area::new(0, 0, 1920, 1080)],
            // 左边一块竖着的，比主屏高
            &[
                Area::new(0, 0, 2880, 1800),
                Area::new(-1600, -965, 1600, 2560),
            ],
            // 三块一样高，横着排
            &[
                Area::new(0, 0, 1920, 1080),
                Area::new(1920, 0, 1920, 1080),
                Area::new(-1920, 0, 1920, 1080),
            ],
            // 上下排
            &[Area::new(0, 0, 1920, 1080), Area::new(0, -1080, 1920, 1080)],
            // 错开的
            &[
                Area::new(0, 0, 1920, 1080),
                Area::new(1920, 540, 1280, 1024),
            ],
        ];
        for screens in layouts {
            for away in [true, false] {
                let (left, top) = corner(screens, (1080, 1900), away);
                let phone = Area::new(left, top, 1080, 1900);
                assert!(
                    !screens.iter().any(|s| phone.joins(s)),
                    "{screens:?} {phone:?}"
                );
                let touching = screens.iter().filter(|s| {
                    phone.left <= s.right
                        && s.left <= phone.right
                        && phone.top <= s.bottom
                        && s.top <= phone.bottom
                });
                assert_ne!(
                    touching.count(),
                    0,
                    "没挨着，Windows 会自己挪：{screens:?} {phone:?}"
                );
                let all = bounds(screens).unwrap();
                if away {
                    assert!(phone.right <= all.left, "{screens:?} {phone:?}");
                } else {
                    assert!(phone.left >= all.right, "{screens:?} {phone:?}");
                }
            }
        }
    }

    #[test]
    fn 缩放换算成和推荐值差几档() {
        // 推荐 300%（第 7 档），最多 350%
        assert_eq!(scale_steps(-7, 1, 200), (-3, 200));
        assert_eq!(scale_steps(-7, 1, 300), (0, 300));
        assert_eq!(scale_steps(-7, 1, 500), (1, 350), "超过就用最大的");
        // 推荐 100%，最多 175%
        assert_eq!(scale_steps(0, 3, 200), (3, 175));
        assert_eq!(scale_steps(0, 0, 200), (0, 100));
        // 范围不对也不越界
        assert_eq!(scale_steps(0, -5, 200), (0, 100));
        assert_eq!(scale_steps(-7, 40, 500), (4, 500));
    }

    #[test]
    fn 没有屏时不出错() {
        assert_eq!(corner(&[], (1080, 1900), true), (0, 0));
        assert_eq!(bounds(&[]), None);
    }
}
