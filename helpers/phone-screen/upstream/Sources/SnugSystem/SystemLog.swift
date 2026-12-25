// 用 `/usr/bin/log show` 读系统日志：推流日志的回看（CaptureLogWatcher）、远控自检的取证（RemoteCheckTools）共用一份
import Foundation
import SnugCore

public enum SystemLog {
    /// log show 没起来或失败了；description 是给日志、标准错误看的原因
    public struct Failure: Error, CustomStringConvertible {
        public let description: String
    }

    /// `log show --style ndjson <arguments>` 的输出。
    /// 标准错误并进同一根管子：分两根依次读的话，一根写满会把另一根卡死；解析只认 JSON 行，混进来的提示不影响
    public static func show(_ arguments: [String]) throws -> String {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/log")
        process.arguments = ["show", "--style", "ndjson"] + arguments
        let out = Pipe()
        process.standardOutput = out
        process.standardError = out
        do {
            try process.run()
        } catch {
            throw Failure(description: "log show 启动失败：\(error)")
        }
        let text = String(decoding: out.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        process.waitUntilExit()
        guard process.terminationStatus == 0 else {
            throw Failure(description: "log show 失败（状态 \(process.terminationStatus)）：\(text.suffix(500))")
        }
        return text
    }

    /// 回看最近 last（「4h」）这家抓屏进程推流相关的日志：原文和解析出的记录
    public static func capture(_ source: CaptureSource, last: String) throws -> (text: String, records: [CaptureLogRecord]) {
        let text = try show(["--last", last, "--predicate", source.predicate])
        var lines = CaptureLogLineBuffer(source)
        return (text, lines.feed(Data(text.utf8)) + lines.finish())
    }
}
