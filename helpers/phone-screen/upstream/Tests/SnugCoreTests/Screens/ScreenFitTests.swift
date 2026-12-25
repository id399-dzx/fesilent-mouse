import CoreGraphics
import Testing
@testable import SnugCore

private func phone(_ screen: DeviceScreen) -> ScreenFit { ScreenFit(device: screen, kind: .phone, orientation: .portrait, viewport: toolbarViewport) }

@Suite("屏幕适配 ScreenFit")
struct ScreenFitTests {
    /// 基准宽度下的可放区域：950 扣掉菜单栏 25、小横条 28
    private let baseArea = CGSize(width: 540, height: 897)
    private let fit = ScreenFit.standard

    @Test("设计尺寸 540×950：档位 540 到 1080、每 10 点一档、比例都一样")
    func standard() {
        #expect(fit.size(width: 540) == CGSize(width: 540, height: 950))
        #expect(fit.size(width: 1080) == CGSize(width: 1080, height: 1900))
        #expect(fit.widths.first == 540)
        #expect(fit.widths.last == 1080)
        #expect(zip(fit.widths, fit.widths.dropFirst()).allSatisfy { $1 - $0 == 10 })
        for width in fit.widths {
            let size = fit.size(width: width)
            #expect(abs(size.height / size.width - 950.0 / 540) < 0.002)
        }
    }

    @Test("竖屏的像素上限不变（屏幕身份跟着它）：不超过 2:1 的最宽到 1080，更长的按高收窄")
    func maxPixels() {
        #expect(ScreenFit.portraitPixels == CGSize(width: 2160, height: 4320))
        #expect(ScreenFit(ratio: 2).widths.last == 1080)
        #expect(ScreenFit(ratio: 2).size(width: 1080).height * 2 == ScreenFit.portraitPixels.height)
        #expect(ScreenFit(ratio: 2868.0 / 1320).widths.last == 990)
        #expect(ScreenFit(ratio: 3).widths.last == 720)
    }

    @Test("比例 = 手机屏幕的高宽比扣掉远控让出的上下共 182 点；不知道逻辑宽度按 400 点估")
    func ratio() {
        // 20:9 安卓 1080×2400：2.222 - 182/400 = 1.767
        let android = phone(DeviceScreen(width: 1080, height: 2400))
        #expect(abs(android.ratio - (2400.0 / 1080 - 182.0 / 400)) < 1e-9)
        #expect(android.baseWidth == 540)
        #expect(android.size(width: 540) == CGSize(width: 540, height: 954))
        // 只看比例：自己填 9×20 和 1080×2400 一样
        #expect(phone(DeviceScreen(width: 9, height: 20)) == android)
    }

    @Test("#75：同一台手机，比例按适配远控的画面区域算：让出边的扣掉，铺满的按整块屏")
    func viewport() {
        let iPhoneAir = DeviceScreen(width: 1260, height: 2736, points: 420)
        let toolbar = ScreenFit(device: iPhoneAir, kind: .phone, orientation: .portrait, viewport: toolbarViewport)
        let fullScreen = ScreenFit(device: iPhoneAir, kind: .phone, orientation: .portrait, viewport: .fullScreen)
        #expect(abs(toolbar.ratio - 730.0 / 420) < 1e-9)
        #expect(fullScreen.ratio == 2736.0 / 1260)
        #expect(toolbar.baseWidth == fullScreen.baseWidth)
    }

    @Test("#95：17 Pro Max 竖拿铺满整屏，「最清晰」一档 660×1434 点，2 倍正好是屏幕的 1320×2868")
    func nativePortrait() throws {
        let fit = ScreenFit(device: DeviceChoice.standard.screen, kind: .phone, orientation: .portrait, viewport: .fullScreen, width: 660)
        #expect(fit.size(width: fit.baseWidth) == CGSize(width: 660, height: 1434))
        let resolution = try #require(ScreenResolution(device: .standard, orientation: .portrait, viewport: .fullScreen))
        #expect(resolution.sharpest == 660)
        #expect(resolution.range == 540...990)
        // 上限放开前选过更宽的，夹到这一档的头
        #expect(ScreenFit(device: DeviceChoice.standard.screen, kind: .phone, orientation: .portrait, viewport: .fullScreen, width: 1080).baseWidth == 990)
    }

