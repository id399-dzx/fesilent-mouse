// App 资源库的数据：App 的身份、本机装着的 App、在跑的 App 和它的窗口，以及排序、搜索、点一下做什么。
// 全是纯逻辑：系统怎么读出这些归 SnugSystem（AppService、WindowService），界面只读 Snug 里的 AppCatalog
import Foundation

/// 一个 App 的身份。按 bundle ID 认：装着的、在跑的是同一个 App
public struct AppInfo: Hashable, Sendable, Identifiable {
    public let bundleID: String
    /// 显示名：按 Snug 的界面语言（简体中文）取，系统 App 是「备忘录」「终端」，系统语言是英文也一样
    public let name: String
    /// .app 的路径：启动、取图标用。在跑的 App 偶尔读不到
    public let path: String?

    public init(bundleID: String, name: String, path: String?) {
        self.bundleID = bundleID
        self.name = name
        self.path = path
    }

    public var id: String { bundleID }
}

/// 本机装着的一个 App，带搜索用的拼写
public struct InstalledApp: Equatable, Sendable, Identifiable {
    public let app: AppInfo
    public let keys: SearchKeys

    /// english：Info.plist 里的名字（系统 App 的英文名，如 Notes）
    public init(_ app: AppInfo, english: String) {
        self.app = app
        keys = SearchKeys(name: app.name, english: english)
    }

    public var id: String { app.bundleID }
}

/// 在跑的一个 App 和它此刻的窗口（没有窗口的也算：点了红色关闭按钮的 App 往往还在跑）
public struct RunningApp: Equatable, Sendable, Identifiable {
    public let pid: Int32
    public let app: AppInfo
    public var windows: [WindowInfo]

    public init(pid: Int32, app: AppInfo, windows: [WindowInfo]) {
        self.pid = pid
        self.app = app
        self.windows = windows
    }

    public var id: Int32 { pid }
}

/// 搜索、排序用的拼写：显示名、英文名、全拼、首字母（备忘录 → bei wang lu → bwl）。
/// 拼音由 Foundation 的 mandarinToLatin 转出、去掉声调；本来就是英文的名字拼音就是它自己
public struct SearchKeys: Equatable, Sendable {
    /// 比对用：去掉空白、转小写
    let words: [String]
    let initials: String
    /// 字典序：中文按拼音插在英文中间（备忘录排在 B）
    public let sortKey: String

    public init(name: String, english: String) {
        let latin = (name.applyingTransform(.mandarinToLatin, reverse: false) ?? name)
            .applyingTransform(.stripDiacritics, reverse: false) ?? name
        let pinyin = latin.lowercased()
        words = [name, english, pinyin].map(Self.normalized)
        initials = pinyin.split(whereSeparator: \.isWhitespace).compactMap(\.first).map(String.init).joined()
        sortKey = pinyin
    }

    /// 对得上的程度：开头就对上（含首字母开头）2，包含 1，不沾边 0
    func score(_ query: String) -> Int {
        let q = Self.normalized(query)
        guard !q.isEmpty else { return 0 }
        if words.contains(where: { $0.hasPrefix(q) }) || initials.hasPrefix(q) { return 2 }
        return words.contains { $0.contains(q) } ? 1 : 0
    }

    static func normalized(_ text: String) -> String {
        text.lowercased().filter { !$0.isWhitespace }
    }
}

public enum AppList {
    /// 不给退出的 App：访达。同 Mac，它的菜单、程序坞里都没有「退出」（实测 11-14 terminate 能退掉，桌面图标跟着没了）
    private static let unquittableBundles: Set<String> = ["com.apple.finder"]

    public static func canQuit(_ app: AppInfo) -> Bool { !unquittableBundles.contains(app.bundleID) }

