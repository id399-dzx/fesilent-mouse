// --check-remote asklink [小时]：连连控兼容自检（snug dev remote-check asklink 调）。收集事实交给 AskLinkCheck 判定、打出报告，
// 并把原始材料写进 ~/Library/Logs/Snug-asklink-check/（每次覆盖，见 RemoteCheckTools）：连连控的推流日志、上一次远程前后 AskLink 的全部日志、
// 这段时间的 Snug 日志、哪些程序链接了抓屏框架、此刻的屏。哪项不对直接看材料，不用再一步步复现。
// 只读：不碰连连控、不碰屏幕。连连控自己的日志在沙盒容器里，读它会弹授权框，不读
import Foundation
import RemoteAskLink
import SnugCore
import SnugSystem

@MainActor
package enum AskLinkCheckRun {
    package static func run(hours: Int) -> Int32 {
        let now = Date()
        let since = now.addingTimeInterval(-TimeInterval(hours) * 3600)
        var files: [String: String] = [:]

        let installed = RemoteCheckTools.installedApp(bundleID: AskLinkRemote.bundleID)
        let bundle = installed?.url, version = installed?.version
        let scan = bundle.map { RemoteCheckTools.scanBundle($0, for: RemoteCheckTools.captureNeedles) }
        let executables = scan?.programs.filter { ($0 as NSString).lastPathComponent == AskLinkRemote.process } ?? []
        let linkers = scan?.hits[CaptureCheck.frameworkName] ?? []
        files["asklink-binaries.txt"] = [bundle.map { "连连控：\($0.path)（\(version ?? "版本未知")）" } ?? "连连控：没装",
                                         "\(CaptureCheck.frameworkName)：\(linkers.joined(separator: "、"))",
                                         "\(AskLinkRemote.process)：\(executables.joined(separator: "、"))"].joined(separator: "\n")

        let captureLog = RemoteCheckTools.captureLog(AskLinkRemote.capture, hours: hours)
        files["asklink-capture.ndjson"] = captureLog?.text

        let snugLines = RemoteCheckTools.snugLog()
        let snug = SnugLogDigest(lines: snugLines, since: since, remote: AskLinkRemote.identity.logName)
        files["snug.log"] = SnugLogDigest.recent(snugLines, since: since).joined(separator: "\n")
        files["asklink-last-session.ndjson"] = RemoteCheckTools.lastSessionLog(AskLinkRemote.capture, snug: snug, now: now)
        files["displays.txt"] = RemoteCheckTools.displayLines().joined(separator: "\n")

        let process = AskLinkHost.pid().map { CaptureCheck.Process(pid: $0, start: RemoteCheckTools.processStart($0)) }
        let facts = AskLinkCheck.Facts(hours: hours, since: since, version: version, process: process, executables: executables,
                                       captureLinkers: linkers, capture: captureLog?.records, snugLog: snugLines.map(String.init),
                                       onlineSnugDisplays: RemoteCheckTools.onlineSnugDisplays())
        return RemoteCheckTools.conclude(AskLinkCheck.evaluate(facts), remote: AskLinkRemote.identity, hours: hours, at: now, files: files)
    }
}
