// 第一次运行时照搬 Snug 的设置，以及组件自己的设置要守住的条件
import Foundation
import SnugCore
import Testing
@testable import PhoneScreenCore

struct PhoneScreenConfigTests {
    /// 用 Snug 自己的写法做一份设置文件
    private func snug(_ change: (inout AppConfig) -> Void) throws -> Data {
        var config = AppConfig()
        change(&config)
        return try JSONEncoder().encode(config)
    }

    /// 不能用默认那台（.standard）：那样分不出是导入来的还是默认的
    private let phone = DeviceChoice(model: "Apple iPhone 16e", screen: DeviceScreen(width: 1170, height: 2532, points: 390))
    private let pad = DeviceChoice(model: "Apple iPad Pro 13 英寸（M5）", screen: DeviceScreen(width: 2064, height: 2752, points: 1032), kind: .tablet)
    private let air = DeviceChoice(model: "Apple MacBook Air 13 英寸（M4）", screen: DeviceScreen(width: 956, height: 1470), kind: .computer)

    private func screen(_ id: String, _ device: DeviceChoice, _ orientation: Orientation = .portrait, enabled: Bool = true) -> ScreenConfig {
        ScreenConfig(id: ScreenID(id), orientation: orientation, device: device, enabled: enabled, name: "Snug \(id)", serials: [200_100_000])
    }

    /// 不管从哪来，结果都得是一块能用的触摸屏
    private func expectOneTouchScreen(_ config: AppConfig) throws -> ScreenConfig {
        #expect(config.screens.count == 1)
        let screen = try #require(config.screens.first)
        #expect(screen.enabled)
        #expect(screen.name == "手机屏")
        #expect(screen.id == .phone)
        #expect(screen.device.kind.isTouch)
        #expect(ScreenPlan.behavior(of: screen) == .touch)
        #expect(screen.serials == [190_000_108, 190_000_118, 190_000_128])
        return screen
    }

    @Test func 导入沿用型号分辨率字号和置顶() throws {
        let data = try snug {
            $0.screens = [screen("phone", phone)]
            $0.screens[0].baseWidth = 600
            $0.screens[0].fitRemote = "full"
            $0.zoomSteps[.phone] = 4
            $0.zoomSteps[.tablet] = 2
            $0.pinnedApps = ["com.apple.Safari", "com.mitchellh.ghostty"]
        }
        let config = PhoneScreenConfig.imported(from: data)
        let result = try expectOneTouchScreen(config)
        #expect(result.device == phone)
        #expect(result.baseWidth == 600)
        #expect(result.fitRemote == "full")
        #expect(config.zoomSteps[.phone] == 4)
        #expect(config.zoomSteps[.tablet] == 2)
        #expect(config.pinnedApps == ["com.apple.Safari", "com.mitchellh.ghostty"])
    }

    @Test func 导入平板也能用() throws {
        let data = try snug { $0.screens = [screen("a", pad, .landscape)] }
        let result = try expectOneTouchScreen(PhoneScreenConfig.imported(from: data))
        #expect(result.device == pad)
        #expect(result.orientation == .landscape)
    }

    @Test func 桌面模式改成触摸() throws {
        let data = try snug {
            $0.screens = [screen("phone", phone)]
            $0.screens[0].behavior = .desktop
        }
        #expect(try expectOneTouchScreen(PhoneScreenConfig.imported(from: data)).device == phone)
    }

    @Test func 多块屏只取一块且先取开着的竖屏手机() throws {
        let other = DeviceChoice(model: "华为 Mate 70 Pro", screen: DeviceScreen(width: 1316, height: 2832, points: 390))
        let data = try snug {
            $0.screens = [screen("mac", air, .landscape), screen("pad", pad), screen("off", other, enabled: false), screen("on", phone)]
        }
        #expect(try expectOneTouchScreen(PhoneScreenConfig.imported(from: data)).device == phone)
    }

    @Test func 手机屏关着也沿用它的型号() throws {
        let data = try snug { $0.screens = [screen("off", phone, enabled: false)] }
        #expect(try expectOneTouchScreen(PhoneScreenConfig.imported(from: data)).device == phone)
    }

    @Test func 只有电脑屏时用默认手机() throws {
        let data = try snug { $0.screens = [screen("mac", air, .landscape)] }
        #expect(try expectOneTouchScreen(PhoneScreenConfig.imported(from: data)).device == .standard)
    }