    /// 在跑的 App 的标准顺序（各个资源库、搜索页读的都是它）：置顶的排最前、彼此按置顶的先后（pins 是 bundle ID）；
    /// 其余按激活先后，最近的在前，和 ⌘Tab 一样（recent 是这次运行里激活过的 pid，最近的在前）；
    /// 这次运行里没激活过的（Snug 启动前用的）接在后面，按最前面那个窗口的层次，不在屏上（别的桌面上的）、没有窗口的排最后。
    /// App 里的窗口按前后层次（同一个 App 里，窗口层次就是用过的先后）。frontToBack 是屏上窗口从前到后的编号；
    /// excluded 不出现在资源库里（见 sorted）。系统层只报这些事实，规则全在这里
    public static func ordered(_ apps: [RunningApp], pins: [String], recent: [Int32], frontToBack: [UInt32],
                               excluding excluded: Set<String>) -> [RunningApp] {
        let windowRank = Dictionary(frontToBack.enumerated().map { ($1, $0) }, uniquingKeysWith: { first, _ in first })
        let pinRank = Dictionary(pins.enumerated().map { ($1, $0) }, uniquingKeysWith: { first, _ in first })
        let recentRank = Dictionary(recent.enumerated().map { ($1, $0) }, uniquingKeysWith: { first, _ in first })
        func position(_ window: WindowInfo) -> Int { windowRank[window.key.id] ?? Int.max }
        // 用过的先后：激活过的按激活先后，没激活过的接在后面按最前的窗口
        func usage(_ app: RunningApp) -> [Int] {
            if let rank = recentRank[app.pid] { return [0, rank] }
            return [1, app.windows.first.map(position) ?? Int.max]
        }
        let listed = apps.filter { !excluded.contains($0.app.bundleID) }.map { app in
            var app = app
            app.windows = stableSorted(app.windows) { [position($0)] }
            return app
        }
        // 置顶的也接上用过的先后：同一个 App 开了两份（两个 pid）共用一个置顶位，彼此按用过的先后
        return stableSorted(listed) { app in (pinRank[app.app.bundleID].map { [0, $0] } ?? [1]) + usage(app) }
    }

    /// 全部 App 分「置顶」「其他 App」两组：置顶的按置顶的先后，其余保持原顺序（传 sorted 的结果就是字典序）。没装着的置顶不出现
    public static func splitPinned(_ apps: [InstalledApp], pins: [String]) -> (pinned: [InstalledApp], others: [InstalledApp]) {
        let pinned = Set(pins)
        let byID = Dictionary(apps.map { ($0.app.bundleID, $0) }, uniquingKeysWith: { first, _ in first })
        return (pins.compactMap { byID[$0] }, apps.filter { !pinned.contains($0.app.bundleID) })
    }

    /// 列表露着时不换位置：手指正要点，卡片挪了位置就会点到别的上（放上来的窗口拿到焦点，下次刷新就会排到最前）。
    /// 还在的 App 和窗口按原来的顺序、用新的内容；新出现的接在后面；没了的去掉。每个露着的列表各记各的（见 AppCatalog.running(for:)）
    public static func keepingOrder(of shown: [RunningApp], updatedWith fresh: [RunningApp]) -> [RunningApp] {
        let latest = Dictionary(fresh.map { ($0.pid, $0) }, uniquingKeysWith: { first, _ in first })
        let known = Set(shown.map(\.pid))
        let kept = shown.compactMap { old -> RunningApp? in
            guard var app = latest[old.pid] else { return nil }
            app.windows = keepingOrder(of: old.windows, updatedWith: app.windows)
            return app
        }
        return kept + fresh.filter { !known.contains($0.pid) }
    }

    static func keepingOrder(of shown: [WindowInfo], updatedWith fresh: [WindowInfo]) -> [WindowInfo] {
        let latest = Dictionary(fresh.map { ($0.key, $0) }, uniquingKeysWith: { first, _ in first })
        let known = Set(shown.map(\.key))
        return shown.compactMap { latest[$0.key] } + fresh.filter { !known.contains($0.key) }
    }

