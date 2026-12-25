// App 资源库的统一数据源：在跑的 App 和各自的窗口、本机装着的 App、App 图标，各块屏上的资源库（触摸模式的面板，桌面模式的浮层）
// 都只从这里读，控制器决定「点一个 App 做什么」也看这里。系统读取在 SnugSystem（AppService、WindowService、AppActivityWatch）。
// 在跑的 App 永远是标准顺序（置顶、激活先后、窗口层次，规则见 AppList.ordered）；App 被激活、退出一直在记，不管有没有人要。
// 谁露着资源库谁就要它（want），露着的有一个就每 1.5 秒刷新在跑的 App；装着的 App 每次有人要时读一次。
// 露着的列表不换位置（见 AppList.keepingOrder）：每个列表露出后第一次刷新时记下标准顺序，之后只增删，收起再露出取新的，
// 几块屏、两种模式互不牵连；露出那一刻先拿现成的记录重排一次，第一帧就对；用户点了置顶（setPins）当场重排。都收起就停；
// 要它的都在放窗口时暂停（列表被盖住，刷了也看不见，还和搬窗口排同一条队）；
// 桌面模式的资源库还要每个窗口在哪块屏（spots）：有它要时在同一轮里紧跟着列表读，一次拷全系统的窗口表；
// 一次远程结束就清空，下次从头读。退掉的 App、关掉的窗口，DeskSet 一确认就从这里去掉，不等下一轮
import AppKit
import Observation
import SnugCore
import SnugSystem

@MainActor
@Observable
final class AppCatalog {
    static let refreshInterval: TimeInterval = 1.5

    /// 标准顺序（见 AppList.ordered）：点一个 App 做什么看它；露着的列表（含搜索结果）读 running(for:)
    private(set) var running: [RunningApp]
    /// 各个露着的列表此刻的顺序：露出后第一次刷新时记下标准顺序，之后只增删、不换位置
    private var lists: [Owner: [RunningApp]] = [:]
    /// 字典序
    private(set) var installed: [InstalledApp]
    /// 第一次刷新完成前显示「正在读取」，不显示「没有」
    private(set) var loaded: Bool
    /// 每个窗口在哪块屏、露没露着（桌面模式的资源库据此分组，其他位置的写明在哪）。只在有人要时跟着刷新读
    private(set) var spots: [WindowKey: WindowSpot]

    /// 不出现在资源库里的 App：各家远控自己（见 AppList.sorted）
    @ObservationIgnored private let excluded: Set<String>
    @ObservationIgnored private let apps: AppService?
    @ObservationIgnored private let windows: WindowService?
    @ObservationIgnored private var refreshing: Task<Void, Never>?
    @ObservationIgnored private var scanning: Task<Void, Never>?
    /// 谁在要（各块屏的面板、浮层）：在不在忙（忙着就不用为它刷）、要不要窗口在哪块屏
    @ObservationIgnored private var demand: [Owner: Demand] = [:]
    private var paused: Bool { demand.values.allSatisfy(\.busy) }
    /// 不忙的里面有要窗口在哪块屏的：没有就不拷全系统的窗口表
    private var locating: Bool { demand.values.contains { $0.spots && !$0.busy } }
    @ObservationIgnored private var icons: [String: NSImage] = [:]
    /// forget/reset 过几次：刷新读到一半时有东西没了，读出来的那份可能还带着它，丢掉重读
    @ObservationIgnored private var forgotten = 0
    /// 置顶的 App（bundle ID，按置顶的先后），同配置里的（AppController 改完配置交过来）
    @ObservationIgnored private var pins: [String]
    /// 这次运行里 App 被激活的先后（pid，最近的在前），退出了就去掉。Snug 启动前的拿不到，那些 App 按窗口层次排（见 AppList.ordered）
    @ObservationIgnored private var recent: [Int32] = []
    /// 上一轮读到的屏上窗口层次：置顶变了当场重排时用
    @ObservationIgnored private var frontToBack: [UInt32] = []
    @ObservationIgnored private var activity: AppActivityWatch?
    /// 重启的循环先发布一次窗口位置，不等整轮 AX 扫描
    @ObservationIgnored private var spotsFirst = false

