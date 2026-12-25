// 搬窗口、调字号：辅助功能接口 + 按 pid 投递的按键。
// 辅助功能的调用会阻塞（App 卡住时每次最多等 1 秒），全部放在自己的串行队列上做，主线程不等。
// 搬窗口时按「进程号 + 系统窗口编号」现找，不留辅助功能对象（App 重建窗口后旧对象会失效）；
// 只有列表留着别的空间里找出来的对象，因为找一遍太贵（见 remoteWindows(pid:now:)）。
// 不管窗口在哪块屏、哪个桌面空间、是否全屏或最小化都找得到（见 AX.allWindows）；
// 窗口在不在问窗口服务器（exists），不经过 App：App 卡住时辅助功能读不到，不能当成窗口关了
import AppKit
import ApplicationServices
import SnugCore

public final class WindowService: WindowControl {
    /// 每次重试之间等的时间、最多试几次：跨屏改大小时 App 会按它以为的那块屏夹紧尺寸，刚加的屏 App 也可能还没认到
    static let retryDelay: TimeInterval = 0.25
    static let maxTries = 10
    /// kVK_ANSI_Equal、kVK_ANSI_Minus（不为两个常量引入 Carbon：它的 WindowKey 会和我们的重名）
    static let equalKey: CGKeyCode = 0x18
    static let minusKey: CGKeyCode = 0x1B
    /// 别的桌面空间里的窗口隔这么久才整个重新试一遍（见 remoteWindows(pid:now:)）
    static let remoteRescanInterval: TimeInterval = 10

    private let queue = DispatchQueue(label: "com.zephyr4123.snug.windows", qos: .userInitiated)
    /// 每个 App 用远程令牌试出来的窗口对象和试的时刻（单调时钟）。只在 queue 上读写
    private let remote = Locked<[pid_t: (windows: [AXUIElement], scannedAt: TimeInterval)]>([:])

    public init() {}

    // MARK: WindowControl

    // 窗口服务器知道每个窗口（别的桌面空间、最小化、App 被隐藏、被 App 收起来、正在进出全屏的也在），不用等 App 响应，也不要权限；
    // 只有窗口真没了（关掉、App 重建了窗口、App 退出）才查不到。显示着没有看 isShown。
    // 窗口服务器没回答时两个都按「照旧」答：在、显示着，不凭没有的答案销账、回资源库

    public func exists(_ window: WindowKey) async -> Bool {
        if case .absent = Self.serverInfo(window) { return false }
        return true
    }

    public func isShown(_ window: WindowKey) async -> Bool {
        switch Self.serverInfo(window) {
        case .present(let onscreen): onscreen
        case .absent: false
        case .noAnswer: true
        }
    }

    // 收起来的窗口系统给的列表里没有、远程令牌也试不出来（11-25 实测）；最小化、App 被隐藏的在列表里，别的桌面空间的试得出来。
    // 收起来的一定不在屏上：显示着的不去问 App，App 卡住时不白等辅助功能的超时
    public func withdrawn(_ window: WindowKey) async -> Bool {
        guard case .present(onscreen: false) = Self.serverInfo(window) else { return false }
        return await run {
            guard let listed = AX.respondingWindows(pid: window.pid) else { return false }
            if listed.contains(where: { AX.windowID($0) == window.id }) { return false }
            let scan = AX.remoteWindows(pid: window.pid, until: window.id)
            return scan.complete && !scan.windows.contains { AX.windowID($0) == window.id }
        }
    }

    public func look(_ window: WindowKey) async -> WindowLook? {
        await run {
            guard let element = AX.element(for: window), let frame = AX.frame(element),
                  let children = AX.respondingChildren(element) else { return nil }
            var sheet: CGSize?
            if let attached = children.first(where: AX.isSheet) {
                // 挂着却读不到大小：App 一时没响应，不当成收起了
                guard let size = AX.frame(attached)?.size else { return nil }
                sheet = size
            }
            return WindowLook(frame: frame, fullScreen: AX.flag(element, AX.fullScreen), minimized: AX.flag(element, kAXMinimizedAttribute),
                              sheet: sheet)
        }
    }

