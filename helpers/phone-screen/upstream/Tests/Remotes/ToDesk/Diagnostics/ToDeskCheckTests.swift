import Foundation
import Testing
@testable import RemoteToDesk
@testable import SnugCore

/// 夹具 1845 那次连接；实验屏 34、35、36 当作 Snug 的屏（都推过）
private let remoteStart = ToDeskFixtures.ts("18:45:49.500")

private func logLine(_ date: Date, _ message: String) -> String {
    let f = DateFormatter()
    f.locale = Locale(identifier: "en_US_POSIX")
    f.dateFormat = "yyyy-MM-dd HH:mm:ss.SSS"
    return "[\(f.string(from: date))] [info] \(message)"
}

/// 每次连入一行信号、每次远程一行开始，屏编号各一行。会话和连入的行用正式的 logLine 生成，跟着产出方的写法走
private func snugLog(sessions: [Date] = [remoteStart], displays: [DisplayID] = [34, 35, 36]) -> [String] {
    let signals = sessions.map { _ in
        let evidence = ToDeskSignals(sessionRunning: true, capture: CaptureSample(active: true, display: nil, listed: nil)).description
        return logLine(remoteStart, ConnectionTracker.logLine(.connected(controllers: []), remote: ToDeskRemote.identity.logName,
                                                              evidence: evidence, sincePresent: 0, quietLeft: nil))
    }
    return signals + sessions.map { logLine($0, SessionTransition.began(controllers: []).logLine) }
        + displays.map { logLine(remoteStart, "「Snug 手机屏」#\($0) 已建好（540 宽）") }
}

private let sessionProgram = "Contents/Helpers/ToDesk_Session.app/Contents/MacOS/ToDesk_Session"

private func facts(version: String? = ToDeskCheck.verifiedVersion, sessionPrograms: [String] = [sessionProgram],
                   linkers: [String] = [sessionProgram], capture: [CaptureLogRecord]?, snug: [String] = snugLog()) -> ToDeskCheck.Facts {
    ToDeskCheck.Facts(hours: 4, since: remoteStart - 4 * 3600, version: version, sessionPrograms: sessionPrograms,
                      captureLinkers: linkers, capture: capture, snugLog: snug, onlineSnugDisplays: [])
}

private func item(_ title: String, in items: [RemoteCheck.Item]) -> RemoteCheck.Item? { items.first { $0.title == title } }

@Suite("ToDesk 兼容自检 ToDeskCheck")
struct ToDeskCheckTests {
    @Test("一切照旧：没有问题，切到 Snug 的屏认得出")
    func healthy() throws {
        let items = ToDeskCheck.evaluate(facts(capture: try ToDeskFixtures.records("1845")))
        #expect(items.allSatisfy { $0.status == .ok || $0.status == .info }, "\(items.map { "\($0.title) \($0.status) \($0.detail)" })")
        #expect(item("推流屏", in: items)?.detail.contains("Snug 的屏 #34、#35、#36") == true)
        #expect(items.map(\.title) == ["ToDesk", "会话进程", "推流框架", "推流日志", "推流屏"])
    }

    @Test("会话进程每次连接都换：回看时间内别的会话进程打的推流记录照样认，核对范围按小时数写")
    func everySessionProcessCounts() throws {
        let records = try ToDeskFixtures.records("1845").map { CaptureLogRecord(date: $0.date, event: $0.event, processID: 1) }
        let items = ToDeskCheck.evaluate(facts(capture: records))
        #expect(item("推流日志", in: items)?.status == .ok)
        #expect(item("ToDesk", in: items)?.detail.contains("最近 4 小时") == true)
    }

    @Test("没装：只报一项")
    func notInstalled() {
        let items = ToDeskCheck.evaluate(facts(version: nil, capture: nil))
        #expect(items.count == 1 && items[0].status == .fail)
    }

    @Test("包里没有会话进程 ToDesk_Session：不通过")
    func sessionProcessMissing() throws {
        let items = ToDeskCheck.evaluate(facts(sessionPrograms: [], capture: try ToDeskFixtures.records("1845")))
        #expect(item("会话进程", in: items)?.status == .fail)
    }

    @Test("推流日志认不出推流开始：不通过，讲明丢的是推的屏、连接检测不受影响；不出共用的「连接检测」一项（ToDesk 连接检测不靠推流）")
    func captureUnrecognized() throws {
        let items = ToDeskCheck.evaluate(facts(capture: []))
        let log = try #require(item("推流日志", in: items))
        #expect(log.status == .fail)
        #expect(log.detail.contains("认不出推的屏") && log.detail.contains("连接检测不靠推流") && !log.detail.contains("连接检测只剩"))
        #expect(item("连接检测", in: items) == nil)
    }

    @Test("没有程序链接 ScreenCaptureKit：不通过，讲明丢的是推的屏、连接检测不受影响")
    func frameworkMissing() throws {
        var f = facts(capture: try ToDeskFixtures.records("1845"))
        f.captureLinkers = []
        let framework = try #require(item("推流框架", in: ToDeskCheck.evaluate(f)))
        #expect(framework.status == .fail)
        #expect(framework.detail.contains("认不出推的屏") && !framework.detail.contains("连接检测只剩"))
    }
}
