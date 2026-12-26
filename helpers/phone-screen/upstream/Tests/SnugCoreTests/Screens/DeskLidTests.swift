import CoreGraphics
import Testing
@testable import SnugCore

private let second = ScreenID("second")
private let secondSpec = ScreenSpec(name: "Snug 第二块", productID: ScreenSpec.portraitProductID,
                                    serials: [200_100_000, 200_100_001, 200_100_002], maxPixels: ScreenFit.portraitPixels)
/// 内建屏，和另一块别的屏（别家远控建的虚拟屏，或真的显示器）
private let builtinID: DisplayID = 1
private let foreignID: DisplayID = 7
private let retina = ScreenMode(ioModeID: 1, width: 1512, height: 982, pixelWidth: 3024, pixelHeight: 1964, refreshRate: 120)
private let plain = ScreenMode(ioModeID: 2, width: 1920, height: 1080, pixelWidth: 1920, pixelHeight: 1080, refreshRate: 60)

@MainActor
private extension Rig {
    var secondWish: ScreenWish { ScreenWish(id: second, spec: secondSpec, fit: .standard, behavior: .touch) }
    var builtinOn: Bool { displays.others[builtinID] != nil }
    var turnedOn: Int { journal.all.filter { $0 == "builtin 1" }.count }

    /// 合上盖、内建屏还亮着：合盖不休眠、没接显示器时就是这样（#88）
    func closeLid() {
        displays.others[builtinID] = retina
        displays.otherBounds[builtinID] = CGRect(x: 0, y: 0, width: 1512, height: 982)
        displays.builtin = (builtinID, retina)
        displays.lidClosed = true
    }

    func want(_ wishes: [ScreenWish]) async {
        set.setWishes(wishes)
        await set.idle()
    }

    func settle() async {
        set.settleDisplays()
        await set.idle()
    }

    /// 闲置到要熄屏、锁屏：macOS 关掉内建屏，当场就有屏幕变化的回调
    func dim() async {
        displays.others[builtinID] = nil
        await settle()
    }
}

@Suite("合着盖时内建屏被 macOS 关掉就开回来（#88、#92）")
@MainActor
struct DeskLidTests {
    @Test("撤一块、还剩一块：屏照常撤，内建屏随即开回来，再放回窗口")
    func turnsOnAfterRetire() async throws {
        let rig = try Rig()
        rig.closeLid()
        await rig.want([rig.desk.wish, rig.secondWish])
        rig.journal.clear()
        await rig.want([rig.desk.wish])
        #expect(rig.journal.all == ["snapshot", "retire 102", "builtin 1", "restore"])
        #expect(rig.builtinOn)
        #expect(rig.set.state.desks[.phone]?.screen == .ready(101))

        // 每拍都看一眼：亮着就什么都不做
        rig.journal.clear()
        await rig.settle()
        #expect(rig.journal.all.isEmpty)
    }

    @Test("退出 Snug：屏全撤掉，内建屏开回来再退")
    func turnsOnBeforeQuit() async throws {
        let rig = try Rig()
        rig.closeLid()
        await rig.want([rig.desk.wish, rig.secondWish])
        await rig.set.shutdown()
        #expect(rig.journal.all.contains("retire 101"))
        #expect(rig.journal.all.contains("retire 102"))
        #expect(rig.turnedOn == 1)
        #expect(rig.builtinOn)
    }

    @Test("闲置变暗时没了：十来秒后就熄屏，这时不开（开回来马上又没）；熄着时也不开；醒了马上开")
    func turnsOnAtWake() async throws {
        let rig = try Rig()
        rig.closeLid()
        await rig.ready()
        await rig.dim()
        rig.timeline.advance(10)
        await rig.settle()
        rig.displays.asleep = [101]
        rig.timeline.advance(600)
        await rig.settle()
        #expect(rig.turnedOn == 0)

        rig.displays.asleep = []
        await rig.settle()
        #expect(rig.turnedOn == 1)
        #expect(rig.builtinOn)
    }

    @Test("变暗时没了、却没有熄屏（有人接着用）：等过了变暗的时间就开")
    func turnsOnWhenStillAwake() async throws {
        let rig = try Rig()
        rig.closeLid()
        await rig.ready()
        await rig.dim()
        rig.timeline.advance(ScreenSet.dimming - 1)
        await rig.settle()
        #expect(rig.turnedOn == 0)
        rig.timeline.advance(1)
        await rig.settle()
        #expect(rig.turnedOn == 1)
    }

    @Test("没了以后又连上、要加屏：先开回来再记周围的样子，不等")
    func turnsOnBeforeAdding() async throws {
        let rig = try Rig()
        rig.closeLid()
        await rig.ready()
        await rig.dim()
        await rig.want([rig.desk.wish, rig.secondWish])
        #expect(rig.journal.all == ["builtin 1", "snapshot", "create", "restore"])
    }

    @Test("熄着时撤的屏醒了才下线，内建屏那一刻才没：开回来再放回窗口")
    func turnsOnWhenLingeringGoesOffline() async throws {
        let rig = try Rig()
        rig.closeLid()
        await rig.want([rig.desk.wish, rig.secondWish])
        rig.displays.staysOnline = true
        rig.displays.asleep = [builtinID]
        await rig.want([])
        rig.journal.clear()
        await rig.settle()
        #expect(rig.journal.all.isEmpty)

        rig.displays.asleep = []
        rig.displays.goOffline(101)
        rig.displays.goOffline(102)
        await rig.settle()
        #expect(rig.journal.all == ["builtin 1", "restore"])
        #expect(rig.builtinOn)
    }