    public func move(_ window: WindowKey, to frame: CGRect) async -> CGRect? {
        await run {
            guard let element = AX.element(for: window) else { return nil }
            return Self.move(element, to: frame)
        }
    }

    public func setFullScreen(_ window: WindowKey, _ on: Bool) async {
        await run {
            guard let element = AX.element(for: window) else { return }
            // 正在进出全屏的窗口不理这次设置：App 已有全屏窗口时新开的窗口出生就在进全屏，
            // 这时退出会被忽略（实测），没变过去就隔一拍再设，动画一走完就生效
            Self.wait(seconds: 5) {
                if AX.flag(element, AX.fullScreen) == on { return true }
                AX.set(element, AX.fullScreen, on as CFBoolean)
                return false
            }
            // 等全屏动画走完，不然紧接着的挪动会被动画盖掉
            Thread.sleep(forTimeInterval: 1.2)
        }
    }

    public func setMinimized(_ window: WindowKey, _ on: Bool) async {
        await run {
            guard let element = AX.element(for: window) else { return }
            Self.setMinimized(element, on)
        }
    }

    public func focus(_ window: WindowKey) async {
        await run {
            guard let element = AX.element(for: window) else { return }
            if AX.flag(element, kAXMinimizedAttribute) { Self.setMinimized(element, false) }
            AX.raise(element)
        }
        await MainActor.run {
            if NSRunningApplication(processIdentifier: window.pid)?.activate() == false {
                Log.warn("激活 pid \(window.pid) 没成功，键盘输入可能进不了这个窗口")
            }
        }
    }

    public func zoom(_ window: WindowKey, steps: Int) async -> Bool {
        await run {
            guard steps != 0 else { return true }
            guard let element = AX.element(for: window) else { return false }
            // 按键投给 App，App 交给它的当前窗口：先把这个窗口设成当前窗口
            AX.raise(element)
            let key = steps > 0 ? Self.equalKey : Self.minusKey
            for _ in 0..<abs(steps) {
                for down in [true, false] {
                    guard let event = CGEvent(keyboardEventSource: nil, virtualKey: key, keyDown: down) else { continue }
                    event.flags = .maskCommand
                    event.postToPid(window.pid)
                }
                Thread.sleep(forTimeInterval: 0.08)
            }
            return true
        }
    }

    public func snapshot() async -> [WindowKey: CGRect] {
        let pids = await MainActor.run { AppService.regular().map(\.processIdentifier) }
        return await run {
            var frames: [WindowKey: CGRect] = [:]
            for pid in pids {
                for element in AX.respondingWindows(pid: pid) ?? [] where AX.isStandard(element) && !AX.flag(element, kAXMinimizedAttribute) {
                    guard let id = AX.windowID(element), let frame = AX.frame(element) else { continue }
                    frames[WindowKey(pid: pid, id: id)] = frame
                }
            }
            return frames
        }
    }

    public func restore(_ snapshot: [WindowKey: CGRect], except: Set<WindowKey>) async {
        await run {
            for (window, saved) in snapshot where !except.contains(window) {
                guard let element = AX.element(for: window), let now = AX.frame(element), !now.matches(saved) else { continue }
                let got = Self.move(element, to: saved)
                Log.info("系统挪了 pid \(window.pid) 的窗口 \(now.short)，已放回 \(saved.short)"
                         + (got.map { $0.matches(saved) } == true ? "" : "（没对上，现在 \(got?.short ?? "?")）"))
            }
        }
    }

    public func shownWindows(of pid: Int32) async -> [WindowInfo] {
        let shown = Set(Self.onScreen().filter { $0.pid == pid }.map(\.id))
        guard !shown.isEmpty, let app = Self.app(pid) else { return [] }
        return await run {
            (AX.respondingWindows(pid: pid) ?? []).compactMap { element in
                guard AX.isStandard(element), let id = AX.windowID(element), shown.contains(id) else { return nil }
                return Self.info(element, key: WindowKey(pid: pid, id: id), of: app)
            }
        }
    }

