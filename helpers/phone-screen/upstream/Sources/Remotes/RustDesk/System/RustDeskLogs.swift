// RustDesk 的日志文件（格式见 RustDeskLogLine）。被控端在哪个进程跑，推流的几行就写在哪个目录：
// 没装服务时是界面进程，写 ~/Library/Logs/RustDesk/；装了服务是 `RustDesk --server`，写同目录下的 server/（src/core_main.rs）。
// 两处都跟着读，按时刻合起来（见 RustDeskStreams）：不跑被控端的那份不会有推流的行
import Foundation

enum RustDeskLogs {
    static let directory = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/Logs/RustDesk")
    static let directories = [directory, directory.appendingPathComponent("server")]
    /// 正在写的那几份：运行时跟着读新追加的行（LogTail），头一次从头读整份
    static let current = directories.map { $0.appendingPathComponent("RustDesk_rCURRENT.log") }

    /// 在却写不进的日志目录（多半是 sudo 跑 RustDesk 时建成了 root 的）：RustDesk 和 Snug 是同一个用户，Snug 写不进它也写不进，
    /// 日志就没了、认不出远程。还没有的不算：RustDesk 头一次跑时自己建。路径缩成 ~ 开头，报告里不带用户名
    static func unwritable() -> [String] {
        directories.filter { FileManager.default.fileExists(atPath: $0.path) && !FileManager.default.isWritableFile(atPath: $0.path) }
            .map { ($0.path as NSString).abbreviatingWithTildeInPath }
    }

    /// 自检回看：每个目录 since 之后写过的几份（滚动出去的改名加了时间戳，RustDesk_r2026-12-03_07-13-53.log），原文按时间顺序拼起来，一个目录一份。
    /// 这段时间 RustDesk 没写过日志为空；两个目录都读不了（没装过、没权限）为 nil。有却读不了的文件在标准错误说明
    static func lines(since: Date) -> [[String]]? {
        var logs: [[String]] = []
        for directory in directories {
            guard let urls = try? FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: [.contentModificationDateKey]) else { continue }
            var files: [(url: URL, modified: Date)] = []
            for url in urls where url.lastPathComponent.hasPrefix("RustDesk_r") && url.pathExtension == "log" {
                guard let modified = try? url.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate,
                      modified >= since else { continue }
                files.append((url, modified))
            }
            var lines: [String] = []
            for file in files.sorted(by: { $0.modified < $1.modified }) {
                do {
                    // 末尾可能有写了一半的多字节字符：按字节解码，不让它连累前面的行
                    lines += String(decoding: try Data(contentsOf: file.url), as: UTF8.self).split(separator: "\n").map(String.init)
                } catch {
                    FileHandle.standardError.write(Data("读不了 \(file.url.path)：\(error)\n".utf8))
                }
            }
            logs.append(lines)
        }
        return logs.isEmpty ? nil : logs
    }
}