    @Test(arguments: [nil, "", "{", "[]", #"{"screens":[]}"#, #"{"screens":"x"}"#])
    func 没有文件或读不懂时用默认手机(text: String?) throws {
        let config = PhoneScreenConfig.imported(from: text.map { Data($0.utf8) })
        #expect(try expectOneTouchScreen(config).device == .standard)
    }

    @Test func 不带主屏和常驻() throws {
        let data = try snug {
            $0.screens = [screen("phone", phone)]
            $0.mainScreen = ScreenID("phone")
            $0.keepScreensReady = true
        }
        let config = PhoneScreenConfig.imported(from: data)
        #expect(config.mainScreen == nil)
        #expect(!config.keepScreensReady)
    }

    /// 「手机屏」页里有这几个开关：照搬过来，之后每次启动整理设置时也不能丢
    @Test(arguments: [true, false]) func 手势截图和程序坞的开关留得住(on: Bool) throws {
        let data = try snug {
            $0.screens = [screen("phone", phone)]
            $0.gestures = on
            $0.screenshot = on
            $0.keepDockOff = on
        }
        let config = PhoneScreenConfig.imported(from: data)
        #expect(config.gestures == on)
        #expect(config.screenshot == on)
        #expect(config.keepDockOff == on)
        #expect(PhoneScreenConfig.normalized(config) == config)
    }

    @Test func 自己的设置再整理一遍不变() throws {
        let once = PhoneScreenConfig.imported(from: try snug { $0.screens = [screen("phone", phone)]; $0.zoomSteps[.phone] = 3 })
        #expect(PhoneScreenConfig.normalized(once) == once)
    }
}

struct PrepareTests {
    private func folder() throws -> URL {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("phone-screen-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }

    private func load(_ url: URL) throws -> AppConfig { try JSONDecoder().decode(AppConfig.self, from: Data(contentsOf: url)) }

    @Test func 第一次运行写好自己的设置且不碰原来那份() throws {
        let root = try folder(); defer { try? FileManager.default.removeItem(at: root) }
        let source = root.appendingPathComponent("snug.json"), own = root.appendingPathComponent("own/config.json")
        var config = AppConfig()
        config.zoomSteps[.phone] = 3
        try JSONEncoder().encode(config).write(to: source)
        let before = try Data(contentsOf: source)
        #expect(try PhoneScreenConfig.prepare(own, importing: source) == .imported)
        #expect(try load(own).zoomSteps[.phone] == 3)
        #expect(try Data(contentsOf: source) == before)
    }

    @Test func 有自己的设置就不再导入() throws {
        let root = try folder(); defer { try? FileManager.default.removeItem(at: root) }
        let source = root.appendingPathComponent("snug.json"), own = root.appendingPathComponent("config.json")
        var theirs = AppConfig(), ours = PhoneScreenConfig.imported(from: nil)
        theirs.zoomSteps[.phone] = 3
        ours.zoomSteps[.phone] = 2
        try JSONEncoder().encode(theirs).write(to: source)
        try JSONEncoder().encode(ours).write(to: own)
        #expect(try PhoneScreenConfig.prepare(own, importing: source) == .kept)
        #expect(try load(own).zoomSteps[.phone] == 2)
    }

    /// 开关关着时主程序也要显示设置：只看，不写
    @Test func 只看不写() throws {
        let root = try folder(); defer { try? FileManager.default.removeItem(at: root) }
        let source = root.appendingPathComponent("snug.json"), own = root.appendingPathComponent("own/config.json")
        var theirs = AppConfig(), ours = PhoneScreenConfig.imported(from: nil)
        theirs.zoomSteps[.phone] = 3
        ours.zoomSteps[.phone] = 1
        try JSONEncoder().encode(theirs).write(to: source)
        #expect(PhoneScreenConfig.peek(own, importing: source).zoomSteps[.phone] == 3, "还没有自己的，说的是打开以后会照搬的")
        #expect(!FileManager.default.fileExists(atPath: own.path))
        try FileManager.default.createDirectory(at: own.deletingLastPathComponent(), withIntermediateDirectories: true)
        try JSONEncoder().encode(ours).write(to: own)
        #expect(PhoneScreenConfig.peek(own, importing: source).zoomSteps[.phone] == 1)
        try Data("{坏".utf8).write(to: own)
        #expect(PhoneScreenConfig.peek(own, importing: source).zoomSteps[.phone] == 3)
        #expect(try Data(contentsOf: own) == Data("{坏".utf8), "坏文件留给真正启动时处理")
    }

    /// 开关关着时改设置
    @Test func 改一项就存好_别的不动() throws {
        let root = try folder(); defer { try? FileManager.default.removeItem(at: root) }
        let own = root.appendingPathComponent("config.json")
        var ours = PhoneScreenConfig.imported(from: nil)
        ours.zoomSteps[.phone] = 1
        ours.gestures = false
        try JSONEncoder().encode(ours).write(to: own)
        let changed = try PhoneScreenConfig.change(own, importing: root.appendingPathComponent("none.json")) { $0.zoomSteps[.phone] = 3 }
        ours.zoomSteps[.phone] = 3
        #expect(changed == ours)
        #expect(try load(own) == ours, "下次打开用的就是它")
    }

    @Test func 还没有自己的设置就先照搬再改() throws {
        let root = try folder(); defer { try? FileManager.default.removeItem(at: root) }
        let source = root.appendingPathComponent("snug.json"), own = root.appendingPathComponent("own/config.json")
        var theirs = AppConfig()
        theirs.zoomSteps[.phone] = 3
        try JSONEncoder().encode(theirs).write(to: source)
        let before = try Data(contentsOf: source), zoom = Data("{}".utf8)
        try zoom.write(to: root.appendingPathComponent("zoom.json"))
        try PhoneScreenConfig.change(own, importing: source) { $0.screenshot = true }
        #expect(try load(own).zoomSteps[.phone] == 3)
        #expect(try load(own).screenshot)
        #expect(try Data(contentsOf: source) == before, "Snug 的只读不写")
        #expect(try Data(contentsOf: root.appendingPathComponent("own/zoom.json")) == zoom, "等真正打开时已经有自己的设置，就不会再带了")
    }

    @Test func 改了存不进去要报错() throws {
        let root = try folder(); defer { try? FileManager.default.removeItem(at: root) }
        try Data().write(to: root.appendingPathComponent("own"))
        #expect(throws: (any Error).self) {
            try PhoneScreenConfig.change(root.appendingPathComponent("own/config.json"), importing: root.appendingPathComponent("none.json")) { $0.gestures = false }
        }
    }

    @Test func 没有原来的设置时用默认() throws {
        let root = try folder(); defer { try? FileManager.default.removeItem(at: root) }
        let own = root.appendingPathComponent("config.json")
        #expect(try PhoneScreenConfig.prepare(own, importing: root.appendingPathComponent("none.json")) == .fresh)
        #expect(try load(own).screens.first?.name == "手机屏")
    }

    @Test func 每个App记住的字号也带过来() throws {
        let root = try folder(); defer { try? FileManager.default.removeItem(at: root) }
        let source = root.appendingPathComponent("snug/config.json"), own = root.appendingPathComponent("own/config.json")
        try FileManager.default.createDirectory(at: source.deletingLastPathComponent(), withIntermediateDirectories: true)
        try JSONEncoder().encode(AppConfig()).write(to: source)
        let zoom = Data(#"{"remembered":{"com.mitchellh.ghostty":2}}"#.utf8)
        try zoom.write(to: root.appendingPathComponent("snug/zoom.json"))
        #expect(try PhoneScreenConfig.prepare(own, importing: source) == .imported)
        #expect(try Data(contentsOf: root.appendingPathComponent("own/zoom.json")) == zoom)
    }

    @Test func 自己已经记住的字号不被盖掉() throws {
        let root = try folder(); defer { try? FileManager.default.removeItem(at: root) }
        let source = root.appendingPathComponent("snug/config.json"), own = root.appendingPathComponent("own/config.json")
        for name in ["snug", "own"] {
            try FileManager.default.createDirectory(at: root.appendingPathComponent(name), withIntermediateDirectories: true)
            try Data(name.utf8).write(to: root.appendingPathComponent("\(name)/zoom.json"))
        }
        try JSONEncoder().encode(AppConfig()).write(to: source)
        #expect(try PhoneScreenConfig.prepare(own, importing: source) == .imported)
        #expect(try Data(contentsOf: root.appendingPathComponent("own/zoom.json")) == Data("own".utf8))
    }

    @Test func 设置写不进去要报错而不是用回原来的名字() throws {
        let root = try folder(); defer { try? FileManager.default.removeItem(at: root) }
        // 本该是文件夹的位置放着一个文件，目录建不出来
        try Data().write(to: root.appendingPathComponent("own"))
        #expect(throws: (any Error).self) {
            try PhoneScreenConfig.prepare(root.appendingPathComponent("own/config.json"), importing: root.appendingPathComponent("none.json"))
        }
    }

    @Test func 自己的设置坏了先留底再重来() throws {
        let root = try folder(); defer { try? FileManager.default.removeItem(at: root) }
        let own = root.appendingPathComponent("config.json")
        try Data("{坏".utf8).write(to: own)
        #expect(try PhoneScreenConfig.prepare(own, importing: root.appendingPathComponent("none.json")) == .fresh)
        #expect(try load(own).screens.count == 1)
        let names = try FileManager.default.contentsOfDirectory(atPath: root.path)
        #expect(names.contains { $0.hasPrefix("config.corrupt-") })
    }
}

struct PathTests {
    @Test func 路径由主程序指定() {
        let paths = PhoneScreenPaths.resolve(["FESILENT_PHONE_DATA": "/tmp/a", "FESILENT_PHONE_LOG": "/tmp/b/c.log"])
        #expect(paths.config.path == "/tmp/a/config.json")
        #expect(paths.logFile.path == "/tmp/b/c.log")
    }

    @Test func 没指定时用自己的目录不碰原来的() {
        let paths = PhoneScreenPaths.resolve([:])
        #expect(paths.dataDirectory.path.hasSuffix("Library/Application Support/FesilentMouse/phone-screen"))
        #expect(paths.logFile.path.hasSuffix("Library/Logs/FesilentMouse/phone-screen.log"))
        #expect(PhoneScreenPaths.snugConfig.path.hasSuffix("Library/Application Support/Snug/config.json"))
    }
}