    public func askingWindow(of pid: Int32) async -> WindowInfo? {
        guard let app = Self.app(pid) else { return nil }
        return await run {
            for element in AX.respondingWindows(pid: pid) ?? [] where AX.isAsking(element) {
                if let id = AX.windowID(element) { return Self.info(element, key: WindowKey(pid: pid, id: id), of: app) }
            }
            return nil
        }
    }

    public func close(_ window: WindowKey) async -> Bool {
        await run {
            guard let element = AX.element(for: window),
                  let button = AX.attribute(element, kAXCloseButtonAttribute), CFGetTypeID(button) == AXUIElementGetTypeID()
            else { return false }
            return AX.press(button as! AXUIElement)
        }
    }

    public func frames(of pid: Int32) async -> [WindowKey: CGRect] {
        Self.onScreenFrames().filter { $0.key.pid == pid }
    }

    public func windows(in area: CGRect) async -> [WindowKey: CGRect] {
        let me = ProcessInfo.processInfo.processIdentifier
        // 台前调度会把同一窗口的缩略图位置、尺寸报给窗口服务器。只用它认哪些窗口露着，
        // 屏幕归属和清场时要保留的尺寸都取自辅助功能。缩略图和真窗口可以分处两块屏。
        let visible = Set(Self.onScreenFrames().keys.filter { $0.pid != me })
        return await run {
            var frames: [WindowKey: CGRect] = [:]
            for pid in Set(visible.map(\.pid)) {
                for element in AX.respondingWindows(pid: pid) ?? [] {
                    guard let id = AX.windowID(element) else { continue }
                    let key = WindowKey(pid: pid, id: id)
                    guard visible.contains(key), !AX.flag(element, kAXMinimizedAttribute),
                          let frame = AX.frame(element), area.contains(CGPoint(x: frame.midX, y: frame.midY)) else { continue }
                    frames[key] = frame
                }
            }
            return frames
        }
    }

    /// 屏上普通窗口（第 0 层）此刻的位置，问窗口服务器
    private static func onScreenFrames() -> [WindowKey: CGRect] {
        levelZeroWindows([.optionOnScreenOnly, .excludeDesktopElements]).mapValues(\.frame)
    }

