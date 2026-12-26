import Foundation
import RemoteRustDesk
import SnugCore
import Testing

private func events(_ lines: [Substring]) -> [RustDeskLogLine.Event] { lines.compactMap { RustDeskLogLine($0)?.event } }

/// 2026-12-10 某时刻（-08:00）的一行
private func line(_ time: String, _ rest: String) -> RustDeskLogLine {
    RustDeskLogLine("[2026-12-10 \(time).000000 -08:00] \(rest)"[...])!
}

/// 时:分:秒，按日志的时区（-08:00）
private func clock(_ date: Date) -> String {
    let f = DateFormatter()
    f.locale = Locale(identifier: "en_US_POSIX")
    f.timeZone = TimeZone(secondsFromGMT: -8 * 3600)
    f.dateFormat = "HH:mm:ss"
    return f.string(from: date)
}

@Suite("RustDesk 被控端日志")
struct RustDeskLogTests {
    @Test("认开推、停推、每路推的屏；时间带时区，读出来就是时刻")
    func parse() throws {
        let start = try #require(RustDeskLogLine("[2026-12-03 19:00:16.252131 -08:00] INFO [src/server/video_service.rs:1043] new video service: monitor2"))
        #expect(start.event == .streamStarted(monitor: 2))
        #expect(abs(start.date.timeIntervalSince1970 - 1_796_353_216.252131) < 1e-5)
        let display = RustDeskLogLine("[2026-12-03 19:00:16.252200 -08:00] DEBUG [src/server/video_service.rs:487] #displays=3, current=2, origin: (-1080, 0), width=2160, height=4680, cpus=15/15, name:123")
        #expect(display?.event == .streamDisplay(monitor: 2, display: 123))
        let stop = RustDeskLogLine("[2026-12-03 19:00:16.322392 +08:00] INFO [src/server/video_service.rs:1055] stop video service: monitor0")
        #expect(stop?.event == .streamStopped(monitor: 0))
        let gap = try #require(stop).date.timeIntervalSince(start.date)
        #expect(abs(gap - (0.070261 - 16 * 3600)) < 1e-5)
        let server = RustDeskLogLine("[2026-12-10 05:50:27.591872 -08:00] INFO [src/ipc.rs:776] Started ipc server at path: /tmp/RustDesk-501/ipc")
        #expect(server?.event == .serverStarted)
    }

    @Test("别的句子、摄像头那路、别的 IPC 起来、写了一半的行、续行都不认")
    func ignores() {
        for line: Substring in ["[2026-12-03 18:59:47.377397 -08:00] INFO [src/server/display_service.rs:721] Displays changed",
                                "[2026-12-03 18:59:47.481906 -08:00] INFO [src/server/video_service.rs:769] switch to refresh",
                                "[2026-12-03 18:59:47.481906 -08:00] INFO [src/server/video_service.rs:1043] new video service: camera0",
                                "[2026-12-10 05:50:27.772648 -08:00] INFO [src/ipc.rs:776] Started ipc_url server at path: /tmp/RustDesk-501/ipc_url",
                                "[2026-12-03 18:59:47.352341 -08:00] DEBUG [src/server/video_service.rs:487] #displays=3, current=0, origin: (0, 0), wid",
                                "[2026-12-03 18:59:47.35",
                                "    at src/server/connection.rs:1507"] {
            #expect(RustDeskLogLine(line) == nil, "\(line)")
        }
    }

    @Test("实测日志回放：连上推主屏 #1，换到实验屏 #123，撤掉正在看的屏改推 #124，断开；重连从主屏 #1 开始；实验屏 #125 设成主屏后重连推它，撤掉它回到 #1")
    func replay() throws {
        var streams = RustDeskStreams()
        var seen: [DisplayID] = []
        for event in events(try RustDeskFixtures.log("rustdesk-log-20261203")) {
            streams.take(event)
            if let display = streams.streamed, seen.last != display { seen.append(display) }
        }
        #expect(seen == [1, 123, 124, 1, 125, 1])
        #expect(streams.active == [0])
    }

