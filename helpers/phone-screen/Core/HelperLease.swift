// 借一个帮手进程办事，办到什么时候由我们定：关掉它的标准输入，它就该退出。
// 我们没了（崩溃、被强制结束）管道也会断，它一样会退出，不会留下没人管的帮手
import Foundation
import os
import SnugCore

@MainActor
public final class HelperLease {
    private let process = Process()
    private let input = Pipe()
    private let output = Pipe()
    private let spoke = OSAllocatedUnfairLock(initialState: false)

    public init(_ executable: URL, _ arguments: [String]) throws {
        process.executableURL = executable
        process.arguments = arguments
        process.standardInput = input
        process.standardOutput = output
        output.fileHandleForReading.readabilityHandler = { [spoke] handle in
            // 读到结尾还挂着，系统会不停地回调
            if handle.availableData.isEmpty { handle.readabilityHandler = nil } else { spoke.withLock { $0 = true } }
        }
        try process.run()
    }

    public var isRunning: Bool { process.isRunning }

    /// 它打出一行就是办成了；没打就退出，或过了 limit 秒还没打，是没办成
    public func started(within limit: TimeInterval) async -> Bool {
        let deadline = Self.now + limit
        while Self.now < deadline {
            if spoke.withLock({ $0 }) { return true }
            if !process.isRunning { return false }
            await Self.pause()
        }
        return false
    }

    /// 让它退出，过 patience 秒还在就强制结束；返回时它一定不在了。交回是不是它自己退的
    @discardableResult
    public func end(patience: TimeInterval) async -> Bool {
        try? input.fileHandleForWriting.close()
        let deadline = Self.now + patience
        while process.isRunning, Self.now < deadline { await Self.pause() }
        guard process.isRunning else { return true }
        Log.warn("帮手进程 \(process.processIdentifier) 过了 \(patience) 秒没退出，强制结束")
        kill(process.processIdentifier, SIGKILL)
        process.waitUntilExit()
        return false
    }

    private static var now: TimeInterval { ProcessInfo.processInfo.systemUptime }
    private static func pause() async { try? await Task.sleep(for: .milliseconds(20)) }
}
