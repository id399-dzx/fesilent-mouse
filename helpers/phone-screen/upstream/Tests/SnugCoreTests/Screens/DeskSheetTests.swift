import CoreGraphics
import Testing
@testable import SnugCore

/// 系统的打开、存储面板：最窄 882 点，比手机竖屏宽（macOS 27 实测 minSize 882×230）
private let openPanel = CGSize(width: 882, height: 448)

@Suite("一块屏的调度：窗口上挂着的 sheet（#89）")
@MainActor
struct DeskSheetTests {
    func verify(_ rig: Rig) async {
        rig.desk.verifyPlacement()
        await rig.desk.idle()
    }

    @Test("挂上比屏宽的 sheet：核对时换到装得下它的一档、重新铺满；sheet 收起后换回窗口那一档")
    func widensForSheet() async throws {
        let rig = try Rig()
        await rig.ready()
        await rig.pull(finder)
        rig.windows.attachSheet(finder.key, openPanel)
        rig.journal.clear()
        await verify(rig)
        let wide = FakeDisplays.area(width: 890)
        #expect(rig.journal.all == ["width 101 890", "move 8 \(wide.short) ✎"])
        #expect(rig.windows.window(finder.key)?.frame == wide)

        // sheet 还挂着：之后核对、换档复查都不再白挪
        rig.journal.clear()
        await verify(rig)
        rig.desk.displaysChanged()
        await rig.desk.idle()
        #expect(rig.journal.all.isEmpty)

        rig.windows.detachSheet(finder.key)
        await verify(rig)
        #expect(rig.journal.all == ["width 101 540", "move 8 \(phoneArea.short) ✎"])
        #expect(rig.windows.window(finder.key)?.frame == phoneArea)
    }

    @Test("放上来时已经挂着 sheet：直接换到装得下它的一档铺，不先按基准宽度铺一遍")
    func placeWithSheet() async throws {
        let rig = try Rig()
        await rig.ready()
        rig.windows.attachSheet(finder.key, openPanel)
        await rig.pull(finder)
        let wide = FakeDisplays.area(width: 890)
        #expect(rig.displays.widths[101] == 890)
        #expect(rig.windows.window(finder.key)?.frame == wide)
        #expect(!rig.journal.all.contains("move 8 \(phoneArea.short) ✎"))
        rig.journal.clear()
        await verify(rig)
        #expect(rig.journal.all.isEmpty)
    }

    @Test("sheet 换成小的（答完面板又弹「要替换吗」）：换回装得下它的一档，不停在宽档上")
    func shrinkingSheet() async throws {
        let rig = try Rig()
        await rig.ready()
        await rig.pull(finder)
        rig.windows.attachSheet(finder.key, openPanel)
        await verify(rig)
        rig.windows.attachSheet(finder.key, CGSize(width: 420, height: 160))
        rig.journal.clear()
        await verify(rig)
        #expect(rig.journal.all == ["width 101 540", "move 8 \(phoneArea.short) ✎"])
    }

    @Test("App 一时没响应：读不到就不动，不当成 sheet 收起了；恢复后再跟")
    func unresponsiveApp() async throws {
        let rig = try Rig()
        await rig.ready()
        await rig.pull(finder)
        rig.windows.attachSheet(finder.key, openPanel)
        await verify(rig)
        rig.windows.block()
        rig.windows.detachSheet(finder.key)
        rig.journal.clear()
        await verify(rig)
        #expect(rig.journal.all.isEmpty)
        #expect(rig.displays.widths[101] == 890)
        rig.windows.block(false)
        await verify(rig)
        #expect(rig.displays.widths[101] == 540)
    }

    @Test("窗口自己就比 sheet 宽（App 限定了 900 的最小宽度）：sheet 挂上、收起都不换档")
    func windowWiderThanSheet() async throws {
        let rig = try Rig()
        rig.windows.setMinSize(finder.key, width: 900)
        await rig.ready()
        await rig.pull(finder)
        #expect(rig.displays.widths[101] == 900)
        rig.windows.attachSheet(finder.key, openPanel)
        rig.journal.clear()
        await verify(rig)
        rig.windows.detachSheet(finder.key)
        await verify(rig)
        #expect(rig.journal.all.isEmpty)
    }

