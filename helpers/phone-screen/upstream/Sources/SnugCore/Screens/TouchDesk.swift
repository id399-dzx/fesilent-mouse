// 触摸模式的屏：屏上盖着 App 资源库，一次放一个窗口，铺满整块屏、放大字号；屏用哪一档（ScreenFit）跟着屏上显示的东西走，
// 露着列表是基准宽度，放着窗口是那个窗口和它挂着的 sheet 都装得下的一档。一块屏一份还原账（placed/<屏 id>.json），放下一个窗口前先把上次没放回去的放回去
import CoreGraphics
import Foundation

@MainActor
final class TouchDesk: Desk {
    /// 放着的窗口在 Snug 之外没了以后，等它的 App 开出新窗口最多这么久，开出来就接着放上来
    /// （ChatGPT 冷启动约 3 秒后会换掉第一个窗口，实测 11-15）
    static let replaceWait: TimeInterval = 10

    let core: DeskCore
    /// 字号按哪一档记（换型号时 DeskSet 跟着换）
    var zoomGroup: ZoomGroup
    private let ledger: RestoreRecord<PlacedRecord>
    /// 对外的那部分状态（DeskState.Touch），一变就交给 core
    private var view = DeskState.Touch() {
        didSet { core.mode = .touch(view) }
    }
    private var placement: Placement? {
        didSet {
            view.placed = placement.map { DeskState.Placed(window: $0.window, zoom: $0.record.zoom) }
            if placement?.window.key != oldValue?.window.key { view.closeButton = nil }
        }
    }
    /// 刚在 Snug 之外没了的窗口：它的 App 在 replaceWait 内开出不在 known 里的新窗口，就接着放上来
    private var replaced: (pid: Int32, known: Set<WindowKey>, until: TimeInterval)?

    init(id: ScreenID, env: DeskEnvironment, zoomGroup: ZoomGroup) {
        core = DeskCore(id: id, env: env, mode: .touch(DeskState.Touch()))
        self.zoomGroup = zoomGroup
        ledger = RestoreRecord(url: env.paths.placedRecord(for: id))
    }

    private var env: DeskEnvironment { core.env }
    private var screens: ScreenSet { core.screens }
    private var windows: any WindowControl { core.windows }
    private var timeline: any Timeline { core.timeline }

    /// 放在这块屏上的窗口
    var placedWindow: WindowKey? { placement?.window.key }
    var held: Set<WindowKey> { Set([placedWindow].compactMap { $0 }) }
    var watchesReplacement: Bool { replaced != nil }
    /// 空着、等着接回来的窗口：还在远程、屏上空着
    var awaitsReturn: Bool { wanted && placement == nil && screens.display(id) != nil }

    func showListNow() { view.listVisible = true }

    // MARK: 放窗口

    func place(_ window: WindowInfo, zoom: Bool = true, from handover: Handover? = nil) async {
        let started = timeline.now
        guard let display = readyDisplay(for: "放 \(window.label)") else { return setNotice(.screenNotReady) }
        if placement?.window.key == window.key {
            await reveal()
            return
        }
        guard let look = await clearScreen(for: window),
              var next = await recordPlacement(window, look: look, zoom: zoom, from: handover),
              let got = await land(&next) else { return }
        let was = look.fullScreen ? "（原来全屏）" : look.minimized ? "（原来最小化）" : ""
        let took = String(format: "%.1f", timeline.now - started)
        let fill = describeFill(got, in: screens.windowArea(id, withHomeBar: true), width: screens.width(id) ?? next.width)
        Log.info("\(window.label) 放上屏 #\(display)（\(took)s）：原位 \(next.record.original.short)\(was)，\(fill)")

        // 带着字号回来的不重复放大，只补差的那几级
        let steps = env.zoomBook.steps(for: window.bundleID, in: zoomGroup, default: env.defaultZoom[zoomGroup]) - next.record.zoom
        guard zoom, steps != 0 else { return }
        // 窗口已经在屏上了，剩下的只是调字号
        advance(to: .zooming)
        await timeline.sleep(DeskCore.settleDelay)
        await changeZoom(by: steps)
    }

