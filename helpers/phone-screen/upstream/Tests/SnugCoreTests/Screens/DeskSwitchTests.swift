import CoreGraphics
import Testing
@testable import SnugCore

@MainActor
private extension Rig {
    /// 手机屏换成这种模式（配置里拨了开关，ScreenPlan 给的结论变了）
    func switchTo(_ behavior: ScreenBehavior) {
        var wish = desk.wish
        wish.behavior = behavior
        set.setWishes([wish])
    }

    var deskState: DeskState? { self.set.state.desks[.phone] }
    func brought(_ w: WindowInfo) -> PlacedRecord? {
        RestoreRecord<PlacedRecord>(url: paths.broughtRecord(for: .phone, window: w.key)).pending()
    }
}

@Suite("换模式")
@MainActor
struct DeskSwitchTests {
    @Test("触摸换成桌面：屏上的窗口先放回原位、缩回字号，屏回到基准档、账销掉；之后按桌面模式挪过来居中，不铺满、不调字号")
    func touchToDesktop() async throws {
        let rig = try Rig()
        rig.windows.setMinSize(finder.key, width: 740)
        await rig.ready()
        await rig.pull(finder)
        #expect(rig.displays.widths[101] == 740)
        rig.switchTo(.desktop)
        #expect(rig.deskState?.work == .switching(to: .desktop))
        await rig.set.idle()
        #expect(rig.windows.window(finder.key)?.frame == finderHome)
        #expect(rig.displays.widths[101] == ScreenFit.standard.baseWidth)
        #expect(rig.record == nil)
        #expect(rig.deskState?.mode == .desktop(DeskState.Desktop()))
        #expect(rig.deskState?.work == nil)

        rig.set.pull(ghostty, on: .phone)
        await rig.set.idle()
        let area = try #require(rig.displays.windowArea(101, withHomeBar: false))
        #expect(rig.windows.window(ghostty.key)?.frame == area.centered(ghosttyHome.size))
        #expect(rig.windows.window(ghostty.key)?.zoom == 0)
        #expect(rig.brought(ghostty)?.original == ghosttyHome)
        #expect(rig.deskState?.desktop?.brought == [ghostty.key])
    }

    @Test("桌面换成触摸：挪过来的窗口都按各自的账放回原处、账销掉；之后放上来的铺满、放大字号")
    func desktopToTouch() async throws {
        let rig = try Rig()
        rig.switchTo(.desktop)
        await rig.set.idle()
        rig.set.pull(ghostty, on: .phone)
        rig.set.pull(finder, on: .phone)
        await rig.set.idle()
        rig.switchTo(.touch)
        #expect(rig.deskState?.work == .switching(to: .touch))
        await rig.set.idle()
        #expect(rig.windows.window(ghostty.key)?.frame == ghosttyHome)
        #expect(rig.windows.window(finder.key)?.frame == finderHome)
        #expect(rig.brought(ghostty) == nil)
        #expect(rig.brought(finder) == nil)
        #expect(rig.deskState?.mode == .touch(DeskState.Touch()))

        await rig.pull(ghostty)
        #expect(rig.windows.window(ghostty.key)?.frame == phoneArea)
        #expect(rig.windows.window(ghostty.key)?.zoom == 2)
        #expect(rig.deskState?.touch?.placed?.window == ghostty)
    }

    @Test("桌面模式下用户在「显示器」设置里换了档，再换回触摸：屏回到基准档，露着的资源库照常大小")
    func backToTouchResetsWidth() async throws {
        let rig = try Rig()
        rig.switchTo(.desktop)
        await rig.set.idle()
        await rig.displays.setWidth(101, 740)
        rig.switchTo(.touch)
        await rig.set.idle()
        #expect(rig.displays.widths[101] == ScreenFit.standard.baseWidth)
        #expect(rig.deskState?.touch?.listVisible == true)
    }

    @Test("拨过去又马上拨回来（还没轮到换）：不换，屏上的窗口照旧放着，「正在切换」收掉")
    func switchBackBeforeRun() async throws {
        let rig = try Rig()
        await rig.ready()
        await rig.pull(ghostty)
        rig.journal.clear()
        rig.switchTo(.desktop)
        rig.switchTo(.touch)
        #expect(rig.deskState?.work == nil)
        await rig.set.idle()
        #expect(rig.journal.all.isEmpty)
        #expect(rig.deskState?.touch?.placed?.window == ghostty)
        #expect(rig.record?.window == ghostty.key)
    }