    private static func levelZeroWindows(_ options: CGWindowListOption) -> [WindowKey: (frame: CGRect, shown: Bool)] {
        let list = CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]]
        var windows: [WindowKey: (frame: CGRect, shown: Bool)] = [:]
        for info in list ?? [] where (info[kCGWindowLayer as String] as? NSNumber)?.intValue == 0 {
            guard let pid = (info[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value,
                  let id = (info[kCGWindowNumber as String] as? NSNumber)?.uint32Value,
                  let bounds = info[kCGWindowBounds as String] as? NSDictionary,
                  let frame = CGRect(dictionaryRepresentation: bounds as CFDictionary) else { continue }
            windows[WindowKey(pid: pid, id: id)] = (frame, (info[kCGWindowIsOnscreen as String] as? NSNumber)?.boolValue == true)
        }
        return windows
    }

    public func closeButton(_ window: WindowKey) async -> CGRect? {
        await run {
            guard let element = AX.element(for: window),
                  let button = AX.attribute(element, kAXCloseButtonAttribute), CFGetTypeID(button) == AXUIElementGetTypeID()
            else { return nil }
            return AX.frame(button as! AXUIElement)
        }
    }

    // MARK: App 资源库（AppCatalog 读）

    /// 每个普通窗口在哪块屏、露没露着（见 WindowSpot），连不在当前桌面的（别的桌面、全屏空间、最小化）一起。
    /// 桌面模式的资源库要分清「在这块屏、露着」和「在这块屏的全屏空间里，屏切回普通桌面时被盖住」。
    /// 问窗口服务器，不经过 App；全系统的窗口表一次拷全，不按进程分开读
    public func spots() async -> [WindowKey: WindowSpot] {
        let displays = Self.onlineDisplays()
        return Self.levelZeroWindows([.optionAll, .excludeDesktopElements]).mapValues {
            WindowSpot(frame: $0.frame, shown: $0.shown, displays: displays)
        }
    }

    /// 给在跑的 App 补上窗口：不管在哪块屏、哪个桌面空间，全屏、最小化的也算。只报事实、不排序（规则在 AppList.ordered）
    public func withWindows(_ apps: [RunningApp]) async -> [RunningApp] {
        await run {
            let now = ProcessInfo.processInfo.systemUptime
            let running = Set(apps.map(\.pid))
            self.remote.withLock { $0 = $0.filter { running.contains($0.key) } }
            return apps.map { app in
                var app = app
                app.windows = AX.allWindows(pid: app.pid) { self.remoteWindows(pid: app.pid, now: now) }
                    .filter(AX.isStandard)
                    .compactMap { element in AX.windowID(element).map { Self.info(element, key: WindowKey(pid: app.pid, id: $0), of: app.app) } }
                return app
            }
        }
    }

    /// 屏上窗口从前到后的编号：资源库排序用的事实（见 AppList.ordered）。问窗口服务器，不经过 App
    public func frontToBack() async -> [UInt32] { Self.onScreen().map(\.id) }

    // MARK: 内部

    /// 别的桌面空间里的窗口：试一遍是一千次跨进程调用（实测十个 App 约 240ms），列表每 1.5 秒刷一次时不能每次都试。
    /// 试出来的对象记下来接着用（关掉的窗口读不到属性，自然掉出列表）。过了 remoteRescanInterval 先照旧用，
    /// 排在这次列表后面再整个试一遍，找出这期间新开、又去了别的空间的窗口：列表一露出来就要快，不等这一遍
    /// 试到一半 App 卡住时结果不全：不记、不覆盖旧的，不然它在别的空间里的窗口要从列表里消失一阵
    private func remoteWindows(pid: pid_t, now: TimeInterval) -> [AXUIElement] {
        guard let cached = remote.withLock({ $0[pid] }) else {
            let scan = AX.remoteWindows(pid: pid)
            if scan.complete { remote.withLock { $0[pid] = (scan.windows, now) } }
            return scan.windows
        }
        if now - cached.scannedAt >= Self.remoteRescanInterval {
            remote.withLock { $0[pid]?.scannedAt = now }
            queue.async { [remote] in
                let scan = AX.remoteWindows(pid: pid)
                if scan.complete { remote.withLock { $0[pid]?.windows = scan.windows } }
            }
        }
        return cached.windows
    }

    private enum ServerAnswer {
        /// 有这个窗口；onscreen：此刻显示着
        case present(onscreen: Bool)
        /// 没有这个窗口，或编号已经归了别的进程
        case absent
        /// 窗口服务器没回答。系统文档说不在图形会话里、或窗口服务器不可用时返回 NULL（什么现场会碰上，未实测）
        case noAnswer
    }

    /// 窗口服务器上次没回答：没回答、恢复各记一笔，不每次核对都记
    private static let serverSilent = Locked(false)

    /// 记下窗口服务器这次回答了没有，和上次不一样才记日志
    private static func noteServer(answered: Bool) {
        let changed = serverSilent.withLock { silent in
            defer { silent = !answered }
            return silent == answered
        }
        guard changed else { return }
        if answered { Log.info("窗口服务器恢复回答窗口查询") }
        else { Log.warn("窗口服务器没回答窗口查询，先当窗口都还在、照旧显示着") }
    }

    /// 窗口服务器里这个窗口的信息。按编号要描述（FromArray），不用 CGWindowListCopyWindowInfo 的 optionIncludingWindow：
    /// 后者只报此刻显示着的窗口，最小化、App 被隐藏、被 App 收起来、进出全屏的那半秒都报「没有」，会把活着的窗口当成关了（#63，11-25 实测）
    private static func serverInfo(_ window: WindowKey) -> ServerAnswer {
        var ids: [UnsafeRawPointer?] = [UnsafeRawPointer(bitPattern: UInt(window.id))]
        guard let array = CFArrayCreate(nil, &ids, 1, nil),
              let list = CGWindowListCreateDescriptionFromArray(array) as? [[String: Any]] else {
            noteServer(answered: false)
            return .noAnswer
        }
        noteServer(answered: true)
        guard let info = list.first, (info[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value == window.pid else { return .absent }
        return .present(onscreen: (info[kCGWindowIsOnscreen as String] as? Bool) == true)
    }

    /// 等到条件成立，最多等 seconds 秒。App 卡住时每次读都要等满超时，所以按截止时间算，不按次数
    private static func wait(seconds: TimeInterval, until done: () -> Bool) {
        let deadline = ProcessInfo.processInfo.systemUptime + seconds
        while !done(), ProcessInfo.processInfo.systemUptime < deadline { Thread.sleep(forTimeInterval: 0.25) }
    }

    private func run<T: Sendable>(_ work: @escaping @Sendable () -> T) async -> T {
        await withCheckedContinuation { continuation in
            queue.async { continuation.resume(returning: work()) }
        }
    }

    /// 设好后等它真的变过去，再等动画走完
    private static func setMinimized(_ element: AXUIElement, _ on: Bool) {
        AX.set(element, kAXMinimizedAttribute, on as CFBoolean)
        wait(seconds: 3) { AX.flag(element, kAXMinimizedAttribute) == on }
        Thread.sleep(forTimeInterval: 0.5)
    }

    /// 先改大小、再挪、再改大小，然后核对，对不上就重来。
    /// 位置对了、连着两次尺寸都一样，就是 App 限定了最小尺寸（系统设置、Safari……），再试也一样，不空等
    private static func move(_ element: AXUIElement, to target: CGRect) -> CGRect? {
        var got: CGRect?
        for _ in 0..<maxTries {
            AX.setSize(element, target.size)
            AX.setPosition(element, target.origin)
            AX.setSize(element, target.size)
            Thread.sleep(forTimeInterval: retryDelay)
            let previous = got
            got = AX.frame(element)
            guard let now = got, !now.matches(target) else { break }
            let placed = abs(now.minX - target.minX) < 2 && abs(now.minY - target.minY) < 2
            if let previous, now.matches(previous), placed { break }
        }
        return got
    }

    /// 进程号对应的 App（名字和资源库里的一致）
    private static func app(_ pid: Int32) -> AppInfo? {
        NSRunningApplication(processIdentifier: pid).flatMap(AppService.info)
    }

    private static func info(_ element: AXUIElement, key: WindowKey, of app: AppInfo) -> WindowInfo {
        WindowInfo(key: key, app: app.name, bundleID: app.bundleID,
                   title: WindowInfo.visibleTitle(AX.string(element, kAXTitleAttribute) ?? ""),
                   minimized: AX.flag(element, kAXMinimizedAttribute))
    }

    /// 窗口服务器里此刻在屏上的窗口（进程号、编号）：被最小化、App 被隐藏、被 App 收起来的都不在
    private static func onScreen() -> [(pid: Int32, id: UInt32)] {
        let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]]
        return (list ?? []).compactMap { info in
            guard let pid = (info[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value,
                  let id = (info[kCGWindowNumber as String] as? NSNumber)?.uint32Value else { return nil }
            return (pid, id)
        }
    }

    /// 各块在线屏的范围（全局坐标，左上原点，和窗口服务器报的窗口位置同一个坐标系），按系统列出的顺序
    private static func onlineDisplays() -> [(id: DisplayID, bounds: CGRect)] {
        guard let ids = Screens.online() else {
            // 读不到屏，资源库里的窗口全标成「不在当前桌面」：记下来，不然看着像位置没同步
            Log.warn("资源库认不出窗口在哪块屏")
            return []
        }
        return ids.map { ($0, CGDisplayBounds($0)) }
    }
}
