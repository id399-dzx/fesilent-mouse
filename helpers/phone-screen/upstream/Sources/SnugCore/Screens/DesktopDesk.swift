// 桌面模式的屏：和一块普通的显示器一样，窗口只挪过来居中，不铺满、不调字号、不换档，可以挪过来好几个。
// 远端的人看不见别的屏、拖不回去，靠资源库里的「还原」放回原处；挪过来的窗口一个一份还原账
// （placed/<屏 id>~<pid>-<窗口号>.json，见 SnugPaths.broughtRecord），撤屏、崩溃后也按账放回
import CoreGraphics
import Foundation

@MainActor
final class DesktopDesk: Desk {
    let core: DeskCore
    /// Snug 挪过来的窗口和它们的账
    private var brought: [WindowKey: PlacedRecord] = [:] {
        didSet { core.mode = .desktop(DeskState.Desktop(brought: Set(brought.keys))) }
    }

    init(id: ScreenID, env: DeskEnvironment) {
        core = DeskCore(id: id, env: env, mode: .desktop(DeskState.Desktop()))
    }

    private var env: DeskEnvironment { core.env }
    private var screens: ScreenSet { core.screens }
    private var windows: any WindowControl { core.windows }

    var held: Set<WindowKey> { Set(brought.keys) }

    /// 「切换」：窗口还在这块屏上（露着，或在这块屏的全屏空间里）就原地提到前面，不挪、不改大小、不退出全屏。
    /// 返回 false：窗口已经不在这块屏上（被挪走、最小化了），交给调用方照「移到此屏幕」移过来。
    /// 屏没好、读不到窗口（关了、App 没响应）写好提示，返回 true
    func focus(_ window: WindowInfo) async -> Bool {
        guard readyDisplay(for: "切换到 \(window.label)") != nil, let bounds = screens.bounds(id) else {
            setNotice(.screenNotReady)
            return true
        }
        guard let look = await core.reach(window) else { return true }
        guard !look.minimized, bounds.contains(CGPoint(x: look.frame.midX, y: look.frame.midY)) else { return false }
        await windows.focus(window.key)
        Log.info("切换到 \(window.label)\(look.fullScreen ? "（全屏）" : "")")
        return true
    }

    /// 把窗口挪到这块屏上居中，大小不超过这块屏；不铺满、不调字号。先记账再动手。
    /// 还记着原处的（挪过来后又最小化、进了全屏）接着用原来那份，从别的屏转过来的用跟过来的那份；挪不过来就按账放回。
    /// zoom 不认：桌面模式不调字号，在问用户的窗口也照样挪过来
    func place(_ window: WindowInfo, zoom: Bool, from handover: Handover?) async {
        guard let area = screens.windowArea(id, withHomeBar: false) else { return setNotice(.screenNotReady) }
        guard var look = await core.reach(window) else { return }
        let kept = handover?.record ?? brought[window.key]
        var record = kept ?? PlacedRecord(
            window: window.key, app: window.app, label: window.label, original: env.originalFrame(look.frame),
            wasFullScreen: look.fullScreen, wasMinimized: look.minimized, bundleID: window.bundleID, title: window.title)
        guard write(record) else { return setNotice(.recordUnwritable) }
        handover?.release()
        brought[window.key] = record
        if look.minimized { await windows.setMinimized(window.key, false) }
        if look.fullScreen {
            await windows.setFullScreen(window.key, false)
            look = await windows.look(window.key) ?? look
            // 退出全屏后的位置才是它平时的位置：放回时回到这里再进全屏
            if kept == nil {
                record.original = env.originalFrame(look.frame)
                write(record)
                brought[window.key] = record
            }
        }
        guard let got = await windows.move(window.key, to: area.centered(look.frame.size)) else {
            let notice = await env.unreachable(window)
            Log.warn("\(window.label) 挪不到屏（\(id)）上（\(DeskCore.reason(notice, gone: "刚关了"))），按账放回")
            brought[window.key] = await core.putBack(record, from: ledger(for: window.key))
            return setNotice(notice)
        }
        await windows.focus(window.key)
        Log.info("\(window.label) 挪到屏（\(id)）：原位 \(record.original.short)，现在 \(got.short)")
    }

    func lend(_ window: WindowKey) -> Handover? {
        guard let record = brought[window] else { return nil }
        return Handover(record: record) { [self] in release(window) }
    }