    init(apps: AppService, windows: WindowService, excluding excluded: Set<String>, pins: [String]) {
        self.excluded = excluded
        self.apps = apps
        self.windows = windows
        self.pins = pins
        running = []
        installed = []
        loaded = false
        spots = [:]
        activity = AppActivityWatch(onActivate: { [weak self] in self?.activated($0) },
                                    onTerminate: { [weak self] pid in self?.recent.removeAll { $0 == pid } })
    }

    /// 渲染样例用：固定的内容，不刷新
    init(sample running: [RunningApp], installed: [InstalledApp], spots: [WindowKey: WindowSpot] = [:], loaded: Bool = true) {
        excluded = []
        apps = nil
        windows = nil
        pins = []
        self.running = running
        self.installed = AppList.sorted(installed, excluding: [])
        self.loaded = loaded
        self.spots = spots
    }

    /// 露着资源库：busy 是这块屏正在放窗口、打开 App（列表被盖住）；spots 是还要每个窗口在哪块屏（桌面模式的资源库）
    func want(_ owner: Owner, busy: Bool = false, spots: Bool = false) {
        let hadSpots = locating
        // 新露出的：先拿现成的激活记录、置顶重排一次，第一帧就对（刚放过窗口的 App 已在最前）；第一轮刷新再补新开、退出的
        if demand[owner] == nil { reorder() }
        demand[owner] = Demand(busy: busy, spots: spots)
        // 新出现的窗口位置需求（切回「运行中」、从忙恢复）立刻开一轮，不等当前 1.5 秒的等待
        if locating, !hadSpots {
            restartRefreshing()
        } else {
            startRefreshing()
        }
    }

    /// 收起了：它的顺序不再留，下次露出取新的；都收起就停
    func release(_ owner: Owner) {
        lists[owner] = nil
        guard demand.removeValue(forKey: owner) != nil, demand.isEmpty else { return }
        stopRefreshing()
    }

    /// 这个列表此刻该显示的顺序：露着的按它自己记下的，还没记下（刚露出、还没刷新）的按标准顺序
    func running(for owner: Owner) -> [RunningApp] { lists[owner] ?? running }

    /// 置顶变了（用户点的）：当场按新的标准顺序重排，露着的列表也跟着换，不等下次露出
    func setPins(_ pins: [String]) {
        guard pins != self.pins else { return }
        self.pins = pins
        reorder()
        lists = lists.mapValues { _ in running }
    }

    /// 拿现成的在跑 App 按标准顺序重排，不等刷新
    private func reorder() {
        let next = order(running)
        if next != running { running = next }
    }

    private func activated(_ pid: Int32) {
        recent.removeAll { $0 == pid }
        recent.insert(pid, at: 0)
    }

    private func order(_ apps: [RunningApp]) -> [RunningApp] {
        AppList.ordered(apps, pins: pins, recent: recent, frontToBack: frontToBack, excluding: excluded)
    }

    private func startRefreshing() {
        guard let apps, let windows else { return }
        if scanning == nil {
            scanning = Task { [weak self, excluded] in
                let list = AppList.sorted(await apps.installed(), excluding: excluded)
                guard let self, !Task.isCancelled, list != installed else { return }
                installed = list
            }
        }
        guard refreshing == nil else { return }
        refreshing = Task { [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                if !paused {
                    let before = forgotten
                    var located: [WindowKey: WindowSpot]?
                    if locating, spotsFirst {
                        located = await windows.spots()
                        guard !Task.isCancelled, forgotten == before else { continue }
                        // 先发布一次，切回「运行中」时不等整轮 AX 扫描
                        if let located, locating, located != spots { spots = located }
                        spotsFirst = false
                    }
                    let fresh = await windows.withWindows(apps.running())
                    let layers = await windows.frontToBack()
                    guard !Task.isCancelled else { return }
                    // 紧跟着列表读，两边对得上；重启轮前面预读过一遍，这里补上列表扫描期间的变化
                    if locating {
                        located = await windows.spots()
                        guard !Task.isCancelled else { return }
                    }
                    spotsFirst = false
                    guard forgotten == before else { continue }
                    frontToBack = layers
                    let next = order(fresh)
                    if next != running { running = next }
                    updateLists()
                    if let located, locating, located != spots { spots = located }
                    loaded = true
                }
                try? await Task.sleep(for: .seconds(Self.refreshInterval))
            }
        }
    }