    @Test("换的途中又拨回来（窗口已放回、还没换成另一种）：不换，也不白换一趟再换回来；「正在切换」收掉，之后放上来照常铺满")
    func switchBackDuringSwitch() async throws {
        let rig = try Rig()
        await rig.ready()
        await rig.pull(ghostty)
        // 放回窗口、回到基准档之后（「正在切换」收掉的那一下），还没换成桌面模式的 Desk 之前拨回触摸
        var armed = true
        var switchedBack = false
        rig.desk.onChange = { state in
            if state.work == .switching(to: .touch) { switchedBack = true }
            guard armed, state.work == nil else { return }
            armed = false
            rig.switchTo(.touch)
        }
        rig.switchTo(.desktop)
        await rig.set.idle()
        #expect(!armed)
        #expect(!switchedBack)
        #expect(rig.deskState?.behavior == .touch)
        #expect(rig.deskState?.work == nil)
        #expect(rig.deskState?.touch?.placed == nil)
        #expect(rig.windows.window(ghostty.key)?.frame == ghosttyHome)
        #expect(rig.record == nil)

        await rig.pull(ghostty)
        #expect(rig.windows.window(ghostty.key)?.frame == phoneArea)
    }

    @Test("换模式时窗口放不回去（App 卡住）：照样换，账留着；下次启动按账放回")
    func stuckWindowKeepsRecord() async throws {
        let tmp = try TempDir()
        do {
            let rig = try Rig(dataDirectory: tmp.url)
            await rig.ready()
            await rig.pull(ghostty)
            rig.windows.refuseMoves { _, _ in true }
            rig.switchTo(.desktop)
            await rig.set.idle()
            #expect(rig.deskState?.behavior == .desktop)
            #expect(rig.record?.window == ghostty.key)
        }
        let rig = try Rig(dataDirectory: tmp.url)
        rig.windows.setFrame(ghostty.key, phoneArea)
        rig.set.recover()
        await rig.set.idle()
        #expect(rig.windows.window(ghostty.key)?.frame == ghosttyHome)
        #expect(rig.record == nil)
    }

    @Test("模式和设备无关：电脑屏用触摸模式，放上来照样铺满、按平板那一档放大字号，列表收起")
    func touchOnComputer() async throws {
        let rig = try Rig()
        rig.desk.setDefaultZoom(1, for: .tablet)
        let mac = ScreenFit(device: DeviceScreen(width: 956, height: 1470), kind: .computer, orientation: .landscape, viewport: toolbarViewport)
        rig.set.setWishes([ScreenWish(id: .phone, spec: rig.desk.wish.spec, fit: mac, behavior: .touch, zoomGroup: DeviceKind.computer.zoomGroup)])
        await rig.set.idle()
        rig.set.pull(ghostty, on: .phone)
        await rig.set.idle()
        let area = try #require(rig.displays.windowArea(101, withHomeBar: true))
        #expect(area.width > area.height)
        #expect(rig.windows.window(ghostty.key)?.frame == area)
        #expect(rig.windows.window(ghostty.key)?.zoom == 1)
        #expect(rig.deskState?.touch?.listVisible == false)
    }

    @Test("换模式时还在等 App 的新窗口：不再等，马上换")
    func abandonsOpening() async throws {
        let rig = try Rig()
        await rig.ready()
        let started = rig.timeline.now
        // 冷启动 60 秒后才出窗口的 App：不换模式的话要等满 30 秒才算完
        let chat = AppInfo(bundleID: "com.openai.codex", name: "ChatGPT", path: "/Applications/ChatGPT.app")
        rig.apps.willSpawn(chat, .init(id: 30, frame: CGRect(x: 0, y: 33, width: 1512, height: 886), delay: 60))
        rig.desk.open(chat)
        rig.switchTo(.desktop)
        await rig.set.idle()
        #expect(rig.deskState?.behavior == .desktop)
        #expect(rig.deskState?.notice == nil)
        #expect(rig.timeline.now - started < DeskSet.windowWait)
    }
}
