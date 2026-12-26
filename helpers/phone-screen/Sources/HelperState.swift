// 组件自己的几样状态：和谁冲突、远控开没开、上次连接。上游的状态在 AppState；两边一变，都由 HelperDelegate 报给主程序
import AppKit
import Observation
import PhoneScreenCore
import SnugCore

@MainActor
@Observable
final class HelperState {
    /// 正在运行、不能一起用的 App
    var conflict: String?
    /// 已经请它退出，还在等
    var closing = false
    private(set) var host = Hosts.current
    private(set) var lastConnected: Date?

    @ObservationIgnored private var last: LastConnection
    @ObservationIgnored private var watch: AppWatch?

    init(paths: SnugPaths) {
        last = LastConnection(PhoneScreenPaths.lastConnection(paths))
        lastConnected = last.at
        watch = Hosts.watch { [weak self] in
            let now = Hosts.current
            guard let self, now != host else { return }
            Log.info("\(now.name) \(now.state.title)")
            host = now
        }
    }

    /// 手机连没连着；连上的那一刻记下时间
    func note(connected: Bool) {
        last.note(connected: connected)
        if lastConnected != last.at { lastConnected = last.at }
    }
}

/// 手机靠它们连进来：登记的各家远控
@MainActor
enum Hosts {
    static var current: StateMessage.Host {
        StateMessage.Host.pick(Remotes.all.map(\.identity).map {
            .init(name: $0.displayName, installed: app(of: $0) != nil, running: !running($0).isEmpty)
        })
    }

    static func watch(_ onChange: @escaping @MainActor () -> Void) -> AppWatch {
        let all = Remotes.all.map(\.identity)
        return AppWatch(all.reduce(into: []) { $0.formUnion($1.bundleIDs) }, executables: Set(all.map(\.injector.executableName)), onChange: onChange)
    }

    /// 打开装着的那家
    static func open() {
        guard let remote = Remotes.all.map(\.identity).first(where: { app(of: $0) != nil }), let url = app(of: remote) else {
            return Log.warn("这台 Mac 上没有装远控，没有可打开的")
        }
        NSWorkspace.shared.openApplication(at: url, configuration: NSWorkspace.OpenConfiguration()) { _, error in
            if let error { Log.error("打开 \(remote.displayName) 失败：\(error)") } else { Log.info("已打开 \(remote.displayName)") }
        }
    }

    /// 主界面退了、后台还在，手机照样连得进来：两样有一样就算开着
    private static func running(_ remote: RemoteIdentity) -> [NSRunningApplication] {
        AppWatch.running(remote.bundleIDs, executables: [remote.injector.executableName])
    }

    private static func app(of remote: RemoteIdentity) -> URL? {
        remote.bundleIDs.lazy.compactMap { NSWorkspace.shared.urlForApplication(withBundleIdentifier: $0) }.first
    }
}

extension StateMessage.Host.State {
    fileprivate var title: String {
        switch self {
        case .running: "开着"
        case .closed: "没有打开"
        case .missing: "没有安装"
        }
    }
}
