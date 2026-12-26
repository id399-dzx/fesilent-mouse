// 手机屏开着时自动关掉不能一起运行的 App（F-1107）：什么时候请它退出，等多久算关不掉。真去请的在 Sources/Conflicts.swift
import Foundation

public struct Eviction: Sendable {
    /// 上游收尾最多 15 秒（QuitFlow.userQuitTimeout），多等几秒
    public static let patience: TimeInterval = 20
    /// 刚启动的 App 可能没听见，隔几秒再请一次；它已经在收尾的话，多请几次没有影响
    public static let interval: TimeInterval = 3

    public enum Step: Equatable, Sendable {
        /// 没有在运行的，可以开始
        case clear
        /// 现在请它退出，过会儿再来看
        case ask
        /// 刚请过，过会儿再来看
        case wait
        /// 等够了还在，交给用户
        case giveUp
    }

    private var pids: Set<Int32> = []
    private var began: TimeInterval = 0
    private var asked: TimeInterval = 0

    public init() {}

    /// running：此刻在运行的那几个进程
    public mutating func look(_ running: Set<Int32>, now: TimeInterval) -> Step {
        guard running == pids else {
            pids = running
            (began, asked) = (now, now)
            return running.isEmpty ? .clear : .ask
        }
        guard !running.isEmpty else { return .clear }
        guard now - began < Self.patience else { return .giveUp }
        guard now - asked >= Self.interval else { return .wait }
        asked = now
        return .ask
    }
}