    /// 放窗口第一段，腾出屏：先确认要放的窗口够得着，再放回屏上现在那个、上次没放回去的那个。
    /// 点到刚关掉的卡片，不能先把现在的拆了、两头落空；放回不了（App 卡住）就不放：两个窗口会叠在屏上，还原记录也只记得住一个。
    /// 成了交回要放的窗口此刻的样子（放回别的窗口可能动到它，重新读）
    private func clearScreen(for window: WindowInfo) async -> WindowLook? {
        guard await core.reach(window) != nil else { return nil }
        if let p = placement, await !returnToOriginal(p) {
            Log.warn("\(p.window.label) 放不回去，先不换成 \(window.label)")
            setNotice(.windowUnresponsive(app: p.window.app))
            return nil
        }
        if let stuck = await putBackLeftover() {
            Log.warn("\(stuck.label) 还放不回去，先不放 \(window.label)")
            setNotice(.windowUnresponsive(app: stuck.app))
            return nil
        }
        return await core.reach(window)
    }

    /// 放窗口第二段，先记账再动手：还原记录取跟过来的（转屏）、留下的账（它回来了：屏上关掉又在手机上重开，
    /// 原位还是当初的，字号按带回来的算），都没有就按此刻的样子新记。全屏的窗口这时读到的是全屏的位置，
    /// 崩溃后按它放回再恢复全屏也对；退出全屏后再按平时的位置改记。账写不进去就不动窗口
    private func recordPlacement(_ window: WindowInfo, look: WindowLook, zoom: Bool, from handover: Handover?) async -> Placement? {
        let inherited = handover?.record
        let known = Set(await windows.shownWindows(of: window.key.pid).map(\.key)).subtracting([window.key])
        let owed = inherited == nil ? env.leftBehind.owed(by: window, frame: look.frame) : nil
        let record = inherited ?? owed?.record ?? PlacedRecord(
            window: window.key, app: window.app, label: window.label, original: env.originalFrame(look.frame),
            wasFullScreen: look.fullScreen, wasMinimized: look.minimized, bundleID: window.bundleID, title: window.title)
        var next = Placement(window: window, record: record, width: screenFit.baseWidth, sheetWidth: widthHolding(look.sheet),
                             known: known, asking: !zoom)
        guard write(next.record) else {
            setNotice(.recordUnwritable)
            return nil
        }
        handover?.release()
        if let owed {
            Log.info("\(window.label) 回来了，接着放：原位按当初的 \(record.original.short)，字号已大 \(record.zoom) 级")
            env.leftBehind.settle(owed)
        }
        if look.minimized { await windows.setMinimized(window.key, false) }
        if look.fullScreen {
            await windows.setFullScreen(window.key, false)
            // 退出全屏后的位置才是它平时的位置：放回时回到这里再进全屏。跟过来的、认来的账原位是当初的，不改
            if inherited == nil, owed == nil, let windowed = await windows.look(window.key)?.frame {
                next.record.original = env.originalFrame(windowed)
                write(next.record)
            }
        }
        return next
    }

    /// 放窗口第三段，铺上屏：先按基准宽度铺（挂着 sheet 就直接用装得下它的一档），App 卡在自己的最小尺寸上时换档再铺；这时列表还盖着（「正在打开」）。
    /// 铺不上就按账放回去、露出列表，交回 nil
    private func land(_ next: inout Placement) async -> CGRect? {
        placement = next
        guard let got = await fill(&next) else {
            let notice = await env.unreachable(next.window)
            Log.warn("\(next.window.label) 挪不上屏（\(DeskCore.reason(notice, gone: "刚关了"))），放回去")
            placement = nil
            await core.putBack(next.record, from: ledger)
            // 露着列表：屏可能停在铺的中途换过的那一档
            await matchWidth()
            setNotice(notice)
            return nil
        }
        placement = next
        await windows.focus(next.window.key)
        view.listVisible = false
        return got
    }

    /// 把屏上的窗口交出去（接手的屏写下账的那一刻，见 Handover）：不还原，露出列表，这边的账销掉
    /// （账由接手的屏管：铺上了接着管，没铺上已按账放回、或留着下次再放）。之后 DeskSet 让这块屏换回基准宽度
    func lend(_ window: WindowKey) -> Handover? {
        guard let p = placement, p.window.key == window else { return nil }
        return Handover(record: p.record) { [self] in
            placement = nil
            view.listVisible = true
            core.settle(ledger)
        }
    }

    // MARK: 屏幕适配

