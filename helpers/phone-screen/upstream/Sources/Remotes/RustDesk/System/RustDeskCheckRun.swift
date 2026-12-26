// --check-remote rustdesk [小时]：RustDesk 兼容自检（snug dev remote-check rustdesk 调）。收集事实交给 RustDeskCheck 判定、打出报告，
// 并把原始材料写进 ~/Library/Logs/Snug-rustdesk-check/（每次覆盖，见 RemoteCheckTools）：程序里找没找到 Snug 认的那几句、
// 这段时间 Snug 的日志和此刻的屏。RustDesk 的日志里有对方地址、服务器地址和本机 ID，取证材料只放 Snug 认的那几行；配置一个字都不写。
// 只读：不碰 RustDesk、不碰屏幕
import Foundation
import RemoteRustDesk
import SnugCore
import SnugSystem

@MainActor
package enum RustDeskCheckRun {
    static let config = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/Preferences/com.carriez.RustDesk/RustDesk2.toml")

    package static func run(hours: Int) -> Int32 {
        let now = Date()
        let since = now.addingTimeInterval(-TimeInterval(hours) * 3600)
        var files: [String: String] = [:]

        let installed = RemoteCheckTools.installedApp(bundleID: RustDeskRemote.bundleID)
        let sought = RustDeskLogLine.sessionPhrases + RustDeskLogLine.displayPhrases
        let scan = installed.map { RemoteCheckTools.scanBundle($0.url, for: sought.reduce(into: [:]) { $0[$1] = Data($1.utf8) }) }
        files["rustdesk-program.txt"] = ([installed.map { "RustDesk：\($0.url.path)（\($0.version ?? "版本未知")）" } ?? "RustDesk：没装"]
            + sought.map { "「\($0)」：\(scan?.hits[$0]?.joined(separator: "、") ?? "没找到")" }).joined(separator: "\n")

        let log = RustDeskLogs.lines(since: since)
        if let log { files["rustdesk.log"] = log.map { RustDeskCheck.evidence($0, since: since).joined(separator: "\n") }.joined(separator: "\n") }
        let snugLines = RemoteCheckTools.snugLog()
        files["snug.log"] = SnugLogDigest.recent(snugLines, since: since).joined(separator: "\n")
        files["displays.txt"] = RemoteCheckTools.displayLines().joined(separator: "\n")

        let facts = RustDeskCheck.Facts(hours: hours, since: since, version: installed.map { $0.version ?? "未知" }, programs: scan?.programs ?? [],
                                        foundInProgram: Set(scan?.hits.keys.map { $0 } ?? []),
                                        unwritableLogDirectories: RustDeskLogs.unwritable(), log: log,
                                        snugLog: snugLines.map(String.init), config: try? String(contentsOf: config, encoding: .utf8))
        return RemoteCheckTools.conclude(RustDeskCheck.evaluate(facts), remote: RustDeskRemote.identity, hours: hours, at: now, files: files)
    }
}
