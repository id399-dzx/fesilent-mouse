import Foundation
import Testing
@testable import SnugCore

@Suite("策略 ScreenPlan")
struct ScreenPlanTests {
    private let ipad = DeviceChoice(model: "Apple iPad（A16）", screen: DeviceScreen(width: 1640, height: 2360, points: 820), kind: .tablet)
    private let air = DeviceChoice(model: "Apple MacBook Air 13 英寸（M4）", screen: DeviceScreen(width: 956, height: 1470, notch: 33), kind: .computer)
    private let remote = true

    /// 手机竖屏 + iPad 横屏 + 关着的 Air
    private func config() -> AppConfig {
        var c = AppConfig()
        c.addScreen(orientation: .landscape, device: ipad)
        var off = c.addScreen(orientation: .landscape, device: air)!
        off.enabled = false
        c.screens[2] = off
        return c
    }

    @Test("远程中（含重连等待期）：建出所有开着的屏，按列表顺序；关着的不建")
    func enabledScreens() {
        let c = config()
        let wishes = ScreenPlan.wishes(config: c, remotes: fakeFits, remote: remote, trusted: true)
        #expect(wishes.map(\.id) == [.phone, c.screens[1].id])
        #expect(wishes[0].spec == ScreenPlan.spec(of: c.screens[0]))
        #expect(wishes[1].fit == ScreenPlan.fit(of: c.screens[1], remotes: fakeFits))
    }

    @Test("适配远控：选了、还登记着的那家按它；没选或那家不在了按写明的默认那家，和登记顺序无关")
    func fitRemote() {
        var phone = AppConfig().screens[0]
        let fits = FitRemotes([otherRemote, fakeRemote], fallback: fakeRemote)
        #expect(fits.choice(for: phone) == .remote(fakeRemote))
        phone.fitRemote = FitChoice.remote(otherRemote).id
        #expect(fits.choice(for: phone) == .remote(otherRemote))
        #expect(fakeFits.choice(for: phone) == .remote(fakeRemote))
    }

    @Test("适配远控的「铺满整屏」：列在各家后面，不看登记了谁；横竖都按型号的原生比例，哪边都不让（#95）")
    func fitFullScreen() {
        #expect(fakeFits.choices == [.remote(fakeRemote), .fullScreen])
        var phone = AppConfig().screens[0]
        phone.fitRemote = FitChoice.fullScreen.id
        #expect(fakeFits.choice(for: phone) == .fullScreen)
        #expect(ScreenPlan.fit(of: phone, remotes: fakeFits).ratio == 2868.0 / 1320)
        phone.orientation = .landscape
        #expect(ScreenPlan.fit(of: phone, remotes: fakeFits).ratio == 1320.0 / 2868)
    }

    @Test("建屏时各屏按自己的适配远控算比例：同一型号，适配铺满那家的比压工具栏那家的长")
    func wishesFollowFitRemote() throws {
        var c = AppConfig()
        let added = c.addScreen(orientation: .portrait, device: .standard, fitRemote: otherRemote.logName)
        let full = try #require(added)
        let wishes = ScreenPlan.wishes(config: c, remotes: FitRemotes([fakeRemote, otherRemote], fallback: fakeRemote), remote: remote, trusted: true)
        #expect(wishes.map(\.id) == [.phone, full.id])
        #expect(wishes[0].fit.ratio < wishes[1].fit.ratio)
        #expect(wishes[1].fit == ScreenFit(device: DeviceChoice.standard.screen, kind: .phone, orientation: .portrait, viewport: .fullScreen))
    }

    @Test("比例跟不跟适配远控走：手机、平板跟；电脑、原生比例的机型不跟（界面上不给这一项）")
    func adaptsToRemote() {
        let c = config()
        #expect(ScreenPlan.adaptsToRemote(c.screens[0]))
        #expect(ScreenPlan.adaptsToRemote(c.screens[1]))
        #expect(!ScreenPlan.adaptsToRemote(c.screens[2]))
        var duo = c.screens[0]
        duo.device = DeviceChoice(model: "Apple iPhone Duo 内屏", screen: DeviceScreen(width: 1878, height: 2670, points: 669, usesNativeAspectRatio: true))
        #expect(!ScreenPlan.adaptsToRemote(duo))
    }