    /// 屏此刻的比例：选档只能在屏上登记的档位里选。换比例还没轮到、或者没换成时，它和要的不一样
    private var screenFit: ScreenFit { screens.fit(id) ?? .standard }

    /// 屏该用哪一档：露着列表（或没放窗口）是基准宽度，放着窗口是它和它挂着的 sheet 都装得下的一档
    private var wantedWidth: Int {
        guard let p = placement, !view.listVisible else { return screenFit.baseWidth }
        return p.screenWidth
    }

    func matchWidth() async {
        guard screens.display(id) != nil else { return }
        await screens.setWidth(id, wantedWidth)
    }

    /// 屏换到窗口和它挂着的 sheet 都装得下的那一档，把窗口铺满。铺不满（App 限定了最小尺寸）就按它实际的大小换到装得下的一档再铺。
    /// 换档没成时屏还是原来那一档，算出来的还是这一档，不会一直往上换。返回最后挪到的位置；挪不动（窗口关了、App 没响应）返回 nil
    @discardableResult
    private func fill(_ p: inout Placement) async -> CGRect? {
        await screens.setWidth(id, p.screenWidth)
        guard let area = screens.windowArea(id, withHomeBar: true), let got = await moveOnto(p.window, area) else { return nil }
        p.settled = (got, p.screenWidth)
        // App 关窗时存下的就是这个大小：窗口在 Snug 之外没了，凭它认出回来的是不是它
        p.record.filled = got
        write(p.record)
        if p.asking {
            view.closeButton = nil
        } else {
            view.closeButton = await windows.closeButton(p.window.key).map { CloseButton(frame: $0, window: p.window.key.id, windowFrame: got) }
        }
        // 原点已落在区域上（moveOnto），尺寸大于区域就是被 App 的最小尺寸夹住了
        guard let current = screens.width(id) else { return got }
        let width = screenFit.width(toFit: got.size, in: area.size, at: current)
        guard width > current, width != p.width else { return got }
        Log.info("\(p.window.label) 在 \(current) 宽的屏上铺不满（App 限定了最小尺寸，实际 \(got.short)），换到 \(width) 宽")
        p.width = width
        return await fill(&p)
    }

    /// 挪上这块屏，原点落不到区域上就交回 nil，不把留在别处的窗口当成放上了。有些 App 的窗口从远处的屏（如主屏右下方的屏）
    /// 直达会留在原处：先挪到原来那块主屏中间，App 认了当前所在的屏再挪一次（社区 PR #26，作者 yupeng316888-create）。
    /// 设着主屏时此刻的主屏可能就是这块屏，所以中转用原来那块
    private func moveOnto(_ window: WindowInfo, _ area: CGRect) async -> CGRect? {
        guard let first = await windows.move(window.key, to: area) else { return nil }
        if Self.landed(first, on: area) { return first }
        guard let home = screens.homeMainArea(), let staged = await windows.move(window.key, to: home.centered(first.size)),
              home.contains(CGPoint(x: staged.midX, y: staged.midY)) else {
            Log.warn("\(window.label) 没挪到屏上（实际 \(first.short)），挪到原主屏中转也不成")
            return nil
        }
        guard let got = await windows.move(window.key, to: area), Self.landed(got, on: area) else {
            Log.warn("\(window.label) 没挪到屏上（实际 \(first.short)），经原主屏中转仍挪不上")
            return nil
        }
        Log.info("\(window.label) 直达没挪到屏上（实际 \(first.short)），经原主屏中转挪上了")
        return got
    }

    private static func landed(_ frame: CGRect, on area: CGRect) -> Bool {
        abs(frame.minX - area.minX) < 2 && abs(frame.minY - area.minY) < 2
    }

    /// 收起列表、露出屏上的窗口：先换到它那一档、重新铺满，再收列表、激活它。
    /// 换档时列表还盖着，手机上看不到窗口被挪来挪去
    func reveal() async {
        guard screens.display(id) != nil, var p = placement else { return }
        // 资源库露着时不查收起来没有、不跟 sheet（见 verify）：要回到它时才看，被收起来了就按关了处理，不露出空桌面
        let look = await windows.look(p.window.key)
        if look == nil, await windows.withdrawn(p.window.key) {
            return await lostOutside(p, "被 App 收起来了（点关闭只是收起来），算在 Snug 之外关了")
        }
        if let look {
            p.sheetWidth = widthHolding(look.sheet)
            placement = p
        }
        // 先换档：App 一时读不到时 refill 什么都不做，档位也得对；换档触发的复查会在 App 恢复后补铺
        await screens.setWidth(id, p.screenWidth)
        await refill(because: "回到窗口")
        view.listVisible = false
        await windows.focus(p.window.key)
    }

