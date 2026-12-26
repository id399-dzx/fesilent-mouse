import CoreGraphics
import Foundation
import SnugCore
import Testing

private func at(_ s: Double) -> Date { Date(timeIntervalSinceReferenceDate: 800_000_000 + s) }

@Suite("远控契约：每家适配器都要过的同一组断言")
struct RemoteContractTests {
    @Test("没人远程、读不到都不算在场，也不带控制端和推流屏", arguments: drivers)
    func absence(driver: any RemoteDriver) {
        for observation in [driver.idle(), driver.unreadable()] {
            #expect(!observation.present)
            #expect(observation.controllers.isEmpty)
            #expect(observation.streamedDisplay == nil)
        }
    }

    @Test("标准时序：连入 → 换控制端 → 断开 → 等待期内重连 → 读不到 → 断开 → 结束，会话变化和别家一样", arguments: drivers)
    func standardSequence(driver: any RemoteDriver) {
        let names: ([String]) -> [String] = { driver.namesControllers ? $0 : [] }
        let script: [(Double, RemoteObservation, [SessionTransition])] = [
            (0, driver.idle(), []),
            (0.5, driver.connected(controllers: ["iPhone"]), [.began(controllers: names(["iPhone"]))]),
            (1, driver.connected(controllers: ["iPad"]), driver.namesControllers ? [.controllersChanged(["iPad"])] : []),
            (1.5, driver.idle(), []),
            (2.6, driver.idle(), [.interrupted]),
            (5, driver.connected(controllers: ["iPad"]), [.resumed(controllers: names(["iPad"]))]),
            (5.5, driver.unreadable(), []),
            (6.6, driver.unreadable(), [.interrupted]),
            (21.7, driver.idle(), [.ended]),
        ]
        var session = RemoteSession()
        for (seconds, observation, expected) in script {
            #expect(session.update([RemoteReading(remote: driver.identity, observation: observation)], now: at(seconds)) == expected,
                    "第 \(seconds) 秒")
        }
    }

    @Test("推流屏：能报的报对，报不了的一直是 nil（不允许跳过不测）", arguments: drivers)
    func streamedDisplay(driver: any RemoteDriver) {
        let observation = driver.streaming(79)
        #expect(observation.present)
        #expect(observation.streamedDisplay == (driver.reportsStreamedDisplay ? 79 : nil))
        if !driver.reportsStreamedDisplay {
            #expect(driver.connected(controllers: ["iPhone"]).streamedDisplay == nil)
        }
    }

    @Test("选不到哪些屏：每次连接时认屏的远控连着时要报（这次连接认屏后才建的 Snug 屏要提示重连，那时就在的不提示），没人连着时不报；随时认屏的一直不报", arguments: drivers)
    func unreachableDisplays(driver: any RemoteDriver) {
        let later = driver.reaching(listed: [1, 367], online: [1, 367, 400])
        let same = driver.reaching(listed: [1, 367], online: [1, 367])
        #expect((later != nil) == (driver.identity.screenDiscovery != .anytime))
        if let later, let same {
            #expect(RemoteReading(remote: driver.identity, observation: later).unseen([367, 400]) == [400])
            #expect(RemoteReading(remote: driver.identity, observation: same).unseen([1, 367]).isEmpty)
        }
        switch driver.identity.screenDiscovery {
        case .anytime:
            for observation in [driver.idle(), driver.unreadable(), driver.connected(controllers: ["iPhone"]), driver.streaming(79)] {
                #expect(observation.unreachableDisplays == nil)
            }
        case .perConnection:
            // 没人连着时不报：下次连上会重新列屏，报了反而在没人远程时提示重连
            #expect(driver.idle().unreachableDisplays == nil && driver.unreadable().unreachableDisplays == nil)
        }
    }

    @Test("注入事件：认它自己注入的进程；本机的事件、Snug 自己的进程、别家远控的注入进程都不认", arguments: drivers)
    func injectedEvents(driver: any RemoteDriver) {
        let injector = driver.identity.injector
        #expect(injector.matches(executablePath: driver.injectorPath))
        #expect(!injector.matches(executablePath: ""))
        #expect(!injector.matches(executablePath: "/System/Library/PrivateFrameworks/SkyLight.framework/Resources/WindowServer"))
        #expect(!injector.matches(executablePath: "/Applications/Snug.app/Contents/MacOS/Snug"))
        for other in drivers where other.identity != driver.identity {
            #expect(!injector.matches(executablePath: other.injectorPath))
        }
    }

    @Test("手势：每家把手机上的点、长按松手、长按拖、单指滑整理完，经共用翻译器，App 收到的合它声明的（默认标准，远控做不到的照实声明）；整理交出的输入合标准语法",
          arguments: drivers, FingerGesture.allCases)
    func gestures(driver: any RemoteDriver, gesture: FingerGesture) {
        let events = driver.touchEvents(gesture)
        var normalizer = driver.identity.normalizer.init()
        var grammar = TouchGrammar()
        var problems: [String] = []
        let check = { (inputs: [TouchInput], synthesized: Bool) in problems += inputs.compactMap { grammar.check($0, synthesized: synthesized) } }
        for event in events {
            while let due = normalizer.deadline, due <= event.time { check(normalizer.tick(at: due), true) }
            let n = normalizer.normalize(event)
            check(n.before, true)
            check(n.current.map { [$0] } ?? [], false)
        }
        while let due = normalizer.deadline { check(normalizer.tick(at: due), true) }
        #expect(problems.isEmpty, "\(problems)")

        let phone = TouchRegion(frame: CGRect(x: 0, y: 0, width: 540, height: 950), scale: 1)
        var pipeline = TouchPipeline(normalizers: [driver.identity.normalizer])
        var commands: [(TouchCommand, PointerEvent.Kind?)] = []
        let take = { (step: TouchStep, kind: PointerEvent.Kind?) in
            commands += step.actions.compactMap { if case .perform(let c, _) = $0 { (c, kind) } else { nil } }
        }
        for event in events {
            while let due = pipeline.deadline, due <= event.time { take(pipeline.tick(at: due, regions: [phone]), nil) }
            take(pipeline.take(event, from: 0, regions: [phone]), event.kind)
        }
        while let due = pipeline.deadline { take(pipeline.tick(at: due, regions: [phone]), nil) }
        let replays = commands.filter { $0.0 == .replayCurrent }
        let clicks = replays.filter { $0.1 == .leftUp }.count, selections = replays.count - clicks
        let rightClicks = commands.filter { if case .rightClick = $0.0 { true } else { false } }.count
        let scrolls = commands.filter { if case .scroll(let s) = $0.0 { s.phase == .began } else { false } }.count
        let got = GestureOutcome(clicks: clicks, rightClicks: rightClicks, selections: selections, scrolls: scrolls)
        #expect(got == driver.outcome(gesture))
    }

    @Test("它自己的 App 不出现在资源库里", arguments: drivers)
    func excludedFromLibrary(driver: any RemoteDriver) {
        let own = InstalledApp(AppInfo(bundleID: driver.appBundleID, name: driver.identity.displayName, path: "/Applications/x.app"), english: "x")
        #expect(AppList.sorted([own], excluding: driver.identity.bundleIDs).isEmpty)
        let running = RunningApp(pid: 1, app: own.app, windows: [])
        #expect(AppList.ordered([running], pins: [], recent: [], frontToBack: [], excluding: driver.identity.bundleIDs).isEmpty)
    }

    @Test("每次观测都带信号快照：写进连入、断开日志，排查误判用", arguments: drivers)
    func evidence(driver: any RemoteDriver) {
        for observation in [driver.idle(), driver.unreadable(), driver.connected(controllers: ["iPhone"]), driver.streaming(79)] {
            #expect(!observation.evidence.isEmpty)
        }
    }

    @Test("画面区域：让出的边不为负，手机、平板横竖拿着都留下大半块屏（让出太多说明量错了）", arguments: drivers)
    func viewport(driver: any RemoteDriver) {
        let held: [(DeviceKind, Orientation, CGSize)] = [
            (.phone, .portrait, CGSize(width: 400, height: 870)), (.phone, .landscape, CGSize(width: 870, height: 400)),
            (.tablet, .portrait, CGSize(width: 820, height: 1180)), (.tablet, .landscape, CGSize(width: 1180, height: 820)),
        ]
        for (kind, orientation, size) in held {
            let insets = driver.identity.viewport.insets(kind, orientation)
            #expect(insets.horizontal >= 0 && insets.vertical >= 0, "\(kind) \(orientation)")
            #expect(size.width - insets.horizontal > size.width / 2 && size.height - insets.vertical > size.height / 2, "\(kind) \(orientation)")
        }
        // 传感器那一条：现有机型都不到 70 点（灵动岛 62）
        #expect((0...70).contains(driver.identity.viewport.phoneCutout))
    }

    @Test("「适配远控」的每一项，机型库每款手机、平板横竖建出的屏都能用：每一档过 2 倍门槛、不超像素上限，第一档够大、屏能上线",
          arguments: drivers.map { FitChoice.remote($0.identity) } + [.fullScreen])
    func catalogFits(choice: FitChoice) throws {
        let catalog = try DeviceCatalog(contentsOf: URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("Assets/device-models.json"))
        for model in catalog.models where model.kind.isTouch {
            for orientation in Orientation.allCases {
                let fit = ScreenFit(device: model.screen, kind: model.kind, orientation: orientation, viewport: choice.viewport)
                let cap = orientation == .portrait ? ScreenFit.portraitPixels : ScreenFit.landscapePixels
                for width in fit.widths {
                    let size = fit.size(width: width)
                    #expect(max(size.width, size.height) >= 800 && min(size.width, size.height) >= 525, "\(model.id) \(orientation) \(width) 宽")
                    #expect(size.width * 2 <= cap.width && size.height * 2 <= cap.height, "\(model.id) \(orientation) \(width) 宽")
                }
                // 第一档的 2 倍高至少是像素上限高的三分之一，不然屏不上线（实测 1120 / 3840 上线、1050 / 3840 不上线）
                let first = try #require(fit.registrationOrder.first)
                #expect(fit.size(width: first).height * 2 >= cap.height / 3, "\(model.id) \(orientation)")
            }
        }
    }

    @Test("身份：日志名、界面名不为空，日志名不含空格（命令行参数、日志解析都靠它），各家不重名")
    func identities() {
        let names = drivers.map { $0.identity.logName.lowercased() }
        #expect(Set(names).count == names.count)
        // 「适配远控」里和各家并排的「铺满整屏」存在同一个字段里，不能重名
        #expect(!drivers.contains { $0.identity.logName == FitChoice.fullScreen.id })
        for driver in drivers {
            #expect(!driver.identity.logName.isEmpty && !driver.identity.logName.contains(" "))
            #expect(!driver.identity.displayName.isEmpty)
        }
    }
}