    @Test("sheet 装得下（「要存储吗」）：不换档、不挪窗口")
    func fittingSheet() async throws {
        let rig = try Rig()
        await rig.ready()
        await rig.pull(finder)
        rig.windows.attachSheet(finder.key, CGSize(width: 420, height: 160))
        rig.journal.clear()
        await verify(rig)
        #expect(rig.journal.all.isEmpty)
    }

    @Test("App 限定了最小宽度（740）又挂上 sheet：换到装得下 sheet 的一档，收起后回到 740，不回基准宽度")
    func sheetOverMinimumWidth() async throws {
        let rig = try Rig()
        rig.windows.setMinSize(finder.key, width: 740)
        await rig.ready()
        await rig.pull(finder)
        rig.windows.attachSheet(finder.key, openPanel)
        await verify(rig)
        #expect(rig.displays.widths[101] == 890)
        rig.windows.detachSheet(finder.key)
        await verify(rig)
        #expect(rig.displays.widths[101] == 740)
        #expect(rig.windows.window(finder.key)?.frame == FakeDisplays.area(width: 740))
    }

    @Test("sheet 比最宽一档还宽（用户在大屏上拉大过面板）：用最宽一档")
    func sheetWiderThanLadder() async throws {
        let rig = try Rig()
        await rig.ready()
        await rig.pull(finder)
        rig.windows.attachSheet(finder.key, CGSize(width: 1300, height: 600))
        await verify(rig)
        #expect(rig.displays.widths[101] == 1080)
        #expect(rig.windows.window(finder.key)?.frame == FakeDisplays.area(width: 1080))
        rig.journal.clear()
        await verify(rig)
        #expect(rig.journal.all.isEmpty)
    }

    @Test("露着列表时不管 sheet；回到窗口时按此刻挂没挂着选档：挂着就直接换到装得下它的一档")
    func revealWithSheet() async throws {
        let rig = try Rig()
        await rig.ready()
        await rig.pull(finder)
        rig.desk.showList()
        await rig.desk.idle()
        rig.windows.attachSheet(finder.key, openPanel)
        rig.journal.clear()
        await verify(rig)
        #expect(rig.journal.all.isEmpty)

        rig.desk.returnToPlaced()
        await rig.desk.idle()
        let wide = FakeDisplays.area(width: 890)
        #expect(rig.journal.all == ["width 101 890", "move 8 \(wide.short) ✎", "focus 8"])
    }

    @Test("sheet 在露着列表时收起了：回到窗口用它自己那一档，不按收起前的 sheet 换宽")
    func revealAfterSheetClosed() async throws {
        let rig = try Rig()
        await rig.ready()
        await rig.pull(finder)
        rig.windows.attachSheet(finder.key, openPanel)
        await verify(rig)
        rig.desk.showList()
        await rig.desk.idle()
        rig.windows.detachSheet(finder.key)
        rig.journal.clear()
        rig.desk.returnToPlaced()
        await rig.desk.idle()
        #expect(!rig.journal.all.contains("width 101 890"))
        #expect(rig.displays.widths[101] == 540)
        #expect(rig.windows.window(finder.key)?.frame == phoneArea)
    }

    @Test("换了比例：sheet 要的档当场按新比例的档位重新算，不先按新的基准宽度铺一遍")
    func refitWithSheet() async throws {
        let rig = try Rig()
        await rig.ready()
        await rig.pull(finder)
        rig.windows.attachSheet(finder.key, openPanel)
        await verify(rig)
        let iPhone8 = ScreenFit(device: DeviceScreen(width: 750, height: 1334, points: 375), kind: .phone,
                                orientation: .portrait, viewport: toolbarViewport)
        rig.journal.clear()
        rig.desk.setFit(iPhone8)
        await rig.desk.idle()
        #expect(!rig.journal.all.contains("move 8 \(FakeDisplays.area(width: iPhone8.baseWidth, fit: iPhone8).short) ✎"))
        let wanted = try #require(iPhone8.widths.first { $0 >= 882 })
        #expect(rig.displays.widths[101] == wanted)
        #expect(rig.windows.window(finder.key)?.frame == FakeDisplays.area(width: wanted, fit: iPhone8))
    }
}