    @Test("不在远程（没设主屏）、没有辅助功能权限：一块都不要；预览模式不等远程")
    func gates() {
        let c = config()
        #expect(ScreenPlan.wishes(config: c, remotes: fakeFits, remote: false, trusted: true).isEmpty)
        #expect(ScreenPlan.wishes(config: c, remotes: fakeFits, remote: remote, trusted: false).isEmpty)
        #expect(ScreenPlan.wishes(config: c, remotes: fakeFits, remote: false, trusted: true, preview: true).count == 2)
        #expect(ScreenPlan.wishes(config: c, remotes: fakeFits, remote: false, trusted: false, preview: true).isEmpty)
    }

    @Test("提前准备虚拟屏：存盘读回后还开着；没人远程也要所有开着的屏（常驻、不当主屏），远程中一样；没权限一块不要，关掉就不要")
    func screensReadyBeforeConnection() throws {
        var c = config()
        #expect(!c.keepScreensReady)
        c.keepScreensReady = true
        c = try JSONDecoder().decode(AppConfig.self, from: JSONEncoder().encode(c))
        let idle = ScreenPlan.wishes(config: c, remotes: fakeFits, remote: false, trusted: true)
        #expect(idle.map(\.id) == [.phone, c.screens[1].id])
        #expect(idle.map(\.main) == [false, false])
        #expect(idle.allSatisfy { $0.prepared && $0.resident })
        #expect(ScreenPlan.wishes(config: c, remotes: fakeFits, remote: true, trusted: true) == idle)
        #expect(ScreenPlan.wishes(config: c, remotes: fakeFits, remote: false, trusted: false).isEmpty)
        c.keepScreensReady = false
        #expect(ScreenPlan.wishes(config: c, remotes: fakeFits, remote: false, trusted: true).isEmpty)
        // 没开时远程中建的屏不常驻；设为主屏的那块总是常驻
        #expect(ScreenPlan.wishes(config: c, remotes: fakeFits, remote: true, trusted: true).allSatisfy { !$0.resident })
        c.mainScreen = .phone
        #expect(ScreenPlan.wishes(config: c, remotes: fakeFits, remote: true, trusted: true).map(\.resident) == [true, false])
    }

    @Test("预览自测开着提前准备：屏不算提前准备的（远程结束不收拾，开发者正看着）")
    func previewNotPrepared() {
        var c = config()
        c.keepScreensReady = true
        #expect(ScreenPlan.wishes(config: c, remotes: fakeFits, remote: false, trusted: true, preview: true).allSatisfy { !$0.prepared })
    }

    @Test("模式：没拨过开关按类别（手机、平板触摸，电脑桌面）；手势总开关不改模式（翻不翻译由界面层按开关定）")
    func behavior() {
        var c = config()
        c.screens[2].enabled = true
        let on = ScreenPlan.wishes(config: c, remotes: fakeFits, remote: remote, trusted: true)
        c.gestures = false
        #expect(ScreenPlan.wishes(config: c, remotes: fakeFits, remote: remote, trusted: true) == on)
        #expect(on.map(\.behavior) == [.touch, .touch, .desktop])
    }

    @Test("字号按类别分档：手机一档，平板、电脑一档；和模式开关无关")
    func zoomGroup() {
        var c = config()
        c.screens[2].enabled = true
        c.screens[2].behavior = .touch
        #expect(ScreenPlan.wishes(config: c, remotes: fakeFits, remote: remote, trusted: true).map(\.zoomGroup) == [.phone, .tablet, .tablet])
    }

    @Test("模式：拨过开关按开关，和类别、方向无关（手机竖屏当桌面、电脑当触摸都随用户）")
    func chosenBehavior() {
        var c = config()
        c.screens[2].enabled = true
        c.screens[0].behavior = .desktop
        c.screens[2].behavior = .touch
        #expect(ScreenPlan.wishes(config: c, remotes: fakeFits, remote: remote, trusted: true).map(\.behavior) == [.desktop, .touch, .touch])
    }

