// 一块屏两种模式共用的部分（TouchDesk、DesktopDesk 各带一个）：身份、对外的状态、正在做的事（按号排）、提示，
// 和按账放回窗口。不认模式：账记在哪由模式交进来（触摸一块屏一份，桌面挪过来的窗口一个一份）
import CoreGraphics
import Foundation

@MainActor
final class DeskCore {
    /// 窗口挪好、字号改完后等这么久再动下一步：App 要一点时间认到新的大小
    static let settleDelay: TimeInterval = 0.3
    /// 窗口没显示，隔这么久再看一次才算真的不在：比进出全屏时窗口服务器报它没显示的那段长（实测最长 0.6 秒）
    static let unshownConfirm: TimeInterval = 1

    let id: ScreenID
    let env: DeskEnvironment
    private(set) var state: DeskState {
        didSet { if state != oldValue { onChange?() } }
    }
    var onChange: (() -> Void)?
    /// 这块屏还要不要：不要了（远程结束、关了开关、在手机上退出、换模式）就不再等 App 的新窗口，排在后面的撤屏不能干等
    var wanted = true
    /// 发过几个号、排着没做的号、正在做的事（见 Ticket）
    private var issued = 0
    private var queued: [(ticket: Ticket, work: DeskWork)] = []
    private var running: DeskWork? {
        didSet { showWork() }
    }

    init(id: ScreenID, env: DeskEnvironment, mode: DeskState.Mode) {
        self.id = id
        self.env = env
        state = DeskState(mode: mode)
    }

    var screens: ScreenSet { env.screens }
    var windows: any WindowControl { env.windows }
    var timeline: any Timeline { env.timeline }

    var notice: DeskNotice? {
        get { state.notice }
        set { state.notice = newValue }
    }
    /// 模式自己那部分状态，由带着它的那块 Desk 写
    var mode: DeskState.Mode {
        get { state.mode }
        set { state.mode = newValue }
    }

    /// 屏幕模块里这块屏的状态变了。新屏从干净的提示开始：没屏时轮到的动作（比如盯着的退出排进队的放对话框）会留下提示
    func screenChanged(_ screen: ScreenSet.State) {
        if screen.display != nil, state.display == nil { state.notice = nil }
        state.screen = screen
    }

    // MARK: 正在做的事

    /// 一个动作的号：点下去时排上（begin），轮到时开始（start），做完收掉（end）。屏上显示正在做的那个，
    /// 没在做的就显示最先排上的：后点的不冲掉先点的，先点的做完也不清掉后点的（DeskSet 的动作排一条队，一个做完再做下一个）
    struct Ticket: Hashable {
        fileprivate let number: Int
    }

    /// 点下去：排上号，前面没有别的就马上显示，提示清掉
    @discardableResult
    func begin(_ work: DeskWork) -> Ticket {
        issued += 1
        let ticket = Ticket(number: issued)
        queued.append((ticket, work))
        state.notice = nil
        showWork()
        return ticket
    }

    /// 轮到了（在队里调用）：从排着的里拿出来，开始做
    func start(_ ticket: Ticket) {
        guard let i = queued.firstIndex(where: { $0.ticket == ticket }) else { return }
        running = queued.remove(at: i).work
    }

    /// 队里自己起的动作（自动放上屏、换比例、放在问用户的窗口）：不排号，直接开始，提示清掉
    func start(_ work: DeskWork) {
        state.notice = nil
        running = work
    }

    /// 做的途中换阶段（打开 → 放上来 → 调字号）
    func advance(to work: DeskWork) {
        if running != nil { running = work }
    }

    func end() { running = nil }

    /// 排了号又不用做了（换比例前又改回了原来的型号）
    func cancel(_ ticket: Ticket) {
        queued.removeAll { $0.ticket == ticket }
        showWork()
    }

    /// 轮到这个号：开始、做完、收掉
    func perform(_ ticket: Ticket, _ body: () async -> Void) async {
        start(ticket)
        await body()
        end()
    }

    /// 队里自己起的动作：开始、做完、收掉
    func perform(_ work: DeskWork, _ body: () async -> Void) async {
        start(work)
        await body()
        end()
    }

    private func showWork() { state.work = running ?? queued.first?.work }

    // MARK: 小工具

    /// 可以放窗口的屏；没好时写明是哪一步没好
    func readyDisplay(for what: String) -> DisplayID? {
        guard let display = screens.display(id) else {
            Log.warn("\(what)：屏（\(id)）没好（\(state.screen)）")
            return nil
        }
        // 读不读得到只看屏，和扣不扣底部小横条无关
        guard screens.windowArea(id, withHomeBar: false) != nil else {
            Log.warn("\(what)：读不到屏 #\(display) 的可放区域（屏幕组合可能还在变）")
            return nil
        }
        return display
    }

    /// 读要放的窗口；读不到就提示是关了还是 App 没响应
    func reach(_ window: WindowInfo) async -> WindowLook? {
        if let look = await windows.look(window.key) { return look }
        let notice = await env.unreachable(window)
        Log.warn("读不到 \(window.label)（\(Self.reason(notice, gone: "已经关了"))），不放")
        state.notice = notice
        return nil
    }