    @Test("1.5.5 实测日志回放，经连接判定、每 0.5 秒一拍：建屏、撤屏时停推重开的空档都被断开防抖吸收；断开 6 秒后重连、断开 20 秒后新的一次、强杀后被控端重开清掉残留，共三次连入、三次断开；推的屏 #1 → #53 → #1 → #57")
    func replay155() throws {
        let lines = try RustDeskFixtures.log("rustdesk-155-log-20261210").compactMap { RustDeskLogLine($0) }
        var pending = lines[...]
        var streams = RustDeskStreams()
        var tracker = ConnectionTracker()
        var connects: [String] = [], disconnects: [String] = [], seen: [DisplayID] = []
        var now = try #require(lines.first).date
        let end = try #require(lines.last).date.addingTimeInterval(3)
        while now <= end {
            while let line = pending.first, line.date <= now {
                streams.take(line.event)
                pending.removeFirst()
            }
            let observation = RustDeskRemote.observation(streams, readable: true)
            if let display = observation.streamedDisplay, seen.last != display { seen.append(display) }
            switch tracker.update(observation, from: "RustDesk", now: now) {
            case .connected: connects.append(clock(now))
            case .disconnected: disconnects.append(clock(now))
            default: break
            }
            now.addTimeInterval(0.5)
        }
        #expect(connects == ["06:02:06", "06:03:52", "06:04:36"])
        #expect(disconnects == ["06:03:47", "06:04:17", "06:06:15"])
        #expect(seen == [1, 53, 1, 57])
    }

    @Test("几份日志按时刻合起来：界面进程推着时换成 --server（装服务），旧的直接退出不打停推，新的起来那句把它清掉")
    func handoff() {
        let gui = line("06:00:00", "INFO [src/server/video_service.rs:1043] new video service: monitor0")
        let server = line("06:00:05", "INFO [src/ipc.rs:776] Started ipc server at path: /tmp/RustDesk-501/ipc")
        var streams = RustDeskStreams()
        RustDeskLogLine.merged([[gui], [server]]).forEach { streams.take($0.event) }
        #expect(streams.active.isEmpty)
    }

    @Test("头一拍从头读两份：后读的那份里更早的被控端起来，不清掉另一份之后才开始的推流（卸了服务，server/ 留着旧的）")
    func olderRestartInLaterLog() {
        let root = [line("07:00:00", "INFO [src/ipc.rs:776] Started ipc server at path: /tmp/RustDesk-501/ipc"),
                    line("07:10:00", "INFO [src/server/video_service.rs:1043] new video service: monitor2")]
        let server = [line("06:00:00", "INFO [src/ipc.rs:776] Started ipc server at path: /tmp/RustDesk-501/ipc"),
                      line("06:30:00", "INFO [src/server/video_service.rs:1043] new video service: monitor0")]
        var streams = RustDeskStreams()
        RustDeskLogLine.merged([root, server]).forEach { streams.take($0.event) }
        #expect(streams.active == [2])
    }

    @Test("墙钟往回拨过：一份日志里照文件的先后跟，只有跨份才比时刻")
    func clockSetBack() {
        let log = [line("06:00:10", "INFO [src/server/video_service.rs:1043] new video service: monitor0"),
                   line("06:00:05", "INFO [src/server/video_service.rs:1055] stop video service: monitor0")]
        var streams = RustDeskStreams()
        RustDeskLogLine.merged([log, []]).forEach { streams.take($0.event) }
        #expect(streams.active.isEmpty)
    }

    @Test("换屏先开新的一路再停旧的：两路同时在推的那一下不报（当作每块屏都在看），旧的一停就报新的")
    func switchingScreens() {
        var streams = RustDeskStreams()
        for event: RustDeskLogLine.Event in [.streamStarted(monitor: 0), .streamDisplay(monitor: 0, display: 1), .streamStarted(monitor: 2),
                                             .streamDisplay(monitor: 2, display: 123)] { streams.take(event) }
        #expect(streams.streamed == nil)
        streams.take(.streamStopped(monitor: 0))
        #expect(streams.streamed == 123)
    }

    @Test("被控端进程（重新）起来：之前记的推流全部作废，崩溃、退出时来不及打停推")
    func serverRestartClears() {
        var streams = RustDeskStreams()
        for event: RustDeskLogLine.Event in [.streamStarted(monitor: 0), .streamDisplay(monitor: 0, display: 1), .serverStarted] { streams.take(event) }
        #expect(streams.active.isEmpty)
        streams.take(.streamStarted(monitor: 0))
        #expect(streams.streamed == nil)
    }

    @Test("停推就作废这一路的屏号：显示器变了重开，打新屏号之前不报旧的那块（可能已经撤了）")
    func restartForgetsDisplay() {
        var streams = RustDeskStreams()
        for event: RustDeskLogLine.Event in [.streamStarted(monitor: 2), .streamDisplay(monitor: 2, display: 123), .streamStopped(monitor: 2),
                                             .streamStarted(monitor: 2)] { streams.take(event) }
        #expect(streams.streamed == nil)
        streams.take(.streamDisplay(monitor: 2, display: 124))
        #expect(streams.streamed == 124)
    }
}
