import Foundation
import RemoteToDesk
import SnugCore

/// ToDesk 的推流日志夹具：2026-12-09 本机录的（安卓模拟器当控制端），按正式运行的过滤条件只留推流相关的四类行，
/// 只保留时间、类型、子系统、进程路径、进程号和消息正文。
/// 1845：18:45:49 连上先推主屏 1；会话中加了实验屏 34（18:46:51，没列屏），18:47:32 切到 34；
/// 18:53:57 加 35、18:55:57 加 36（加屏后约 0.3 秒各列一遍屏，不开推），18:55:01 切到 35，18:57:15 切到 36；
/// 18:58:55.9 撤掉全部实验屏，正在推的 36 停流，18:58:57.2 自动改推主屏 1；18:59:45 断开
enum ToDeskFixtures {
    /// todesk-<name>.ndjson 的每一行
    static func lines(_ name: String) throws -> [String] {
        guard let url = Bundle.module.url(forResource: "todesk-\(name)", withExtension: "ndjson", subdirectory: "Fixtures") else {
            throw CocoaError(.fileNoSuchFile)
        }
        return try String(contentsOf: url, encoding: .utf8).split(separator: "\n").map(String.init)
    }

    /// 按 ToDesk 的抓屏方式解析
    static func records(_ name: String) throws -> [CaptureLogRecord] {
        let parser = CaptureLogParser(ToDeskRemote.capture)
        return try lines(name).compactMap { parser.parse(line: $0) }
    }

    /// 用和日志同样格式的字符串写断言里的时刻，一眼能对上夹具
    static func ts(_ s: String) -> Date {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "yyyy-MM-dd HH:mm:ss.SSSZ"
        return f.date(from: "2026-12-09 \(s)-0800")!
    }
}