    @Test("竖拿让开顶上传感器那一条：只从比 2:1 长的部分里扣，不长于 2:1 的手机、平板、横拿、原生比例的机型都不扣")
    func portraitCutout() {
        let cutout = RemoteViewport(phoneCutout: 62)
        func ratio(_ screen: DeviceScreen, _ kind: DeviceKind = .phone, _ orientation: Orientation = .portrait) -> Double {
            ScreenFit(device: screen, kind: kind, orientation: orientation, viewport: cutout).ratio
        }
        // 17 Pro Max：956 点高，扣 62
        #expect(abs(ratio(DeviceChoice.standard.screen) - 894.0 / 440) < 1e-9)
        // 18.5:9 扣完不到 2:1：停在 2:1，不比以前短
        #expect(abs(ratio(DeviceScreen(width: 1440, height: 2960)) - 2) < 1e-9)
        // iPhone SE 没有这一条
        #expect(ratio(DeviceScreen(width: 750, height: 1334, points: 375)) == 1334.0 / 750)
        #expect(ratio(DeviceChoice.standard.screen, .phone, .landscape) == 1320.0 / 2868)
        #expect(ratio(DeviceScreen(width: 1640, height: 2360, points: 820), .tablet) == 2360.0 / 1640)
        #expect(ratio(DeviceScreen(width: 1000, height: 2300, points: 400, usesNativeAspectRatio: true)) == 2.3)
    }

    @Test("传感器那一条算在让出的边里：和工具栏同时声明时两样都扣，画面区域也不含它")
    func cutoutBesideToolbar() {
        let both = RemoteViewport(phonePortrait: .init(vertical: 91), phoneCutout: 62)
        let phone = DeviceChoice.standard.screen
        #expect(abs(ScreenFit(device: phone, kind: .phone, orientation: .portrait, viewport: both).ratio - 803.0 / 440) < 1e-9)
        #expect(ScreenFit.area(phone, .phone, .portrait, both) == CGSize(width: 440, height: 803))
    }