    func recheck() async {
        guard screens.display(id) != nil else { return }
        if view.listVisible { await matchWidth() } else { await refill(because: "屏幕配置变了") }
    }

    /// 窗口没铺好就重新铺：该用的档变了（挂上、收起了 sheet），屏不在它那一档（刚从列表回来、换档没成、系统改了模式），
    /// 或者窗口被挪动、撑大了（换档时系统会挪它；终端类 App 调字号时会按行列数撑大窗口）。
    /// 跟上次挪完的样子比，不跟可放区域比：比最宽一档还宽的窗口本来就铺不满，再挪也一样
    private func refill(because reason: String) async {
        guard screens.display(id) != nil, var p = placement, let look = await windows.look(p.window.key) else { return }
        p.sheetWidth = widthHolding(look.sheet)
        placement = p
        let moved = p.settled.map { !look.frame.matches($0.frame) } ?? true
        guard moved || p.settled?.width != p.screenWidth || screens.width(id) != p.screenWidth else { return }
        let what = moved ? "变成了 \(look.frame.short)" : "该用 \(p.screenWidth) 宽这一档"
        Log.info("\(reason)，\(p.window.label) \(what)，重新铺满")
        await fill(&p)
        placement = p
    }

    /// 挂着的 sheet 要的那一档：装得下它的最窄一档，没挂是 nil。sheet 跟着窗口居中，窗口铺满整个区域，区域装得下 sheet 它就整个在屏上
    private func widthHolding(_ sheet: CGSize?) -> Int? {
        guard let sheet, let area = screens.windowArea(id, withHomeBar: true), let current = screens.width(id) else { return nil }
        return screenFit.width(holding: sheet, area: area.size, at: current)
    }

    /// 窗口上挂上、收起 sheet 时屏跟着换档（#89）：系统的打开、存储面板最窄 882 点，比手机竖屏宽，
    /// 弹出时系统只把它挪进屏一次（把窗口推开），装不下就露出屏外、按钮按不到。屏装不下就换到装得下它的一档、重新铺满，
    /// 收起后换回窗口自己那一档。每拍都对露着的窗口读一次辅助功能：App 卡住时这一拍多等 1 秒（桌面模式的核对也是每拍都读），
    /// 换来 sheet 一挂上两秒内就跟上
    private func followSheet() async {
        guard var p = placement, let look = await windows.look(p.window.key), !view.listVisible else { return }
        let was = p.screenWidth
        p.sheetWidth = widthHolding(look.sheet)
        placement = p
        guard p.screenWidth != was else { return }
        if let sheet = look.sheet {
            Log.info("\(p.window.label) 挂着的 sheet（\(Int(sheet.width))×\(Int(sheet.height))）要 \(p.screenWidth) 宽的屏，换档重新铺满")
        } else {
            Log.info("\(p.window.label) 的 sheet 收起了，换回 \(p.screenWidth) 宽重新铺满")
        }
        await fill(&p)
        placement = p
    }

    func refit() async {
        guard var p = placement else { return }
        // 档位按新比例重新找：窗口从基准宽度起，sheet 按新档位重算（露着列表时回到窗口再算）；忘掉上次挪完的样子，露出来时一定重新铺
        p.width = screenFit.baseWidth
        p.sheetWidth = view.listVisible ? nil : widthHolding(await windows.look(p.window.key)?.sheet)
        p.settled = nil
        if !view.listVisible {
            Log.info("换了比例或分辨率，\(p.window.label) 按新档位重新铺满")
            await fill(&p)
        }
        placement = p
    }

    // MARK: 放回

    /// 放回原位、回到 App 资源库，返回放回去了没有。restoringState 为 false 时不恢复全屏、最小化（马上要关的窗口）。
    /// 没放回去时窗口还在屏上，照旧算放着（字号按实际缩回了多少算），还原记录也留着
    func returnToOriginal(restoringState: Bool = true) async -> Bool {
        guard let p = placement else { return true }
        return await returnToOriginal(p, restoringState: restoringState)
    }

