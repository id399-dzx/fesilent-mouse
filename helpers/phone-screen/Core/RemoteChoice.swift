// 手机会从哪家远控连进来（F-1108）：画面比例、要不要提前备屏、界面上说哪家，都按它。装没装、开没开由 Sources/HelperState.swift 去看
import SnugCore

/// 一家远控此刻的情况
public struct RemotePresence: Equatable, Sendable {
    public var remote: RemoteIdentity
    public var installed: Bool
    /// 主界面或后台在运行，手机连得进来
    public var running: Bool

    public init(remote: RemoteIdentity, installed: Bool, running: Bool) {
        self.remote = remote
        self.installed = installed
        self.running = running
    }
}

extension [RemotePresence] {
    /// 正连着的那家；不在远程时是开着的，都没开是装着的，都没装是排在最前的。同样的有好几家，取上次用的
    /// - last: 上次用的那家（界面上的名字）
    public func likely(connected: RemoteIdentity?, last: String?) -> RemotePresence? {
        if let connected, let app = first(where: { $0.remote == connected }) { return app }
        for group in [filter(\.running), filter(\.installed)] {
            if let app = group.first(where: { $0.remote.displayName == last }) ?? group.first { return app }
        }
        return first
    }

    /// 装着的远控开推流时都会往系统日志里写，我们听得到，不用每拍去看（F-1118）
    public var logCapture: Bool { allSatisfy { !$0.installed || Self.loggers.contains($0.remote.logName) } }
    private static var loggers: Set<String> { ["UU", "AskLink", "ToDesk"] }

    /// 有开着的远控只在连上那一刻认屏：屏得先备好，连上以后再建，那次连接就选不到
    public var needScreenReady: Bool { contains { $0.running && $0.remote.screenDiscovery == .perConnection } }
}

extension StateMessage.Host {
    public init(_ app: RemotePresence) {
        self.init(name: app.remote.displayName, state: app.running ? .running : app.installed ? .closed : .missing)
    }
}