    /// 露着的列表：已经记下顺序的只增删，刚露出的记下这一轮的标准顺序
    private func updateLists() {
        for owner in demand.keys {
            let next = lists[owner].map { AppList.keepingOrder(of: $0, updatedWith: running) } ?? running
            if next != lists[owner] { lists[owner] = next }
        }
    }

    private func restartRefreshing() {
        spotsFirst = true
        refreshing?.cancel()
        refreshing = nil
        startRefreshing()
    }

    private func stopRefreshing() {
        spotsFirst = false
        refreshing?.cancel()
        refreshing = nil
        scanning?.cancel()
        scanning = nil
    }

    /// 一次远程结束：清空，在途的刷新结果作废，下次露出时显示「正在读取」，不拿上次的旧列表。需求不在这里清：各块屏的面板、浮层撤掉时各自 release
    /// （这一刻它们可能还没撤完，需求还在就接着刷新，等它 release 再停）
    func reset() {
        forgotten += 1
        running = []
        lists = [:]
        spots = [:]
        loaded = false
        if demand.isEmpty { stopRefreshing() }
    }

    /// 退完了的 App、关上了的窗口：马上去掉，顺序不动（见 DeskSet.onGone）
    func forget(_ gone: DeskSet.Gone) {
        forgotten += 1
        running = Self.removing(gone, from: running)
        lists = lists.mapValues { Self.removing(gone, from: $0) }
    }

    private static func removing(_ gone: DeskSet.Gone, from apps: [RunningApp]) -> [RunningApp] {
        var apps = apps
        switch gone {
        case .app(let pid):
            apps.removeAll { $0.pid == pid }
        case .window(let key):
            guard let index = apps.firstIndex(where: { $0.pid == key.pid }) else { break }
            apps[index].windows.removeAll { $0.key == key }
        }
        return apps
    }

    /// 在跑的这个 App（搜索结果里写它开着几个窗口）
    func running(_ app: AppInfo) -> RunningApp? { running.first { $0.app.bundleID == app.bundleID } }

    /// 窗口所属的在跑 App，这个窗口排第一个、用列表里最新的样子（终端的标题跟着命令变）。
    /// 列表还没刷到它（刚打开的 App，正在放窗口时列表暂停）就用窗口自己带的补上
    func app(of window: WindowInfo) -> RunningApp {
        let found = running.first { $0.pid == window.key.pid }
        let windows = found?.windows ?? []
        let latest = windows.first { $0.key == window.key } ?? window
        return RunningApp(pid: window.key.pid,
                          app: found?.app ?? AppInfo(bundleID: window.bundleID ?? "", name: window.app, path: nil),
                          windows: [latest] + windows.filter { $0.key != window.key })
    }

    func icon(for app: AppInfo) -> NSImage {
        if let cached = icons[app.bundleID] { return cached }
        let icon = AppService.icon(for: app)
        icons[app.bundleID] = icon
        return icon
    }

    /// 窗口所属 App 的图标
    func icon(for window: WindowInfo) -> NSImage { icon(for: app(of: window).app) }

    /// 谁露着资源库：每块屏一个，触摸模式的面板、桌面模式的浮层分开记
    enum Owner: Hashable {
        case touch(ScreenID)
        case desktop(ScreenID)
    }

    private struct Demand {
        var busy: Bool
        var spots: Bool
    }
}
