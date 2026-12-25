import Foundation
import RemoteAskLink
import SnugCore

/// 连连控的推流日志夹具：2026-11-30 本机录的（安卓模拟器当控制端），按正式运行的过滤条件只留推流相关的四类行，
/// 只保留时间、类型、子系统、进程路径、进程号和消息正文。
/// 0225：录制从一次连接中途开始（02:26:11 先切到外接屏 5）；02:27:06 断开，02:27:17 带着实验屏 54 重连，列出 54、1、5；
/// 会话中加了 55（02:27:45），02:27:56 切到 5 时列出了 55、控制端的列表却没变；撤掉 54 后 02:28:31 选 Monitor2 推的是 55；
/// 02:29:20 断开，02:29:39 带着设为主屏的实验屏 56 重连，连上先推 56；02:36:32 断开
enum AskLinkFixtures {
    /// 夹具里的连连控进程号
    static let pid: pid_t = 91833

    /// asklink-<name>.ndjson 的每一行
    static func lines(_ name: String) throws -> [String] {
        guard let url = Bundle.module.url(forResource: "asklink-\(name)", withExtension: "ndjson", subdirectory: "Fixtures") else {
            throw CocoaError(.fileNoSuchFile)
        }
        return try String(contentsOf: url, encoding: .utf8).split(separator: "\n").map(String.init)
    }

    /// 按连连控的抓屏方式解析
    static func records(_ name: String) throws -> [CaptureLogRecord] {
        let parser = CaptureLogParser(AskLinkRemote.capture)
        return try lines(name).compactMap { parser.parse(line: $0) }
    }

    /// 用和日志同样格式的字符串写断言里的时刻，一眼能对上夹具
    static func ts(_ s: String) -> Date {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "yyyy-MM-dd HH:mm:ss.SSSZ"
        return f.date(from: "2026-11-30 \(s)-0800")!
    }
}