    @Test("身份按方向：竖屏 0xF0、横屏 0xF1，像素上限跟着方向；迁移来的那块沿用老身份")
    func identity() {
        let c = config()
        let wishes = ScreenPlan.wishes(config: c, remotes: fakeFits, remote: remote, trusted: true)
        #expect(wishes[0].spec.productID == ScreenSpec.portraitProductID)
        #expect(wishes[0].spec.maxPixels == ScreenFit.portraitPixels)
        #expect(wishes[0].spec.serials == [200_000_108, 200_000_118, 200_000_128])
        #expect(wishes[0].spec.name == "Snug 手机屏")
        #expect(wishes[1].spec.productID == ScreenSpec.landscapeProductID)
        #expect(wishes[1].spec.maxPixels == ScreenFit.landscapePixels)
    }

    @Test("设为主屏的那块标出来，最多一块")
    func main() {
        var c = config()
        c.mainScreen = c.screens[1].id
        let wishes = ScreenPlan.wishes(config: c, remotes: fakeFits, remote: remote, trusted: true)
        #expect(wishes.map(\.main) == [false, true])
    }

    @Test("设为主屏的那块常驻：不在远程也要它，别的屏照旧只在远程时要；关着、没有辅助功能权限时不要")
    func persistentMain() {
        var c = config()
        c.mainScreen = c.screens[1].id
        let idle = ScreenPlan.wishes(config: c, remotes: fakeFits, remote: false, trusted: true)
        #expect(idle.map(\.id) == [c.screens[1].id])
        #expect(idle.map(\.main) == [true])
        #expect(ScreenPlan.wishes(config: c, remotes: fakeFits, remote: false, trusted: false).isEmpty)
        c.screens[1].enabled = false
        #expect(ScreenPlan.wishes(config: c, remotes: fakeFits, remote: false, trusted: true).isEmpty)
    }

    @Test("加到上限就不再加；手改配置开了更多块：只建前 4 块")
    func limit() {
        var c = AppConfig()
        for _ in 1..<ScreenConfig.limit { #expect(c.addScreen(orientation: .portrait, device: .standard) != nil) }
        #expect(c.addScreen(orientation: .portrait, device: .standard) == nil)
        c.screens.append(ScreenConfig(id: .make(), orientation: .portrait, device: .standard, enabled: true, name: "手改的", serials: [1]))
        #expect(ScreenPlan.wishes(config: c, remotes: fakeFits, remote: remote, trusted: true).count == ScreenConfig.limit)
    }
}

@Suite("屏幕列表 ScreenConfig")
struct ScreenConfigTests {
    @Test("按型号起名：去掉代际和尺寸；每类设备平常的方向不加后缀，反过来的写明横竖；自己填的、通用分辨率按类别叫")
    func suggestedName() {
        func name(_ model: String?, _ kind: DeviceKind, _ o: Orientation) -> String {
            ScreenConfig.suggestedName(for: DeviceChoice(model: model, screen: DeviceScreen(width: 9, height: 20), kind: kind), orientation: o)
        }
        #expect(name("Apple iPhone 17 Pro Max", .phone, .portrait) == "Snug iPhone 17 Pro Max")
        #expect(name("Apple iPhone 17 Pro Max", .phone, .landscape) == "Snug iPhone 17 Pro Max 横屏")
        #expect(name("Apple iPad（第 10 代）", .tablet, .landscape) == "Snug iPad")
        #expect(name("Apple iPad Pro 11 英寸（M5）", .tablet, .portrait) == "Snug iPad Pro 竖屏")
        #expect(name("Apple MacBook Air 13 英寸（M4）", .computer, .landscape) == "Snug MacBook Air")
        #expect(name("华为 MatePad Pro 13.2 英寸", .tablet, .landscape) == "Snug 华为 MatePad Pro")
        #expect(name("通用 1920 × 1080", .computer, .landscape) == "Snug 电脑")
        #expect(name(nil, .tablet, .landscape) == "Snug 平板")
        #expect(name(nil, .phone, .portrait) == "Snug 手机")
    }
}
