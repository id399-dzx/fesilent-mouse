// --check-remote todesk [小时]：ToDesk 兼容自检（snug dev remote-check todesk 调）。收集事实交给 ToDeskCheck 判定、打出报告，
// 并把原始材料写进 ~/Library/Logs/Snug-todesk-check/（每次覆盖，见 RemoteCheckTools）：会话进程的推流日志、上一次远程前后它的全部日志、
// 这段时间的 Snug 日志、哪些程序链接了抓屏框架、此刻的屏。哪项不对直接看材料，不用再一步步复现。
// 只读：不碰 ToDesk、不碰屏幕。ToDesk 自己的日志只有 root 能读，不读
import Foundation
import RemoteToDesk
import SnugCore
import SnugSystem

@MainActor
package enum ToDeskCheckRun {
    package static func run(hours: Int) -> Int32 {
        let now = Date()
        let since = now.addingTimeInterval(-TimeInterval(hours) * 3600)
        var files: [String: String] = [:]

        let installed = RemoteCheckTools.installedApp(bundleID: ToDeskRemote.bundleID)
        let bundle = installed?.url, version = installed?.version
        let scan = bundle.map { RemoteCheckTools.scanBundle($0, for: RemoteCheckTools.captureNeedles) }
        let sessionPrograms = scan?.programs.filter { ($0 as NSString).lastPathComponent == ToDeskRemote.sessionProcess } ?? []
        let linkers = scan?.hits[CaptureCheck.frameworkName] ?? []
        files["todesk-binaries.txt"] = [bundle.map { "ToDesk：\($0.path)（\(version ?? "版本未知")）" } ?? "ToDesk：没装",
                                        "\(CaptureCheck.frameworkName)：\(linkers.joined(separator: "、"))",
                                        "\(ToDeskRemote.sessionProcess)：\(sessionPrograms.joined(separator: "、"))"].joined(separator: "\n")

        let captureLog = RemoteCheckTools.captureLog(ToDeskRemote.capture, hours: hours)
        files["todesk-capture.ndjson"] = captureLog?.text

        let snugLines = RemoteCheckTools.snugLog()
        let snug = SnugLogDigest(lines: snugLines, since: since, remote: ToDeskRemote.identity.logName)
        files["snug.log"] = SnugLogDigest.recent(snugLines, since: since).joined(separator: "\n")
        files["todesk-last-session.ndjson"] = RemoteCheckTools.lastSessionLog(ToDeskRemote.capture, snug: snug, now: now)
        files["displays.txt"] = RemoteCheckTools.displayLines().joined(separator: "\n")

        let facts = ToDeskCheck.Facts(hours: hours, since: since, version: version, sessionPrograms: sessionPrograms, captureLinkers: linkers,
                                      capture: captureLog?.records, snugLog: snugLines.map(String.init),
                                      onlineSnugDisplays: RemoteCheckTools.onlineSnugDisplays())
        return RemoteCheckTools.conclude(ToDeskCheck.evaluate(facts), remote: ToDeskRemote.identity, hours: hours, at: now, files: files)
    }
}