    /// 日志里的原因
    static func reason(_ notice: DeskNotice, gone: String) -> String {
        if case .windowGone = notice { gone } else { "App 没响应或没有辅助功能权限" }
    }

    // MARK: 按账放回

    /// 按记录放回：缩回字号（窗口还在屏上、还是它 App 的当前窗口；缩完马上记账）→ 在屏上进了全屏的先退出 → 挪回原位 →
    /// 原来全屏的恢复全屏、原来最小化的再最小化。放回了就销账、窗口确实没了就转成留下的账，返回 nil；
    /// 窗口还在却缩不回、挪不动（App 没响应、没有权限）就留着记录（下次放窗口或下次启动再放），返回留下的这条
    @discardableResult
    func putBack(_ record: PlacedRecord, from ledger: RestoreRecord<PlacedRecord>, restoringState: Bool = true) async -> PlacedRecord? {
        var record = record
        let zoom = record.zoom
        if zoom != 0 {
            // 缩不回就先不挪：挪回原位就销账了，多出来的字号再也没人缩
            guard await windows.zoom(record.window, steps: -zoom) else { return await stuckOrGone(record, from: ledger, "缩不回字号") }
            record.zoom = 0
            write(record, to: ledger)
        }
        // 在屏上被点成了全屏（手机上点了绿色按钮，桌面模式的资源库在全屏空间里也打得开）：全屏的窗口不吃挪动，
        // 先退出全屏再放回，原来全屏的放回后再进
        guard let look = await windows.look(record.window) else { return await stuckOrGone(record, from: ledger, "读不到") }
        if look.fullScreen { await windows.setFullScreen(record.window, false) }
        let target = screens.currentFrame(record.original)
        guard let got = await windows.move(record.window, to: target) else {
            return await stuckOrGone(record, from: ledger, "挪不动")
        }
        if restoringState, record.wasFullScreen {
            await timeline.sleep(Self.settleDelay)
            await windows.setFullScreen(record.window, true)
        } else if restoringState, record.wasMinimized {
            await windows.setMinimized(record.window, true)
        }
        settle(ledger)
        if got.matches(target) {
            let restored = !restoringState ? "" : record.wasFullScreen ? "并恢复全屏" : record.wasMinimized ? "并最小化" : ""
            Log.info("\(record.label) 已放回原位\(restored)\(zoom != 0 ? "，字号缩回 \(zoom) 级" : "")")
        } else {
            Log.warn("\(record.label) 放回没对上：目标 \(target.short)，实际 \(got.short)")
        }
        return nil
    }

    /// 上次没放回去的窗口（Snug 崩溃，或 App 卡住没放成）：按这本账放回去。返回仍然放不回去的那条
    @discardableResult
    func putBackLeftover(from ledger: RestoreRecord<PlacedRecord>) async -> PlacedRecord? {
        guard let record = ledger.pending() else { return nil }
        guard await windows.exists(record.window) else {
            Log.info("还原记录里的 \(record.label) 已经不在了（App 退出或窗口关了），等它回来再还")
            await leaveBehind(record, from: ledger)
            return nil
        }
        Log.info("\(record.label) 上次没放回去，现在放回 \(record.original.short)")
        return await putBack(record, from: ledger)
    }

    /// 放回时有一步做不了：窗口还在、App 只是没响应就留着记录、返回这条；确实没了、或被 App 收起来了（对用户来说就是关了，
    /// 辅助功能也找不到它）就转成留下的账，等它回来再还
    private func stuckOrGone(_ record: PlacedRecord, from ledger: RestoreRecord<PlacedRecord>, _ what: String) async -> PlacedRecord? {
        if await !windows.exists(record.window) {
            Log.info("\(record.label)（窗口 \(record.window.id)）已经关了，等它回来再还")
        } else if await windows.withdrawn(record.window) {
            Log.info("\(record.label)（窗口 \(record.window.id)）被 App 收起来了（\(what)），等它再拿出来时还")
        } else {
            Log.warn("\(record.label) 还在，但\(what)（App 没响应或没有辅助功能权限），还原记录留着，稍后再放回")
            return record
        }
        await leaveBehind(record, from: ledger)
        return nil
    }

    /// 窗口在 Snug 之外没了：账不销，转成留下的账（见 LeftBehindLedger.add）。
    /// 先记下留下的账再销这本账：中途崩溃最多多一笔账，不会丢账
    func leaveBehind(_ record: PlacedRecord, from ledger: RestoreRecord<PlacedRecord>) async {
        // 没铺过、没调过字号（桌面模式挪过来的、还没铺上就没了的）：App 存下的就是原来的样子，没有要还的，直接销账
        if record.filled != nil || record.zoom != 0, let notice = await env.leftBehind.add(record) { state.notice = notice }
        settle(ledger)
    }

    @discardableResult
    func write(_ record: PlacedRecord, to ledger: RestoreRecord<PlacedRecord>) -> Bool {
        do {
            try ledger.record(record)
            return true
        } catch {
            Log.error("还原记录写不进去（\(record.label)）：\(error)")
            return false
        }
    }

    func settle(_ ledger: RestoreRecord<PlacedRecord>) {
        do {
            try ledger.settle()
        } catch {
            // 删不掉的记录下次启动会再还原一次：窗口已经在原位，再挪一次也是原位
            Log.error("还原记录删不掉：\(error)")
        }
    }
}
