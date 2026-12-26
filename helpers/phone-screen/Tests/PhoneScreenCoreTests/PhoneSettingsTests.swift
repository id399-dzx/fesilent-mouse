// 设置怎么报给主程序：分辨率有哪几档、画面适配选了什么
import Foundation
import SnugCore
import Testing
@testable import PhoneScreenCore

/// 只在测试里用的远控
private let uu = RemoteIdentity(logName: "UU", displayName: "UU远程", bundleIDs: ["com.netease.uuremote"],
                                injector: InjectedEventSource(executableName: "UURemoteServer"), viewport: .fullScreen)

struct PhoneSettingsTests {
    private let remotes = FitRemotes([uu], fallback: uu)

    private func settings(_ change: (inout AppConfig) -> Void = { _ in }) -> PhoneSettings {
        var config = PhoneScreenConfig.imported(from: nil)
        change(&config)
        return PhoneSettings(config, remotes: remotes, recordingAllowed: true)
    }

    @Test func 报出型号字号和开关() {
        let result = settings {
            $0.zoomSteps[.phone] = 3
            $0.gestures = false
            $0.screenshot = true
            $0.keepDockOff = true
        }
        #expect(result.device == "iPhone 17 Pro Max")
        #expect(result.zoom == 3)
        #expect(!result.gestures)
        #expect(result.screenshot)
        #expect(result.recordingAllowed)
        #expect(result.dockOff)
        #expect(result.toolbarRoom == true, "没选过就按远控的画面区域，给工具栏留位置")
    }

    @Test func 平板报平板那一档字号() {
        let pad = DeviceChoice(model: "Apple iPad Pro 13 英寸（M5）", screen: DeviceScreen(width: 2064, height: 2752, points: 1032), kind: .tablet)
        let result = settings {
            $0.screens[0].setDevice(pad)
            $0.zoomSteps[.phone] = 4
            $0.zoomSteps[.tablet] = 1
        }
        #expect(result.zoom == 1)
    }

    @Test func 铺满整屏就是不给工具栏留位置() {
        #expect(settings { $0.screens[0].fitRemote = FitChoice.fullScreen.id }.toolbarRoom == false)
        #expect(settings { $0.screens[0].fitRemote = "UU" }.toolbarRoom == true)
        #expect(settings { $0.screens[0].fitRemote = "没听说过的" }.toolbarRoom == true, "认不出的按默认")
    }

    @Test func 原生比例的机型不用选要不要留位置() {
        let duo = DeviceChoice(model: "Apple iPhone Duo 内屏", screen: DeviceScreen(width: 1878, height: 2670, points: 669, usesNativeAspectRatio: true))
        #expect(settings { $0.screens[0].setDevice(duo) }.toolbarRoom == nil)
    }

    @Test func 分辨率从默认的排到最宽且包含最清晰那一档() throws {
        let resolution = try #require(settings().resolution)
        let widths = resolution.stops.map { $0[0] }
        #expect(widths.first == 540)
        #expect(widths == widths.sorted() && Set(widths).count == widths.count, "从小到大，不重复")
        #expect(resolution.width == 540)
        let sharpest = try #require(resolution.sharpest)
        #expect(widths.contains(sharpest))
        // 高跟着宽走，比例不变
        let ratios = resolution.stops.map { Double($0[1]) / Double($0[0]) }
        #expect(ratios.allSatisfy { abs($0 - ratios[0]) < 0.003 })
    }

    /// 主程序把滑块停下的那一档原样发回来，组件存下、再报的必须是同一档，不然滑块会自己跳。
    /// 17 Pro 的「最清晰」是 603，不在 10 点一格的整格上，最容易跳
    @Test(arguments: [DeviceScreen(width: 1320, height: 2868, points: 440), DeviceScreen(width: 1206, height: 2622, points: 402)])
    func 每一档选了以后读回来还是它(screen: DeviceScreen) throws {
        let device = DeviceChoice(model: "Apple 测试机", screen: screen)
        for stop in try #require(settings { $0.screens[0].setDevice(device) }.resolution).stops {
            let chosen = settings {
                $0.screens[0].setDevice(device)
                $0.screens[0].baseWidth = PhoneSettings.stored(width: stop[0], $0.screens[0], remotes: remotes)
            }
            #expect(chosen.resolution?.width == stop[0])
        }
    }

    @Test func 选回默认那一档就不存() {
        let screen = PhoneScreenConfig.imported(from: nil).screens[0]
        #expect(PhoneSettings.stored(width: 540, screen, remotes: remotes) == nil)
        #expect(PhoneSettings.stored(width: 660, screen, remotes: remotes) == 660)
        #expect(PhoneSettings.stored(width: 99_999, screen, remotes: remotes) == settings().resolution?.stops.last?[0], "超出的夹回范围")
    }
}

/// 开关关着时组件没在运行，主程序另跑一次 `--settings <命令>`：改的地方要和组件运行时一样
struct ChangeTests {
    private let remotes = FitRemotes([uu], fallback: uu)
    private let devices: DeviceCatalog

