import Foundation
import RemoteToDesk
import SnugCore
import Testing

// 解析和推流表本身的测试在 SnugCoreTests；这里按 ToDesk 的抓屏方式（ToDeskRemote.capture）回放真实日志

/// 按时间顺序回放夹具，在每个探测时刻问一次推流表（只用该时刻之前的日志）
private func replay(_ name: String, at probes: [String]) throws -> [String: CaptureSample] {
    var streams = CaptureStreams(audio: ToDeskRemote.capture.audio)
    var result: [String: CaptureSample] = [:]
    var pending = probes
    for record in try ToDeskFixtures.records(name) {
        while let p = pending.first, ToDeskFixtures.ts(p) < record.date {
            result[p] = streams.sample(at: ToDeskFixtures.ts(p))
            pending.removeFirst()
        }
        streams.apply(record)
    }
    for p in pending { result[p] = streams.sample(at: ToDeskFixtures.ts(p)) }
    return result
}

@Suite("ToDesk 的推流日志回放")
struct ToDeskCaptureLogTests {
    @Test("18:45 夹具：连上先推主屏；切屏认得出推的屏；加屏时重列一遍屏不改推的屏；撤掉正在推的屏，宽限内照旧、随后改推主屏；断开 3 秒后判停")
    func replay1845() throws {
        let s = try replay("1845", at: ["18:46:00.000", "18:50:00.000", "18:54:30.000", "18:56:00.000", "18:58:00.000",
                                        "18:58:57.000", "18:58:58.000", "18:59:48.000", "18:59:48.300"])
        #expect(s["18:46:00.000"]?.active == true && s["18:46:00.000"]?.display == 1)
        #expect(s["18:50:00.000"]?.display == 34)
        #expect(s["18:54:30.000"]?.display == 34)   // 18:53:57 加 35 后列过一遍屏，推的仍是 34
        #expect(s["18:56:00.000"]?.display == 35)
        #expect(s["18:58:00.000"]?.display == 36)
        #expect(s["18:58:57.000"]?.active == true && s["18:58:57.000"]?.display == 36)   // 停了不到 3 秒，照旧
        #expect(s["18:58:58.000"]?.active == true && s["18:58:58.000"]?.display == 1)
        #expect(s["18:59:48.000"]?.active == true)   // 45.175 + 3 = 48.175
        #expect(s["18:59:48.300"]?.active == false)
    }

    @Test("断开时每路流都先停：回放完整个夹具没有没停的流，会话进程随后退出记 info、不当崩溃")
    func cleanShutdown() throws {
        var streams = CaptureStreams(audio: ToDeskRemote.capture.audio)
        for record in try ToDeskFixtures.records("1845") { streams.apply(record) }
        #expect(!streams.hasUnstoppedStream)
    }

    @Test("每路流只登记画面输出，没有声音输出（声音走 ToDesk 自己的音频驱动）")
    func pictureOnly() throws {
        let records = try ToDeskFixtures.records("1845")
        #expect(records.contains { if case .captureStarted = $0.event { true } else { false } })
        #expect(!records.contains { if case .soundAdded = $0.event { true } else { false } })
    }

    @Test("日志过滤条件只要会话进程 ToDesk_Session")
    func predicate() {
        #expect(ToDeskRemote.capture.predicate.hasPrefix("process == \"ToDesk_Session\" AND ("))
    }
}
