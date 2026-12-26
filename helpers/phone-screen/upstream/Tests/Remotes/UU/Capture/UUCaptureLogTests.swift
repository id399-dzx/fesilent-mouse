import Foundation
import Testing
import RemoteUU
import SnugCore

// 解析和推流表本身的测试在 SnugCoreTests；这里按 UU 的抓屏方式（UURemote.capture）回放真实日志

/// 用和日志同样格式的字符串写断言里的时刻，一眼能对上夹具（夹具 2224 是 11-23 的，1901、2000 是 11-12 的）
private func ts(_ s: String, day: String = "2026-11-12") -> Date {
    let f = DateFormatter()
    f.locale = Locale(identifier: "en_US_POSIX")
    f.dateFormat = "yyyy-MM-dd HH:mm:ss.SSSZ"
    return f.date(from: "\(day) \(s)-0800")!
}

/// 按时间顺序回放夹具，在每个探测时刻问一次推流表（只用该时刻之前的日志）
private func replay<T>(_ name: String, at probes: [String], day: String = "2026-11-12",
                       _ ask: (CaptureStreams, Date) -> T) throws -> [String: T] {
    let parser = CaptureLogParser(UURemote.capture)
    var streams = CaptureStreams(audio: UURemote.capture.audio)
    var result: [String: T] = [:]
    var pending = probes
    for line in try UUFixtures.lines(name) {
        guard let record = parser.parse(line: line) else { continue }
        while let p = pending.first, ts(p, day: day) < record.date {
            result[p] = ask(streams, ts(p, day: day))
            pending.removeFirst()
        }
        streams.apply(record)
    }
    for p in pending { result[p] = ask(streams, ts(p, day: day)) }
    return result
}

private func activity(_ name: String, at probes: [String], day: String = "2026-11-12") throws -> [String: Bool] {
    try replay(name, at: probes, day: day) { $0.isActive(at: $1) }
}

private func displays(_ name: String, at probes: [String], day: String = "2026-11-12") throws -> [String: DisplayID?] {
    try replay(name, at: probes, day: day) { $0.streamingDisplay(at: $1) }
}

@Suite("UU 的推流日志回放")
struct UUCaptureLogTests {
    @Test("19:01 夹具：推流从 02.387 开始，关物理屏时两路停了又马上重开不算结束，43.414 停后 3 秒判停")
    func replay1901() throws {
        #expect(CaptureStreams.restartGrace == 3)
        let a = try activity("1901", at: ["19:01:02.300", "19:01:02.500", "19:01:23.500", "19:01:27.000",
                                         "19:01:43.000", "19:01:46.400", "19:01:46.500"])
        #expect(a["19:01:02.300"] == false)
        #expect(a["19:01:02.500"] == true)
        #expect(a["19:01:23.500"] == true)   // 23.405 两路都停，23.561 重新开推，中间在宽限里
        #expect(a["19:01:27.000"] == true)   // 23.561 开推的那路一直开着
        #expect(a["19:01:43.000"] == true)
        #expect(a["19:01:46.400"] == true)   // 43.414 + 3 = 46.414
        #expect(a["19:01:46.500"] == false)
    }

    @Test("20:00 夹具：两段会话中间的空档判停，第二段重新开始；第二段的流用回了第一段用过的地址")
    func replay2000() throws {
        let a = try activity("2000", at: ["20:00:42.000", "20:01:00.000", "20:01:06.700", "20:01:06.800", "20:01:15.000",
                                         "20:01:21.500", "20:01:40.000", "20:01:59.100", "20:01:59.300"])
        #expect(a["20:00:42.000"] == true)
        #expect(a["20:01:00.000"] == true)
        #expect(a["20:01:06.700"] == true)    // 03.772 + 3 = 06.772
        #expect(a["20:01:06.800"] == false)
        #expect(a["20:01:15.000"] == false)
        #expect(a["20:01:21.500"] == true)
        #expect(a["20:01:40.000"] == true)    // 23.446 开推的流用的是 41.704 那路的地址
        #expect(a["20:01:59.100"] == true)    // 56.203 + 3 = 59.203
        #expect(a["20:01:59.300"] == false)
    }

    @Test("22:24、22:26 夹具（11-23 本机）：画面开在主屏 1、声音流也挂在 1；切到手机屏是先停旧画面、30 毫秒后开新的，一直算在推、认出新屏；两路一起停，3 秒后判停")
    func replay2224() throws {
        let day = "2026-11-23"
        let probes = ["22:24:10.000", "22:24:19.680", "22:24:30.000", "22:24:52.300", "22:24:52.400",
                      "22:26:50.000", "22:26:54.980", "22:27:30.000", "22:28:24.100", "22:28:24.200"]
        let a = try activity("2224", at: probes, day: day)
        let d = try displays("2224", at: probes, day: day)
        #expect(d["22:24:10.000"] == .some(1))
        #expect(a["22:24:19.680"] == true)     // 19.664 停旧画面，19.695 才为 32 开推：声音流还开着，旧画面在宽限里
        #expect(d["22:24:19.680"] == .some(1))
        #expect(d["22:24:30.000"] == .some(32))
        #expect(a["22:24:52.300"] == true)     // 49.352 + 3 = 52.352
        #expect(a["22:24:52.400"] == false)
        #expect(d["22:24:52.400"] == .some(nil))
        #expect(d["22:26:50.000"] == .some(1))
        #expect(d["22:26:54.980"] == .some(1))   // 54.963 停旧画面，55.000 为 33 开推
        #expect(d["22:27:30.000"] == .some(33))
        #expect(a["22:28:24.100"] == true)     // 21.179 + 3 = 24.179
        #expect(a["22:28:24.200"] == false)
    }

    @Test("日志过滤条件只要 UURemoteServer")
    func predicate() {
        #expect(UURemote.capture.predicate.hasPrefix("process == \"UURemoteServer\" AND ("))
    }
}
