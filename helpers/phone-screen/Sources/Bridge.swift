// 和主程序来往的管道，消息格式见 Core/BridgeMessages.swift
import Foundation
import PhoneScreenCore
import SnugCore

@MainActor
final class Bridge {
    private var last: StateMessage?

    init() {
        // 主程序没了以后再写会收到 SIGPIPE，默认当场结束进程：窗口就没人放回去了
        _ = fcntl(STDOUT_FILENO, F_SETNOSIGPIPE, 1)
    }

    /// 读命令，直到读完：主程序退出、崩溃、被强制结束，管道都会断开，等同让组件退出
    func listen(_ handler: @escaping @MainActor @Sendable (Command) -> Void) {
        let thread = Thread {
            var lines = LineBuffer()
            var bytes = [UInt8](repeating: 0, count: 4096)
            while true {
                let count = read(STDIN_FILENO, &bytes, bytes.count)
                if count < 0, errno == EINTR { continue }
                if count <= 0 { Log.info("主程序断开了") }
                let commands = count > 0 ? lines.append(Data(bytes[..<count])).compactMap(Command.parse) : [.quit]
                for command in commands {
                    DispatchQueue.main.async { MainActor.assumeIsolated { handler(command) } }
                }
                if count <= 0 { return }
            }
        }
        thread.name = "phone-screen.stdin"
        thread.start()
    }

    /// 和上一条一样的不重复发
    func send(_ message: StateMessage) {
        guard message != last else { return }
        last = message
        var bytes = Data((message.line + "\n").utf8)
        while !bytes.isEmpty {
            let count = bytes.withUnsafeBytes { write(STDOUT_FILENO, $0.baseAddress, $0.count) }
            if count < 0, errno == EINTR { continue }
            // 写不出去说明主程序不在了，读的那头会收到结尾
            guard count > 0 else { return }
            bytes.removeFirst(count)
        }
    }
}
