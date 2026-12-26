import Foundation
import RemoteAskLink
import SnugCore
import Testing

// 解析和推流表本身的测试在 SnugCoreTests；这里按连连控的抓屏方式（AskLinkRemote.capture）回放真实日志

/// 按时间顺序回放夹具，在每个探测时刻问一次推流表（只用该时刻之前的日志）
private func replay(_ name: String, at probes: [String]) throws -> [String: CaptureSample] {
    var streams = CaptureStreams(audio: AskLinkRemote.capture.audio)
    var result: [String: CaptureSample] = [:]
    var pending = probes
    for record in try AskLinkFixtures.records(name) {
        while let p = pending.first, AskLinkFixtures.ts(p) < record.date {
            result[p] = streams.sample(at: AskLinkFixtures.ts(p))
            pending.removeFirst()
        }
        streams.apply(record)
    }
    for p in pending { result[p] = streams.sample(at: AskLinkFixtures.ts(p)) }
    return result
}

@Suite("连连控的推流日志回放")
struct AskLinkCaptureLogTests {
    @Test("02:25 夹具：每路流都带声音也认得出推的屏；断开 3 秒后判停；重连是新的一轮，列出的屏按连上那次算，会话中加的屏不算")
    func replay0225() throws {
        let s = try replay("0225", at: ["02:26:20.000", "02:27:09.600", "02:27:09.700", "02:27:30.000", "02:28:00.000",
                                        "02:28:40.000", "02:29:50.000", "02:36:35.300"])
        #expect(s["02:26:20.000"] == CaptureSample(active: true, display: 5, listed: nil))   // 录制从连接中途开始：连上时列了哪些不知道
        #expect(s["02:27:09.600"]?.active == true)     // 06.677 + 3 = 09.677
        #expect(s["02:27:09.700"] == CaptureSample(active: false, display: nil, listed: nil))
        #expect(s["02:27:30.000"] == CaptureSample(active: true, display: 1, listed: [54, 1, 5]))
        #expect(s["02:28:00.000"] == CaptureSample(active: true, display: 5, listed: [54, 1, 5]))
        #expect(s["02:28:40.000"] == CaptureSample(active: true, display: 55, listed: [54, 1, 5]))
        #expect(s["02:29:50.000"] == CaptureSample(active: true, display: 56, listed: [5, 56, 1]))
        #expect(s["02:36:35.300"]?.active == false)
    }

    @Test("每路流都登记了声音输出：声音另走一路的读法会认不出推的屏（所以连连控声明没有单独的声音流）")
    func soundRidesWithPicture() throws {
        var separate = CaptureStreams(audio: .separateStream)
        for record in try AskLinkFixtures.records("0225") where record.date < AskLinkFixtures.ts("02:27:30.000") { separate.apply(record) }
        #expect(separate.isActive(at: AskLinkFixtures.ts("02:27:30.000")))
        #expect(separate.streamingDisplay(at: AskLinkFixtures.ts("02:27:30.000")) == nil)
    }

    @Test("日志过滤条件只要 AskLink")
    func predicate() {
        #expect(AskLinkRemote.capture.predicate.hasPrefix("process == \"AskLink\" AND ("))
    }
}