    init() throws {
        devices = try DeviceCatalog(json: Data(#"""
        {"phone": [{"name": "华为", "models": [{"name": "Mate 70 Pro", "screen": [1316, 2832]}]}],
         "tablet": [{"name": "Apple", "models": [{"name": "iPad mini", "screen": [1512, 2316], "points": 756}]}],
         "computer": []}
        """#.utf8))
    }

    private func after(_ commands: Command...) -> PhoneSettings {
        var config = PhoneScreenConfig.imported(from: nil)
        for command in commands { command.change(&config, devices: devices, remotes: remotes) }
        return PhoneSettings(config, remotes: remotes, recordingAllowed: true)
    }

    @Test func 每条命令改的就是那一项() {
        #expect(after(.setZoom(4)).zoom == 4)
        #expect(after(.setZoom(9)).zoom == 4, "超出的夹回范围")
        #expect(after(.setDevice("华为 Mate 70 Pro")).device == "华为 Mate 70 Pro")
        #expect(after(.setResolution(660)).resolution?.width == 660)
        #expect(!after(.setOption(.gestures, false)).gestures)
        #expect(after(.setOption(.screenshot, true)).screenshot)
        #expect(after(.setOption(.dockOff, true)).dockOff)
        #expect(after(.setOption(.toolbarRoom, false)).toolbarRoom == false)
        #expect(after(.setOption(.toolbarRoom, false), .setOption(.toolbarRoom, true)).toolbarRoom == true)
    }

    @Test func 换型号后分辨率回到默认() {
        #expect(after(.setResolution(700), .setDevice("华为 Mate 70 Pro")).resolution?.width == 540)
    }

    @Test func 平板改的是平板那一档字号() {
        #expect(after(.setZoom(4), .setDevice("Apple iPad mini")).zoom == 0, "手机的级数不带过去")
        #expect(after(.setDevice("Apple iPad mini"), .setZoom(3)).zoom == 3)
    }

    @Test func 选回本来就有的那一项不写进文件() {
        var config = PhoneScreenConfig.imported(from: nil)
        let before = config
        for command in [Command.setOption(.toolbarRoom, true), .setResolution(540), .setOption(.gestures, true)] {
            command.change(&config, devices: devices, remotes: remotes)
        }
        #expect(config == before)
    }

    @Test func 没有的型号和不是设置的命令什么都不动() {
        var config = PhoneScreenConfig.imported(from: nil)
        let before = config
        for command in [Command.setDevice("诺基亚 3310"), .quit, .forceQuitConflict, .openHost, .allowRecording] {
            command.change(&config, devices: devices, remotes: remotes)
        }
        #expect(config == before)
    }
}

struct HostTests {
    private func app(_ name: String, installed: Bool, running: Bool) -> StateMessage.Host.Candidate {
        .init(name: name, installed: installed, running: running)
    }

    @Test func 有一家开着就是它() {
        let host = StateMessage.Host.pick([app("UU远程", installed: true, running: false), app("CrossDesk", installed: true, running: true)])
        #expect(host == .init(name: "CrossDesk", state: .running))
    }

    @Test func 装了没开的说名字() {
        let host = StateMessage.Host.pick([app("UU远程", installed: false, running: false), app("CrossDesk", installed: true, running: false)])
        #expect(host == .init(name: "CrossDesk", state: .closed))
    }

    @Test func 一家都没装就推荐第一家() {
        let host = StateMessage.Host.pick([app("UU远程", installed: false, running: false), app("CrossDesk", installed: false, running: false)])
        #expect(host == .init(name: "UU远程", state: .missing))
    }

    @Test func 只有后台进程在也算开着() {
        // 退了主界面、后台还在，手机照样连得进来，不能说它没打开
        #expect(StateMessage.Host.pick([app("UU远程", installed: true, running: true)]).state == .running)
    }
}

struct LastConnectionTests {
    private let file = FileManager.default.temporaryDirectory.appendingPathComponent("last-connection-\(UUID().uuidString).json")
    private let noon = Date(timeIntervalSince1970: 1_798_200_000)

    @Test func 记下手机连进来的时间_下次启动还在() {
        defer { try? FileManager.default.removeItem(at: file) }
        var last = LastConnection(file)
        #expect(last.at == nil)
        last.note(connected: true, now: noon)
        #expect(last.at == noon)
        #expect(LastConnection(file).at == noon)
    }

    @Test func 连着期间不改时间_断开重连才算下一次() {
        defer { try? FileManager.default.removeItem(at: file) }
        var last = LastConnection(file)
        last.note(connected: true, now: noon)
        last.note(connected: true, now: noon + 60)
        #expect(last.at == noon, "一直连着，还是那一次")
        last.note(connected: false, now: noon + 90)
        #expect(last.at == noon, "断开不算连接")
        last.note(connected: true, now: noon + 120)
        #expect(last.at == noon + 120)
    }

    @Test func 文件坏了当没连过且下次照样能记() throws {
        defer { try? FileManager.default.removeItem(at: file) }
        try Data("{坏".utf8).write(to: file)
        var last = LastConnection(file)
        #expect(last.at == nil)
        last.note(connected: true, now: noon)
        #expect(LastConnection(file).at == noon)
        for name in try FileManager.default.contentsOfDirectory(atPath: file.deletingLastPathComponent().path)
        where name.hasPrefix(file.deletingPathExtension().lastPathComponent) {
            try? FileManager.default.removeItem(at: file.deletingLastPathComponent().appendingPathComponent(name))
        }
    }
}
