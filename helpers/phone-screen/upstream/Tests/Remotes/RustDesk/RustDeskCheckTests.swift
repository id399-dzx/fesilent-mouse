import Foundation
import RemoteRustDesk
import SnugCore
import Testing

private let since = Date(timeIntervalSince1970: 1_796_350_000) // 2026-12-03 18:06:40 -08:00，实测日志之前

/// Snug 日志的时间是本机的本地时间（和正式运行一样按当前时区写）
private func snug(_ date: Date, _ message: String) -> String {
    let f = DateFormatter()
    f.locale = Locale(identifier: "en_US_POSIX")
    f.dateFormat = "yyyy-MM-dd HH:mm:ss.SSS"
    return "[\(f.string(from: date))] [info] \(message)"
}

/// 实测日志里三次远程开始的时刻（18:59:47、19:09:14、19:09:45，-08:00）
private let sessionStarts = [1_796_353_187.4, 1_796_353_754.5, 1_796_353_785.3].map(Date.init(timeIntervalSince1970:))
private let detected = sessionStarts.map { snug($0.addingTimeInterval(0.5), "检测到 RustDesk 连入（推流=1路 距上次在场 0.00s）") }
private let snugScreens = [snug(sessionStarts[0], "「RustDesk实验屏」#123 已建好（540 宽）")]

private func facts(version: String? = RustDeskRemote.verifiedVersion, programs: [String] = ["Contents/MacOS/RustDesk", "Contents/MacOS/service"],
                   found: Set<String> = Set(RustDeskLogLine.sessionPhrases + RustDeskLogLine.displayPhrases), unwritable: [String] = [],
                   log: [[String]]? = nil, snugLog: [String] = detected + snugScreens,
                   config: String? = "[options]\ncustom-rendezvous-server = 'example.invalid'\n") throws -> RustDeskCheck.Facts {
    let log = try log ?? [RustDeskFixtures.log("rustdesk-log-20261203").map(String.init)]
    return RustDeskCheck.Facts(hours: 3, since: since, version: version, programs: programs, foundInProgram: found,
                               unwritableLogDirectories: unwritable, log: log, snugLog: snugLog, config: config)
}

private func item(_ title: String, in items: [RemoteCheck.Item]) -> RemoteCheck.Item? { items.first { $0.title == title } }

@Suite("RustDesk 兼容自检")
struct RustDeskCheckTests {
    @Test("一切照旧：逐项通过，推过的屏里认得出 Snug 的屏，退出码 0")
    func healthy() throws {
        let items = RustDeskCheck.evaluate(try facts())
        #expect(items.map(\.title) == ["RustDesk", "注入进程", "会话信号", "认屏信号", "ID 服务器", "远程记录", "推流屏"])
        #expect(items.allSatisfy { $0.status == .ok }, "\(items.filter { $0.status != .ok })")
        #expect(try #require(item("远程记录", in: items)).detail.contains("开推 3 次"))
        #expect(try #require(item("推流屏", in: items)).detail.contains("#123（Snug 的屏）"))
        #expect(RemoteCheck.exitCode(items) == 0)
    }

    @Test("没装：只报这一项，不通过")
    func notInstalled() throws {
        let items = RustDeskCheck.evaluate(try facts(version: nil))
        #expect(items.count == 1)
        #expect(items.first?.status == .fail)
    }

    @Test("程序里没了开推、停推、被控端起来那几句：会话信号不通过（判在场全靠它们）")
    func sessionSignalBroken() throws {
        let items = RustDeskCheck.evaluate(try facts(found: Set(RustDeskLogLine.displayPhrases)))
        #expect(item("会话信号", in: items)?.status == .fail)
        #expect(item("会话信号", in: items)?.detail.contains("Started ipc") == true)
        #expect(item("认屏信号", in: items)?.status == .ok)
        #expect(RemoteCheck.exitCode(items) == 1)
    }

    @Test("日志目录写不进（sudo 跑 RustDesk 建成了 root 的）：会话信号不通过，说清挪开哪个目录")
    func logDirectoryUnwritable() throws {
        let items = RustDeskCheck.evaluate(try facts(unwritable: ["~/Library/Logs/RustDesk"]))
        let signal = try #require(item("会话信号", in: items))
        #expect(signal.status == .fail)
        #expect(signal.detail.contains("~/Library/Logs/RustDesk") && signal.detail.contains("重开 RustDesk"))
        #expect(RemoteCheck.exitCode(items) == 1)
    }

    @Test("主程序改了名：注入进程不通过（手势全部退成原样放行）")
    func injectorRenamed() throws {
        #expect(item("注入进程", in: RustDeskCheck.evaluate(try facts(programs: ["Contents/MacOS/RustDeskApp"])))?.status == .fail)
    }

    @Test("认推流屏的几句改了写法：只提醒（判在场不靠它们）")
    func phrasesChanged() throws {
        let items = RustDeskCheck.evaluate(try facts(found: Set(RustDeskLogLine.sessionPhrases)))
        #expect(item("认屏信号", in: items)?.status == .warn)
        #expect(item("会话信号", in: items)?.status == .ok)
    }