    /// 全部 App 按字典序，同一个 App 装了两份（比如「应用程序」和用户目录各一份）只留第一份。
    /// excluded 不出现在资源库里：各家远控自己的 App（RemoteIdentity.bundleIDs，按登记的远控给），
    /// 把遥控器放到 Snug 的屏上没有意义，退了它远程就断了
    public static func sorted(_ apps: [InstalledApp], excluding excluded: Set<String>) -> [InstalledApp] {
        var seen = Set<String>()
        return apps
            .filter { !excluded.contains($0.app.bundleID) && seen.insert($0.app.bundleID).inserted }
            .sorted { $0.keys.sortKey.localizedStandardCompare($1.keys.sortKey) == .orderedAscending }
    }

    /// 首字母相同的一组 App
    public struct LetterGroup: Equatable, Sendable, Identifiable {
        public let letter: String
        public let apps: [InstalledApp]
        public var id: String { letter }
    }

    /// 按首字母分组（搜索页空着时，同 iOS 的 App 资源库）：中文按拼音首字母，数字、符号、表情开头的归到最后的 #。
    /// 组按字母排，组内保持传进来的顺序（传 sorted 的结果就是字典序）
    public static func grouped(_ apps: [InstalledApp]) -> [LetterGroup] {
        let groups = Dictionary(grouping: apps) { app -> String in
            guard let first = app.keys.sortKey.first, first.isASCII, first.isLetter else { return "#" }
            return first.uppercased()
        }
        return groups
            .sorted { ($0.key == "#" ? 1 : 0, $0.key) < ($1.key == "#" ? 1 : 0, $1.key) }
            .map { LetterGroup(letter: $0.key, apps: $0.value) }
    }

    public struct SearchResult: Equatable, Sendable {
        public var apps: [AppInfo]
        public var windows: [WindowInfo]
        public var isEmpty: Bool { apps.isEmpty && windows.isEmpty }
    }

    /// 搜 App 名（中文、英文、全拼、首字母）和窗口标题。开头就对上的排前面，同分按字典序（installed 已排好）。
    /// 在跑却不在常规目录里的 App（开发中的、从下载目录直接打开的）也搜得到
    public static func search(_ query: String, installed: [InstalledApp], running: [RunningApp]) -> SearchResult {
        let installedIDs = Set(installed.map(\.app.bundleID))
        let candidates = installed + running.filter { !installedIDs.contains($0.app.bundleID) }
            .map { InstalledApp($0.app, english: $0.app.name) }
        let apps = stableSorted(candidates.map { ($0, $0.keys.score(query)) }.filter { $0.1 > 0 }) { [-$0.1] }.map(\.0.app)
        let q = SearchKeys.normalized(query)
        let windows = q.isEmpty ? [] : running.flatMap(\.windows).filter { SearchKeys.normalized($0.title).contains(q) }
        return SearchResult(apps: apps, windows: windows)
    }

    /// 点一个 App（App 行、全部页里的图标、搜索结果）做什么：同点 Dock 图标，但窗口落在这块屏上。
    /// 在跑且有窗口 → 放最近用过的那个；在跑但没窗口、没在跑 → 打开它，等新窗口出来再放
    public enum Action: Equatable, Sendable {
        case pull(WindowInfo)
        case open(AppInfo)
    }

    public static func action(for app: AppInfo, running: [RunningApp]) -> Action {
        if let window = running.first(where: { $0.app.bundleID == app.bundleID })?.windows.first { return .pull(window) }
        return .open(app)
    }

    /// 按 key 排序（逐位比，前面的位优先），key 相同的保持原顺序
    private static func stableSorted<T>(_ items: [T], by key: (T) -> [Int]) -> [T] {
        items.enumerated().map { (key: key($0.element), offset: $0.offset, item: $0.element) }
            .sorted { $0.key == $1.key ? $0.offset < $1.offset : $0.key.lexicographicallyPrecedes($1.key) }
            .map(\.item)
    }
}