    /// 这个窗口不归这块屏管了（转到了别的屏、在 Snug 之外关了、被用户挪走了）：销掉它的账，不动窗口
    private func release(_ window: WindowKey) {
        guard brought.removeValue(forKey: window) != nil else { return }
        core.settle(ledger(for: window))
    }

    /// 资源库里的「还原」：按账放回原处。放不回去（App 卡住）就留在屏上、账留着，提示一下，可以再点
    func putBack(_ window: WindowKey) async {
        guard let record = brought[window] else { return }
        brought[window] = await core.putBack(record, from: ledger(for: window))
        if let left = brought[window] { setNotice(.windowUnresponsive(app: left.app)) }
    }

    func returnAll() async {
        for key in brought.keys.sorted(by: Self.order) {
            if let record = brought[key] { brought[key] = await core.putBack(record, from: ledger(for: key)) }
        }
    }

    /// 关了的 putBack 自己销账。这时不按位置判断是不是被用户挪走了：撤之前先设回原主屏，系统会把新主屏上的窗口整体搬回原主屏，
    /// 看上去像挪走了；用户自己挪走的，定期核对时已经销了
    func vacate() async {
        await returnAll()
        brought = [:]
        setNotice(nil)
    }

    /// 档位不归 Snug 管：用户在「显示器」设置里选哪一档就是哪一档
    func matchWidth() async {}
    func recheck() async {}
    func refit() async {}

    /// 挪过来的窗口在 Snug 之外关了（窗口没了，或被 App 收起来了）、或被挪去了别的屏，销掉它的账。关了没有要还的
    /// （大小没改、字号没调），挪走了是用户自己安排好了，不再拽回来。最小化的照旧算在这块屏上；读不到位置（App 一时没响应）的先不动
    func verify() async {
        guard !brought.isEmpty, let bounds = screens.bounds(id) else { return }
        for key in brought.keys.sorted(by: Self.order) {
            guard let record = brought[key] else { continue }
            guard await windows.exists(key) else {
                Log.info("屏（\(id)）上挪过来的 \(record.label)（窗口 \(key.id)）在 Snug 之外关了，不再记着原处")
                release(key)
                continue
            }
            guard let look = await windows.look(key) else {
                // 一次读数分不清收起来和进出全屏的动画末尾（见 TouchDesk.verify），隔过动画再看一次：放走了就不记着原处，误判没法补
                if await windows.withdrawn(key) {
                    await core.timeline.sleep(DeskCore.unshownConfirm)
                    if await windows.withdrawn(key) {
                        Log.info("屏（\(id)）上挪过来的 \(record.label)（窗口 \(key.id)）被 App 收起来了，算在 Snug 之外关了，不再记着原处")
                        release(key)
                    }
                }
                continue
            }
            guard !look.minimized, !bounds.contains(CGPoint(x: look.frame.midX, y: look.frame.midY)) else { continue }
            Log.info("屏（\(id)）上挪过来的 \(record.label) 被挪去了别的屏（\(look.frame.short)），不再拽回来")
            release(key)
        }
    }

    /// 不挪的话会被定期核对当成用户自己挪走、销掉账
    func reclaimSwapped() async {
        guard !brought.isEmpty, let bounds = screens.bounds(id), let area = screens.windowArea(id, withHomeBar: false) else { return }
        for key in brought.keys.sorted(by: Self.order) {
            guard let record = brought[key], let look = await windows.look(key), !look.minimized,
                  !bounds.contains(CGPoint(x: look.frame.midX, y: look.frame.midY)) else { continue }
            Log.info("换主屏时系统把 \(record.label) 换到了别的屏（\(look.frame.short)），挪回屏（\(id)）")
            if await windows.move(key, to: area.centered(look.frame.size)) == nil { Log.warn("\(record.label) 挪不回屏（\(id)）") }
        }
    }

    /// 一个窗口一份账
    private func ledger(for window: WindowKey) -> RestoreRecord<PlacedRecord> {
        RestoreRecord(url: env.paths.broughtRecord(for: id, window: window))
    }

    @discardableResult
    private func write(_ record: PlacedRecord) -> Bool { core.write(record, to: ledger(for: record.window)) }

    /// 挪过来的几个窗口按固定的顺序处理，日志和测试都好对
    private static func order(_ a: WindowKey, _ b: WindowKey) -> Bool { (a.pid, a.id) < (b.pid, b.id) }
}