    private func returnToOriginal(_ p: Placement, restoringState: Bool = true) async -> Bool {
        if let left = await core.putBack(p.record, from: ledger, restoringState: restoringState) {
            var p = p
            p.record = left
            placement = p
            return false
        }
        placement = nil
        view.listVisible = true
        return true
    }

    /// 放回屏上的窗口（小横条上的「还原」）。放不回去（App 卡住）就留在屏上，提示一下，可以再点
    func putBackPlaced() async {
        if let p = placement, await !returnToOriginal(p) {
            setNotice(.windowUnresponsive(app: p.window.app))
        }
        await matchWidth()
    }

    func returnAll() async {
        _ = await returnToOriginal()
    }

    func vacate() async {
        await returnAll()
        placement = nil
        view.listVisible = true
        setNotice(nil)
    }

    /// 上次没放回去的窗口（Snug 崩溃，或 App 卡住没放成）：按这块屏的账放回去。
    /// 放下一个窗口之前必须先做，不然新记录会把它的原位和字号永远盖掉。返回仍然放不回去的那条
    @discardableResult
    func putBackLeftover() async -> PlacedRecord? {
        guard placement == nil else { return nil }
        return await core.putBackLeftover(from: ledger)
    }

    // MARK: 核对

    /// 屏上的窗口在 Snug 之外关了（窗口没了，或被 App 收起来了），就回到 App 资源库；露着的窗口挂上、收起 sheet 时跟着换档。
    /// 只认确切的结论：App 一时没响应不算关了。窗口还在却不在屏上（被最小化、App 被隐藏），屏上只剩空桌面：也回到列表，
    /// 但它照旧算放着、还原记录留着，可以返回它、还原或换一个
    func verify() async {
        guard let p = placement else { return }
        guard await windows.exists(p.window.key) else { return await lostOutside(p, "在 Snug 之外关了") }
        guard !view.listVisible else { return }
        guard await !windows.isShown(p.window.key) else { return await followSheet() }
        // 进出全屏的动画里窗口服务器有半秒报它没显示（11-25 实测 0.5～0.6 秒），这时屏上不是空桌面。
        // 动画末尾那几十毫秒和 App 把窗口收起来时读到的一模一样（同一个桌面空间、没排在屏上、辅助功能列表里没有），
        // 一次读数分不清：隔过动画再看一次，还没显示才算不在屏上
        await timeline.sleep(DeskCore.unshownConfirm)
        guard !view.listVisible else { return }   // 睡着时资源库可能在队外被打开（showList）
        guard await windows.exists(p.window.key) else { return await lostOutside(p, "在 Snug 之外关了") }
        guard await !windows.isShown(p.window.key) else {
            return Log.info("屏上的 \(p.window.label) 一时没显示（进出全屏时会这样），再看已经显示，不回资源库")
        }
        if await windows.withdrawn(p.window.key) { return await lostOutside(p, "被 App 收起来了（点关闭只是收起来），算在 Snug 之外关了") }
        Log.info("屏上的 \(p.window.label) 不在屏上了（最小化或 App 被隐藏），回到 App 资源库")
        view.listVisible = true
        await matchWidth()
    }

    /// 放着的窗口在 Snug 之外关了：回到资源库，账转成留下的账等它回来（见 LeftBehind）；它的 App 接着开出新窗口就接着放上来
    private func lostOutside(_ p: Placement, _ how: String) async {
        Log.info("屏上的 \(p.window.label)（窗口 \(p.window.key.id)）\(how)，回到 App 资源库")
        placement = nil
        view.listVisible = true
        replaced = (p.window.key.pid, p.known.union([p.window.key]), timeline.now + Self.replaceWait)
        await core.leaveBehind(p.record, from: ledger)
        await matchWidth()
    }

    /// 不挪的话界面还当它在屏上（资源库开着时不会自己铺回来）
    func reclaimSwapped() async {
        guard let bounds = screens.bounds(id), var p = placement, let look = await windows.look(p.window.key),
              !look.minimized, !bounds.contains(CGPoint(x: look.frame.midX, y: look.frame.midY)) else { return }
        Log.info("换主屏时系统把 \(p.window.label) 换到了别的屏（\(look.frame.short)），挪回屏上")
        p.sheetWidth = widthHolding(look.sheet)
        await fill(&p)
        placement = p
    }

