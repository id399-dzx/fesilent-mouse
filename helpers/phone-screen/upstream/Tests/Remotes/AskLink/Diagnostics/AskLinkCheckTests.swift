import Foundation
import Testing
@testable import RemoteAskLink
@testable import SnugCore

/// 夹具 0225 02:27:17 那次连接；实验屏 55、56 当作 Snug 的屏（后来推过）
private let remoteStart = AskLinkFixtures.ts("02:27:17.300")

private func logLine(_ date: Date, _ message: String) -> String {
    let f = DateFormatter()
    f.locale = Locale(identifier: "en_US_POSIX")
    f.dateFormat = "yyyy-MM-dd HH:mm:ss.SSS"
    return "[\(f.string(from: date))] [info] \(message)"
}

/// 每次连入一行信号、每次远程一行开始，屏编号各一行。会话和连入的行用正式的 logLine 生成，跟着产出方的写法走
private func snugLog(sessions: [Date] = [remoteStart], displays: [DisplayID] = [55, 56], captures: [Bool?]? = nil) -> [String] {
    let signals = (captures ?? sessions.map { _ in true }).map { capture in
        let sample = CaptureSample(active: capture, display: nil, listed: nil)
        let evidence = AskLinkSignals(overlayVisible: false, capture: sample).description
        return logLine(remoteStart, ConnectionTracker.logLine(.connected(controllers: []), remote: AskLinkRemote.identity.logName,
                                                              evidence: evidence, sincePresent: 0, quietLeft: nil))
    }
    return signals + sessions.map { logLine($0, SessionTransition.began(controllers: []).logLine) }
        + displays.map { logLine(remoteStart, "「Snug 手机屏」#\($0) 已建好（540 宽）") }
}

private func facts(version: String? = AskLinkCheck.verifiedVersion,
                   process: CaptureCheck.Process? = CaptureCheck.Process(pid: AskLinkFixtures.pid, start: nil),
                   executables: [String] = ["Contents/MacOS/AskLink"], linkers: [String] = ["Contents/MacOS/AskLink"],
                   capture: [CaptureLogRecord]?, snug: [String] = snugLog()) -> AskLinkCheck.Facts {
    AskLinkCheck.Facts(hours: 4, since: remoteStart - 4 * 3600, version: version, process: process, executables: executables,
                       captureLinkers: linkers, capture: capture, snugLog: snug, onlineSnugDisplays: [])
}

private func item(_ title: String, in items: [RemoteCheck.Item]) -> RemoteCheck.Item? { items.first { $0.title == title } }

@Suite("连连控兼容自检 AskLinkCheck")
struct AskLinkCheckTests {
    @Test("一切照旧：没有问题，切到 Snug 的屏认得出（没有单独的声音流，不要求另认）")
    func healthy() throws {
        let items = AskLinkCheck.evaluate(facts(capture: try AskLinkFixtures.records("0225")))
        #expect(items.allSatisfy { $0.status == .ok || $0.status == .info }, "\(items.map { "\($0.title) \($0.status) \($0.detail)" })")
        #expect(item("推流屏", in: items)?.status == .ok)
        #expect(item("推流屏", in: items)?.detail.contains("Snug 的屏 #55、#56") == true)
        #expect(item("连接检测", in: items)?.status == .ok)
        #expect(items.map(\.title) == ["连连控", "主程序", "推流框架", "推流日志", "推流屏", "连接检测"])
    }

    @Test("没装：只报一项")
    func notInstalled() {
        let items = AskLinkCheck.evaluate(facts(version: nil, capture: nil))
        #expect(items.count == 1 && items[0].status == .fail)
    }

    @Test("主程序：包里没有 AskLink 不通过；没在运行提醒打开")
    func mainProcess() throws {
        let records = try AskLinkFixtures.records("0225")
        #expect(item("主程序", in: AskLinkCheck.evaluate(facts(executables: [], capture: records)))?.status == .fail)
        #expect(item("主程序", in: AskLinkCheck.evaluate(facts(process: nil, capture: records)))?.status == .warn)
    }

    @Test("推流信号一次都没亮：连接检测不通过，点名只剩浮窗")
    func captureNeverLit() throws {
        let items = AskLinkCheck.evaluate(facts(capture: try AskLinkFixtures.records("0225"), snug: snugLog(captures: [false])))
        #expect(item("连接检测", in: items)?.status == .fail)
        #expect(item("连接检测", in: items)?.detail.contains(AskLinkCheck.fallback) == true)
    }
}
