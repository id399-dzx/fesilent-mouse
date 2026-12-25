// 组件自己的设置（config.json，沿用上游的格式）：只有一块触摸屏，主程序里没有开关的几项都固定。
// 第一次运行时照搬 Snug 的型号、分辨率、字号、置顶和几个开关，那边的文件只读不写
import Foundation
import SnugCore

public enum PhoneScreenConfig {
    /// 远控的屏幕列表里显示的名字
    public static let screenName = "手机屏"
    /// 系统按序列号记住一块屏的设置和排布。Snug 用的是 200_000_108 和 200_100_000 起的两段，这里另用一段，两边都装着也不会串
    public static let serials: [UInt32] = [190_000_108, 190_000_118, 190_000_128]

    /// 这次用的设置从哪来
    public enum Origin: Equatable, Sendable {
        case kept, imported, fresh
    }

    /// 准备好自己的设置文件：有就整理一遍接着用，没有就照搬 source，都没有用默认的。
    /// 写不进去要抛错：上游读不到设置时会用它自己的默认值，屏幕名字和序列号就都不对了
    public static func prepare(_ own: URL, importing source: URL) throws -> Origin {
        let file = JSONFile<AppConfig>(url: own)
        if let config = file.loadOrQuarantine() {
            let tidy = normalized(config)
            if tidy != config { try file.save(tidy) }
            return .kept
        }
        let theirs = try? Data(contentsOf: source)
        try file.save(imported(from: theirs))
        guard decoded(theirs) != nil else { return .fresh }
        copyIfMissing("zoom.json", from: source, to: own)
        return .imported
    }

    /// 现在的设置；还没有自己的，就是打开以后会照搬的。只看不写，坏文件留给 prepare 处理
    public static func peek(_ own: URL, importing source: URL) -> AppConfig {
        if case .loaded(let config) = JSONFile<AppConfig>(url: own).load() { return normalized(config) }
        return imported(from: try? Data(contentsOf: source))
    }

    /// 组件没在运行时改设置：准备好自己的设置文件，改完存盘，交回改好的
    @discardableResult
    public static func change(_ own: URL, importing source: URL, _ change: (inout AppConfig) -> Void) throws -> AppConfig {
        _ = try prepare(own, importing: source)
        let before = peek(own, importing: source)
        var config = before
        change(&config)
        if config != before { try JSONFile<AppConfig>(url: own).save(config) }
        return config
    }

    /// 别处的设置里能沿用的部分；没有、读不懂时就是默认的手机屏
    public static func imported(from data: Data?) -> AppConfig {
        normalized(decoded(data) ?? AppConfig())
    }

    /// 留下最合适的一块触摸屏，其余固定下来
    public static func normalized(_ config: AppConfig) -> AppConfig {
        let best = config.screens.filter { $0.device.kind.isTouch && $0.device.screen.isValid }.max { rank($0) < rank($1) }
        var result = AppConfig()
        result.screens = [ScreenConfig(id: .phone, orientation: best?.orientation ?? .portrait, device: best?.device ?? .standard,
                                       enabled: true, name: screenName, serials: serials, baseWidth: best?.baseWidth, fitRemote: best?.fitRemote)]
        result.zoomSteps = config.zoomSteps
        result.pinnedApps = config.pinnedApps
        result.gestures = config.gestures
        result.screenshot = config.screenshot
        result.keepDockOff = config.keepDockOff
        return result
    }

    /// 有好几块时先要开着的，再要竖屏手机；一样的取列表里靠前的
    private static func rank(_ screen: ScreenConfig) -> Int {
        (screen.enabled ? 2 : 0) + (screen.device.kind == .phone && screen.orientation == .portrait ? 1 : 0)
    }

    private static func decoded(_ data: Data?) -> AppConfig? {
        data.flatMap { try? JSONDecoder().decode(AppConfig.self, from: $0) }
    }

    /// 每个 App 记住的字号级数。没带过来只是从默认级数起，不拦着启动
    private static func copyIfMissing(_ name: String, from source: URL, to own: URL) {
        let theirs = source.deletingLastPathComponent().appendingPathComponent(name)
        let ours = own.deletingLastPathComponent().appendingPathComponent(name)
        guard FileManager.default.fileExists(atPath: theirs.path), !FileManager.default.fileExists(atPath: ours.path) else { return }
        do {
            try FileManager.default.copyItem(at: theirs, to: ours)
        } catch {
            Log.warn("\(name) 没带过来：\(error)")
        }
    }
}

/// 数据目录和日志由主程序指定（单独运行时用默认的）
public enum PhoneScreenPaths {
    public static func resolve(_ environment: [String: String]) -> SnugPaths {
        let data = environment["FESILENT_PHONE_DATA"].map { URL(fileURLWithPath: $0, isDirectory: true) }
        let log = environment["FESILENT_PHONE_LOG"].map { URL(fileURLWithPath: $0) }
        return SnugPaths(dataDirectory: data ?? library.appendingPathComponent("Application Support/FesilentMouse/phone-screen", isDirectory: true),
                         logFile: log ?? library.appendingPathComponent("Logs/FesilentMouse/phone-screen.log"))
    }

    /// 上次手机连进来的时间
    public static func lastConnection(_ paths: SnugPaths) -> URL { paths.dataDirectory.appendingPathComponent("last-connection.json") }

    /// Snug 的设置，只读
    public static var snugConfig: URL { SnugPaths.standard.config }

    private static var library: URL { FileManager.default.urls(for: .libraryDirectory, in: .userDomainMask)[0] }
}