    /// 刚在 Snug 之外没了的窗口，它的 App 开出了新窗口（不在放上来时就有的那些里）：接着放上来。
    /// 用户已经放了别的窗口、或等满了，就不再等
    func followReplacement() async {
        guard let r = replaced else { return }
        guard placement == nil, timeline.now < r.until else {
            replaced = nil
            return
        }
        guard screens.display(id) != nil, let next = await windows.shownWindows(of: r.pid).first(where: { !r.known.contains($0.key) }) else { return }
        Log.info("\(next.app) 换了个窗口，接着放上屏：\(next.label)")
        if await placeOnItsOwn(next) { replaced = nil }
    }

    /// 后台自动放上屏（App 换了个窗口、窗口回到了屏上）：用户已经点了别的动作就让出，返回 false；
    /// 照放窗口的样子显示「正在打开」
    @discardableResult
    func placeOnItsOwn(_ window: WindowInfo) async -> Bool {
        guard state.work == nil else { return false }
        await perform(.placing(window)) { await place(window) }
        return true
    }

    // MARK: 字号

    /// 字大 / 字小一级，并记到这个 App 名下（这块屏那一档）
    func zoom(by delta: Int) async {
        if await changeZoom(by: delta), let p = placement, let bundle = p.window.bundleID {
            env.zoomBook.remember(p.record.zoom, for: bundle, in: zoomGroup)
            env.saveZoomBook()
        }
    }

    /// 先记账再发按键，改完核对窗口还铺不铺满。返回是否真的改了
    @discardableResult
    private func changeZoom(by delta: Int) async -> Bool {
        guard var p = placement else { return false }
        let before = p.record
        let target = (before.zoom + delta).clamped(to: ZoomBook.range)
        guard target != before.zoom else { return false }
        p.record.zoom = target
        guard write(p.record) else {
            setNotice(.recordUnwritable)
            return false
        }
        guard await windows.zoom(p.window.key, steps: target - before.zoom) else {
            // 按键没发出去：记录改回原来的级数，不然还原时会多缩
            write(before)
            setNotice(await env.unreachable(p.window))
            Log.warn("\(p.window.label) 找不到了，字号没改")
            return false
        }
        placement = p
        Log.info("\(p.window.label) 字号比原来 \(target > 0 ? "+" : "")\(target) 级")
        await timeline.sleep(DeskCore.settleDelay)
        // 在列表里调的字号：窗口被盖着，返回时 reveal 再补铺；这时铺会把屏换到窗口那一档
        if !view.listVisible { await refill(because: "字号改了") }
        return true
    }

    // MARK: 小工具

    /// 铺满了没有、用的哪一档。没铺满是 App 要的比最宽一档还宽，或者换档没成（见前面的日志）
    private func describeFill(_ got: CGRect, in area: CGRect?, width: Int) -> String {
        let screen = width == screenFit.baseWidth ? "" : "（屏 \(width) 宽）"
        if let area, got.matches(area) { return "已铺满\(screen)" }
        return "没铺满\(screen)，实际 \(got.short)"
    }

    @discardableResult
    private func write(_ record: PlacedRecord) -> Bool { core.write(record, to: ledger) }
}

/// 放在屏上的那个窗口：它的还原记录（写进盘里的就是这一份，不另抄字段）、它要的那一档和上次挪完的样子
private struct Placement {
    let window: WindowInfo
    var record: PlacedRecord
    /// 窗口自己要的那一档（ScreenFit）：先按基准宽度，铺不满时换成装得下它的一档
    var width: Int
    /// 挂着的 sheet 要的那一档（装得下它的最窄一档），没挂是 nil（#89）
    var sheetWidth: Int?
    /// 屏用哪一档：窗口和它挂着的 sheet 都装得下
    var screenWidth: Int { max(width, sheetWidth ?? width) }
    /// 上次挪完的样子和当时按哪一档铺的：比最宽一档还宽的窗口铺不满，以它为准判断窗口有没有被再挪动；该用的档变了也要重新铺
    var settled: (frame: CGRect, width: Int)?
    /// 放上来时它的 App 已经开着的其它窗口：它在 Snug 之外没了以后，不在这里面的才算 App 换上的新窗口
    var known: Set<WindowKey> = []
    /// 在问用户的窗口（挂着「要存储吗」）：不调字号，也不拦它的关闭按钮
    var asking = false
}