    @Test("平板：基准宽度按整块屏算，比例扣掉远控让出的；电脑和原生比例的机型不看画面区域")
    func viewportExceptions() {
        let ipad = DeviceScreen(width: 1640, height: 2360, points: 820)
        let insetTop = RemoteViewport(tabletPortrait: .init(vertical: 44))
        let tablet = ScreenFit(device: ipad, kind: .tablet, orientation: .portrait, viewport: insetTop)
        #expect(abs(tablet.ratio - 1136.0 / 820) < 1e-9)
        #expect(tablet.baseWidth == ScreenFit(device: ipad, kind: .tablet, orientation: .portrait, viewport: .fullScreen).baseWidth)
        let air = DeviceScreen(width: 956, height: 1470, notch: 33)
        #expect(ScreenFit(device: air, kind: .computer, orientation: .landscape, viewport: toolbarViewport)
            == ScreenFit(device: air, kind: .computer, orientation: .landscape, viewport: .fullScreen))
        let duo = DeviceScreen(width: 1878, height: 2670, points: 669, usesNativeAspectRatio: true)
        for orientation in Orientation.allCases {
            #expect(ScreenFit(device: duo, kind: .phone, orientation: orientation, viewport: toolbarViewport)
                == ScreenFit(device: duo, kind: .phone, orientation: orientation, viewport: .fullScreen))
        }
    }

    @Test("矮的屏（16:9 的 iPhone 8）：540 宽时高不到 800、没有 2 倍，基准加宽到够高的一档")
    func shortScreen() {
        let iPhone8 = phone(DeviceScreen(width: 750, height: 1334, points: 375))
        #expect(iPhone8.baseWidth == 620)
        #expect(iPhone8.size(width: 620).height >= 800)
        #expect(iPhone8.size(width: 610).height < 800)
        #expect(iPhone8.widths.first == 620)
        #expect(iPhone8.widths.last == 1080)
    }

    @Test("比例夹在 1 到 3：折叠屏内屏扣完比正方形还方按正方形（基准 800×800）；太长的按 3")
    func clamped() {
        let fold = phone(DeviceScreen(width: 1856, height: 2160))
        #expect(fold.ratio == 1)
        #expect(fold.size(width: fold.baseWidth) == CGSize(width: 800, height: 800))
        let tall = phone(DeviceScreen(width: 9, height: 36))
        #expect(tall.ratio == 3)
        #expect(tall.size(width: 540) == CGSize(width: 540, height: 1620))
    }

    @Test("竖屏手机任何比例的每一档都宽 ≥ 540、高 ≥ 800，也都在像素上限里")
    func everyStepIsHiDPI() {
        for r in stride(from: 0.8, through: 3.2, by: 0.01) {
            let f = ScreenFit(ratio: r)
            #expect(!f.widths.isEmpty)
            for width in f.widths {
                let size = f.size(width: width)
                #expect(size.width >= CGFloat(ScreenFit.minPhoneWidth) && size.height >= CGFloat(ScreenFit.minLongSide))
                #expect(size.width * 2 <= ScreenFit.portraitPixels.width && size.height * 2 <= ScreenFit.portraitPixels.height)
            }
        }
    }

    @Test("别的屏任何比例、任何想要的宽度：每一档都过 2 倍门槛（长边 ≥ 800、短边 ≥ 525），都在这个方向的像素上限里，最宽到基准的 2 倍",
          arguments: Orientation.allCases)
    func everyStepIsHiDPIElsewhere(orientation: Orientation) {
        let ratios = orientation == .portrait ? stride(from: 0.9, through: 3.1, by: 0.01) : stride(from: 0.25, through: 1.05, by: 0.01)
        let pixels = orientation == .portrait ? ScreenFit.portraitPixels : ScreenFit.landscapePixels
        for r in ratios {
            for wanted in [nil, 300, 661, 952, 1470, 2560, 5000] as [Int?] {
                let f = ScreenFit(ratio: r, orientation: orientation, width: wanted)
                #expect(!f.widths.isEmpty)
                #expect(f.widths.last! <= f.baseWidth * 2)
                #expect(doubledLessOne(f.widths).isEmpty, "\(r) \(String(describing: wanted))")
                for width in f.widths {
                    let size = f.size(width: width)
                    #expect(max(size.width, size.height) >= 800 && min(size.width, size.height) >= 525, "\(r) \(width)")
                    #expect((size.width >= size.height) == (orientation == .landscape) || f.ratio == 1)
                    #expect(size.width * 2 <= pixels.width && size.height * 2 <= pixels.height, "\(r) \(width)")
                }
            }
        }
    }

    @Test("不登记某一档 2 倍少 1 点的宽度：iPad 第 9 代横屏基准 871，登记到 1731 为止、没有 1741（有 1741 时 871 的 2 倍列出却不能当桌面用，切过去报 1001）")
    func skipsDoubledLessOne() {
        let ipad9 = DeviceScreen(width: 1620, height: 2160, points: 810)
        let fit = ScreenFit(device: ipad9, kind: .tablet, orientation: .landscape, viewport: toolbarViewport)
        #expect(fit.size(width: fit.baseWidth) == CGSize(width: 871, height: 653))
        #expect(fit.widths.last == 1731)
        #expect(!fit.widths.contains(1741))
        // 分辨率的范围跟着到 1731，存过 1741 的夹回 1731
        let choice = DeviceChoice(model: nil, screen: ipad9, kind: .tablet)
        #expect(ScreenResolution(device: choice, orientation: .landscape, viewport: toolbarViewport)?.range == 871...1731)
        #expect(ScreenFit(device: ipad9, kind: .tablet, orientation: .landscape, viewport: toolbarViewport, width: 1741).baseWidth == 1731)
    }

    @Test("手机横屏：扣掉远控让出的左右共 154 个手机点，取 2 倍门槛里最窄的一档，短边 525")
    func phoneLandscape() {
        let f = ScreenFit(device: DeviceChoice.standard.screen, kind: .phone, orientation: .landscape, viewport: toolbarViewport)
        // 17 Pro Max 横放 956×440 点，扣完 802×440
        #expect(abs(f.ratio - 440.0 / 802) < 1e-9)
        #expect(f.size(width: f.baseWidth) == CGSize(width: 957, height: 525))
        #expect(f.size(width: f.baseWidth - 1).height < 525)
        #expect(f.widths.last == 1907)
    }

    @Test("登记给系统时最宽的在前：第一档比像素上限小太多屏不上线（实测 6144×3840 上限下 2 倍高 1050 像素的不上线；机型库每一条见 bundledFits）")
    func registrationOrder() {
        let landscape = ScreenFit(device: DeviceChoice.standard.screen, kind: .phone, orientation: .landscape, viewport: toolbarViewport)
        #expect(landscape.registrationOrder.first == landscape.widths.last)
        #expect(landscape.registrationOrder == landscape.widths.reversed())
    }

    @Test("平板不扣，横竖都铺满；基准是逻辑分辨率除以 1.24（V10：iPad 第 10 代竖 660×950、横 950×660 上下）")
    func tablet() {
        let ipad = DeviceScreen(width: 1640, height: 2360, points: 820)
        let portrait = ScreenFit(device: ipad, kind: .tablet, orientation: .portrait, viewport: toolbarViewport)
        #expect(portrait.size(width: portrait.baseWidth) == CGSize(width: 661, height: 951))
        let landscape = ScreenFit(device: ipad, kind: .tablet, orientation: .landscape, viewport: toolbarViewport)
        #expect(landscape.size(width: landscape.baseWidth) == CGSize(width: 952, height: 662))
        // 安卓平板不知道逻辑分辨率：短边按 800 点估
        let android = ScreenFit(device: DeviceScreen(width: 2136, height: 3200), kind: .tablet, orientation: .landscape, viewport: toolbarViewport)
        #expect(android.baseWidth == 967)
    }

    @Test("电脑照搬自己的分辨率；有刘海的扣掉顶上那一条（Air 13：1470×956 → 1470×923，一像素对一像素）")
    func computer() {
        let air = ScreenFit(device: DeviceScreen(width: 956, height: 1470, notch: 33), kind: .computer, orientation: .landscape, viewport: toolbarViewport)
        #expect(air.size(width: air.baseWidth) == CGSize(width: 1470, height: 923))
        #expect(air.widths.last == 2940)
        let monitor = ScreenFit(device: DeviceScreen(width: 1080, height: 1920), kind: .computer, orientation: .landscape, viewport: toolbarViewport)
        #expect(monitor.size(width: monitor.baseWidth) == CGSize(width: 1920, height: 1080))
        // 超出像素上限（3072 宽）的按上限，字大一点
        let wide = ScreenFit(device: DeviceScreen(width: 2160, height: 3840), kind: .computer, orientation: .landscape, viewport: toolbarViewport)
        #expect(wide.baseWidth == 3072)
        // 竖着用的显示器
        let tall = ScreenFit(device: DeviceScreen(width: 1080, height: 1920), kind: .computer, orientation: .portrait, viewport: toolbarViewport)
        #expect(tall.size(width: tall.baseWidth) == CGSize(width: 1080, height: 1920))
    }

    @Test("装得下就不换（App 取整差一两点也算装得下）")
    func fits() {
        #expect(fit.width(toFit: baseArea, in: baseArea, at: 540) == 540)
        #expect(fit.width(toFit: CGSize(width: 400, height: 600), in: baseArea, at: 540) == 540)
        #expect(fit.width(toFit: CGSize(width: 542, height: 898), in: baseArea, at: 540) == 540)
    }

    @Test("宽度超了：装得下的最窄一档（系统设置 740、Safari 574、Typeless 988）")
    func wider() {
        #expect(fit.width(toFit: CGSize(width: 740, height: 897), in: baseArea, at: 540) == 740)
        #expect(fit.width(toFit: CGSize(width: 574, height: 897), in: baseArea, at: 540) == 580)
        #expect(fit.width(toFit: CGSize(width: 988, height: 897), in: baseArea, at: 540) == 990)
        // 正好是整档的最小宽度：浮点误差不能让它多进一档
        #expect(fit.width(toFit: CGSize(width: 580, height: 897), in: baseArea, at: 540) == 580)
        #expect(fit.width(toFit: CGSize(width: 850, height: 897), in: baseArea, at: 540) == 850)
    }

    @Test("高度超了：按高度等比换档，宽高比不变（不会又高又窄）")
    func taller() {
        // 540 × 1000 / 897 ≈ 602 → 610；610 那一档可放区域高 1073 - 25 - 32 = 1016，装得下 1000
        #expect(fit.width(toFit: CGSize(width: 540, height: 1000), in: baseArea, at: 540) == 610)
        // 宽高都超：按超得多的那一边
        #expect(fit.width(toFit: CGSize(width: 600, height: 1200), in: baseArea, at: 540) == 730)
    }

    @Test("比最宽一档还宽：用最宽一档")
    func capped() {
        #expect(fit.width(toFit: CGSize(width: 1200, height: 897), in: baseArea, at: 540) == 1080)
        #expect(fit.width(toFit: CGSize(width: 1200, height: 1838), in: CGSize(width: 1080, height: 1838), at: 1080) == 1080)
    }

    @Test("已经在更宽的一档时窗口又变宽了：按这一档的比例往上找")
    func fromWiderStep() {
        #expect(fit.width(toFit: CGSize(width: 800, height: 1242), in: CGSize(width: 740, height: 1242), at: 740) == 800)
    }

    @Test("装得下 sheet 的最窄一档：按各档的可放区域换算（菜单栏不跟着档位变），不按比例估")
    func holding() {
        let panel = CGSize(width: 882, height: 448)
        #expect(fit.width(holding: panel, area: baseArea, at: 540) == 890)
        // 小的 sheet：最窄一档
        #expect(fit.width(holding: CGSize(width: 420, height: 160), area: baseArea, at: 540) == 540)
        // 高度超了：600 那一档可放区域高 1056 - 25 - 31 = 1000，正好装得下（按比例估是 610）
        #expect(fit.width(holding: CGSize(width: 540, height: 1000), area: baseArea, at: 540) == 600)
        // 最宽一档也装不下：用最宽一档
        #expect(fit.width(holding: CGSize(width: 1300, height: 600), area: baseArea, at: 540) == 1080)
    }

    @Test("装得下 sheet 的那一档跟屏停在哪一档无关：停在宽档上算，sheet 变小、收起也换得回来")
    func holdingFromAnyStep() {
        func area(_ width: Int) -> CGSize {
            let screen = fit.size(width: width)
            return CGSize(width: screen.width, height: screen.height - 25 - ScreenFit.homeBarHeight(screen: screen))
        }
        for current in [540, 700, 890, 1080] {
            #expect(fit.width(holding: CGSize(width: 882, height: 448), area: area(current), at: current) == 890)
            #expect(fit.width(holding: CGSize(width: 420, height: 160), area: area(current), at: current) == 540)
            #expect(fit.width(holding: CGSize(width: 540, height: 1000), area: area(current), at: current) == 600)
        }
    }

    @Test("Snug 自己的面板跟着档位放大，按短边算：小横条在手机上一样高，横竖拿着一样大")
    func scale() {
        #expect(ScreenFit.scale(screen: CGSize(width: 540, height: 950)) == 1)
        #expect(ScreenFit.scale(screen: CGSize(width: 1080, height: 1900)) == 2)
        #expect(ScreenFit.scale(screen: CGSize(width: 957, height: 525)) == 525.0 / 540)
        #expect(ScreenFit.homeBarHeight(screen: CGSize(width: 540, height: 950)) == 28)
        #expect(ScreenFit.homeBarHeight(screen: CGSize(width: 1080, height: 1900)) == 56)
        // V10 的 iPad：660 宽时 1.22 倍
        #expect(abs(ScreenFit.scale(screen: CGSize(width: 952, height: 662)) - 1.226) < 0.001)
    }

    @Test("分辨率选了更宽的基准：从它往上登记到它的 2 倍（手机竖屏到 1080 为止），比例不变")
    func chosenWidth() {
        let phone = ScreenFit(device: DeviceChoice.standard.screen, kind: .phone, orientation: .portrait, viewport: toolbarViewport, width: 660)
        #expect(phone.baseWidth == 660)
        #expect(phone.widths.first == 660)
        #expect(phone.widths.last == 1080)
        #expect(phone.ratio == ScreenFit(device: DeviceChoice.standard.screen, kind: .phone, orientation: .portrait, viewport: toolbarViewport).ratio)
        let ipad = DeviceScreen(width: 1640, height: 2360, points: 820)
        let tablet = ScreenFit(device: ipad, kind: .tablet, orientation: .landscape, viewport: toolbarViewport, width: 1180)
        #expect(tablet.baseWidth == 1180)
        #expect(tablet.widths.last == 2360)
        #expect(tablet.ratio == ScreenFit(device: ipad, kind: .tablet, orientation: .landscape, viewport: toolbarViewport).ratio)
    }

    @Test("选的基准出了范围夹回去：不比默认窄，不比默认的最宽一档宽；电脑屏不认")
    func chosenWidthClamped() {
        let screen = DeviceChoice.standard.screen
        #expect(ScreenFit(device: screen, kind: .phone, orientation: .portrait, viewport: toolbarViewport, width: 300).baseWidth == 540)
        #expect(ScreenFit(device: screen, kind: .phone, orientation: .portrait, viewport: toolbarViewport, width: 5000).baseWidth == 1080)
        let ipad = DeviceScreen(width: 1640, height: 2360, points: 820)
        #expect(ScreenFit(device: ipad, kind: .tablet, orientation: .landscape, viewport: toolbarViewport, width: 5000).baseWidth == 1902)
        let air = DeviceScreen(width: 956, height: 1470, notch: 33)
        #expect(ScreenFit(device: air, kind: .computer, orientation: .landscape, viewport: toolbarViewport, width: 2000) == ScreenFit(device: air, kind: .computer, orientation: .landscape, viewport: toolbarViewport))
    }

    @Test("手势翻译的范围：整块屏，阈值按这一档放大")
    func touchRegion() {
        let screen = CGRect(x: 1512, y: 0, width: 1080, height: 1900)
        #expect(TouchRegion(screen: screen) == TouchRegion(frame: screen, scale: 2))
    }
}

/// 恰好是另一档 2 倍少 1 点的宽度
func doubledLessOne(_ widths: [Int]) -> [Int] {
    widths.filter { width in widths.contains { 2 * $0 - 1 == width } }
}