    @Test("被控端进程重新起来：之前没停的推流不算还在，之后的开推算新的一次远程")
    func serverRestart() throws {
        let log = ["[2026-12-03 19:00:00.000000 -08:00] INFO [src/server/video_service.rs:1043] new video service: monitor0",
                   "[2026-12-03 19:00:01.000000 -08:00] INFO [src/ipc.rs:776] Started ipc server at path: /tmp/RustDesk-501/ipc",
                   "[2026-12-03 19:00:01.500000 -08:00] INFO [src/server/video_service.rs:1043] new video service: monitor0"]
        let sessions = try #require(item("远程记录", in: RustDeskCheck.evaluate(try facts(log: [log], snugLog: []))))
        #expect(sessions.detail.contains("开推 2 次"))
    }

    @Test("两份日志按时刻合起来核对：停推和再开推之间另一份里被控端重新起来，再开推算新的一次（只按拼接的先后会算成同一次）")
    func logsMergedByTime() throws {
        let root = ["[2026-12-03 19:00:00.000000 -08:00] INFO [src/server/video_service.rs:1043] new video service: monitor0",
                    "[2026-12-03 19:00:10.000000 -08:00] INFO [src/server/video_service.rs:1055] stop video service: monitor0",
                    "[2026-12-03 19:00:11.000000 -08:00] INFO [src/server/video_service.rs:1043] new video service: monitor0"]
        let server = ["[2026-12-03 19:00:10.500000 -08:00] INFO [src/ipc.rs:776] Started ipc server at path: /tmp/RustDesk-501/ipc"]
        let sessions = try #require(item("远程记录", in: RustDeskCheck.evaluate(try facts(log: [root, server], snugLog: []))))
        #expect(sessions.detail.contains("开推 2 次"))
    }

    @Test("Snug 有一次没认出连入：列出那次的时刻，提醒")
    func missedSession() throws {
        let items = RustDeskCheck.evaluate(try facts(snugLog: Array(detected.dropLast()) + snugScreens))
        let sessions = try #require(item("远程记录", in: items))
        #expect(sessions.status == .warn)
        #expect(sessions.detail.contains("Snug 认出 2 次"))
    }

    @Test("回看期间没写过日志（没有远程）、日志目录读不了：远程记录提醒，说法不同，不报推流屏")
    func nothingToCompare() throws {
        let olderSessions = try #require(item("远程记录", in: RustDeskCheck.evaluate(try facts(log: [[]]))))
        #expect(olderSessions.status == .warn && olderSessions.detail.contains("回看起点之前"))
        let quiet = RustDeskCheck.evaluate(try facts(log: [[]], snugLog: []))
        #expect(item("远程记录", in: quiet)?.status == .warn)
        #expect(item("远程记录", in: quiet)?.detail.contains("没有远程") == true)
        #expect(item("推流屏", in: quiet) == nil)
        var missing = try facts()
        missing.log = nil
        let unreadable = try #require(item("远程记录", in: RustDeskCheck.evaluate(missing)))
        #expect(unreadable.status == .warn)
        #expect(unreadable.detail.contains("读不了"))
    }

    @Test("取证材料只留回看起点之后、认得出的行：别的句子（带对方地址的）、续行、更早的都不留")
    func evidence() {
        let kept = "[2026-12-03 19:00:16.252131 -08:00] INFO [src/server/video_service.rs:1043] new video service: monitor2"
        let lines = ["[2026-12-03 18:00:00.000000 -08:00] INFO [src/server/video_service.rs:1043] new video service: monitor0",
                     "[2026-12-03 19:00:15.000000 -08:00] INFO [src/server/connection.rs:1] Connection opened from peer",
                     "    at src/server/connection.rs:1507", kept]
        #expect(RustDeskCheck.evidence(lines, since: since) == [kept])
    }

    @Test("没设自建 ID 服务器：提醒只支持自建服务器；读不到配置只说明")
    func server() throws {
        let official = RustDeskCheck.evaluate(try facts(config: "[options]\ncustom-rendezvous-server = ''\n"))
        #expect(item("ID 服务器", in: official)?.status == .warn)
        #expect(item("ID 服务器", in: RustDeskCheck.evaluate(try facts(config: nil)))?.status == .info)
    }

    @Test("配置里只认 [options] 下那一项有没有值：别处同名的、空值都不算")
    func ownServer() {
        #expect(RustDeskCheck.usesOwnServer(config: "rendezvous_server = 'a:21116'\n\n[options]\nkey = 'k'\ncustom-rendezvous-server = 'a'\n"))
        #expect(!RustDeskCheck.usesOwnServer(config: "custom-rendezvous-server = 'a'\n[options]\nkey = 'k'\n"))
        #expect(!RustDeskCheck.usesOwnServer(config: "[options]\ncustom-rendezvous-server = ''\n"))
        #expect(!RustDeskCheck.usesOwnServer(config: "[options]\n[other]\ncustom-rendezvous-server = 'a'\n"))
        #expect(!RustDeskCheck.usesOwnServer(config: ""))
    }
}