    @Test("接上了真的显示器：内建屏关掉是正常的合盖模式，不开；之后拔了也不再管")
    func leavesClamshellAlone() async throws {
        let rig = try Rig()
        rig.closeLid()
        await rig.ready()
        rig.displays.others[foreignID] = plain
        rig.displays.monitors = [foreignID]
        await rig.dim()
        rig.displays.others[foreignID] = nil
        rig.timeline.advance(600)
        await rig.settle()
        #expect(rig.turnedOn == 0)
    }

    @Test("还有别家远控建的虚拟屏：不算显示器，照样开回来")
    func turnsOnBesideForeignScreen() async throws {
        let rig = try Rig()
        rig.closeLid()
        rig.displays.others[foreignID] = plain
        await rig.want([rig.desk.wish])
        await rig.want([])
        #expect(rig.turnedOn == 1)
    }

    @Test("开着盖加的屏，合上盖时内建屏随之关掉：是正常的合盖模式，不开")
    func leavesStandardClamshellAlone() async throws {
        let rig = try Rig()
        rig.closeLid()
        rig.displays.lidClosed = false
        await rig.ready()
        rig.displays.lidClosed = true
        await rig.dim()
        rig.timeline.advance(600)
        await rig.settle()
        #expect(rig.turnedOn == 0)
    }

    @Test("中途开过盖：macOS 自己开回来了，之前记的不算；再合上按正常的合盖模式")
    func forgetsOnceLidOpens() async throws {
        let rig = try Rig()
        rig.closeLid()
        await rig.ready()
        await rig.dim()
        rig.displays.lidClosed = false
        rig.displays.others[builtinID] = retina
        await rig.settle()
        rig.displays.lidClosed = true
        await rig.dim()
        rig.timeline.advance(600)
        await rig.settle()
        #expect(rig.turnedOn == 0)
    }

    @Test("屏都撤完、内建屏还亮着：不再管它，之后没了与 Snug 无关")
    func forgetsOnceScreensAreGone() async throws {
        let rig = try Rig()
        rig.closeLid()
        await rig.want([rig.desk.wish])
        await rig.want([])
        await rig.dim()
        rig.timeline.advance(600)
        await rig.settle()
        #expect(rig.turnedOn == 0)
    }

    @Test("开的途中显示器睡着了（锁屏后几秒就熄屏）：不算开不回来，醒了再开")
    func triesAgainAfterFallingAsleep() async throws {
        let rig = try Rig()
        rig.closeLid()
        await rig.want([rig.desk.wish, rig.secondWish])
        rig.displays.onTurnOn = { [unowned displays = rig.displays] in displays.asleep = [101] }
        await rig.want([rig.desk.wish])
        #expect(rig.turnedOn == 1)
        #expect(!rig.builtinOn)

        rig.displays.onTurnOn = nil
        rig.displays.asleep = []
        rig.timeline.advance(600)
        await rig.settle()
        #expect(rig.turnedOn == 2)
        #expect(rig.builtinOn)
    }

    @Test("开不回来：只试这一次，屏照常撤、窗口照常放回")
    func triesOnce() async throws {
        let rig = try Rig()
        rig.closeLid()
        rig.displays.turnOnFails = true
        await rig.want([rig.desk.wish, rig.secondWish])
        rig.journal.clear()
        await rig.want([rig.desk.wish])
        #expect(rig.journal.all == ["snapshot", "retire 102", "builtin 1", "restore"])
        rig.timeline.advance(600)
        await rig.settle()
        #expect(rig.turnedOn == 1)
    }

    @Test("第一次加屏失败、重试才建好：照样记着内建屏")
    func keepsAcrossRetry() async throws {
        let rig = try Rig()
        rig.closeLid()
        rig.displays.failuresLeft = 1
        await rig.want([rig.desk.wish])
        #expect(rig.set.state.desks[.phone]?.screen.display != nil)
        await rig.dim()
        rig.timeline.advance(600)
        await rig.settle()
        #expect(rig.turnedOn == 1)
    }

    @Test("一次撤两块，第一块撤掉内建屏就没了、第二块跳到原点：内建屏上的窗口不算在第二块上，照样放回")
    func restoresWindowsWhenMainJumps() async throws {
        let rig = try Rig()
        rig.closeLid()
        let home = CGRect(x: 100, y: 100, width: 300, height: 400)
        rig.windows.add(finder.key, frame: home, info: finder)
        await rig.want([rig.desk.wish, rig.secondWish])
        rig.displays.onRetire = { [unowned displays = rig.displays, windows = rig.windows] in
            guard let left = displays.bounds(102) else { return }
            displays.nudged[102] = CGVector(dx: -left.minX, dy: -left.minY)
            windows.add(finder.key, frame: home.offsetBy(dx: 200, dy: 0), info: finder)
        }
        await rig.want([])
        #expect(rig.windows.window(finder.key)?.frame == home)
    }

    @Test("远程中撤过屏，远程结束时内建屏正没着：等它回来再写永久配置，不空着写掉")
    func persistsAfterBuiltinReturns() async throws {
        let rig = try Rig()
        rig.closeLid()
        var resident = rig.desk.wish
        resident.prepared = true
        rig.set.setRemote(true)
        await rig.want([resident, rig.secondWish])
        await rig.want([resident])
        rig.journal.clear()
        rig.displays.asleep = [101]
        await rig.dim()
        rig.set.setRemote(false)
        await rig.set.idle()
        #expect(rig.journal.all.isEmpty)

        rig.displays.asleep = []
        rig.timeline.advance(600)
        await rig.settle()
        #expect(rig.journal.all == ["builtin 1", "mode 1 \(retina) 永久"])
    }
}
