import Foundation
import Testing
@testable import SnugCore

// 推流日志的解析和推流表，用假的抓屏进程 Recorder。各家远控的真实日志回放在各自的测试里（Tests/Remotes/*）

private let separate = CaptureSource(process: "Recorder", audio: .separateStream)
private let together = CaptureSource(process: "Recorder", audio: .noSeparateStream)

private func ts(_ s: String) -> Date {
    let f = DateFormatter()
    f.locale = Locale(identifier: "en_US_POSIX")
    f.dateFormat = "yyyy-MM-dd HH:mm:ss.SSSZ"
    return f.date(from: "2026-11-12 \(s)-0800")!
}

private func message(_ text: String, process: String = "/Applications/Recorder.app/Contents/MacOS/Recorder",
                     at time: String = "19:01:43.417100", processID: Int? = nil) -> String {
    var obj: [String: Any] = ["timestamp": "2026-11-12 \(time)-0800", "processImagePath": process, "eventMessage": text]
    obj["processID"] = processID
    return String(decoding: try! JSONSerialization.data(withJSONObject: obj), as: UTF8.self)
}

private func scDisplay(_ id: Int) -> String {
    " [INFO] -[SCDisplay initWithDict:]:196 (0x1) displayID=\(id) frame=(0.000000,0.000000,1320.000000,2868.000000) width=1320 height=2868"
}

private func startCapture(_ stream: UInt64 = 1) -> String {
    " [INFO] -[SCStream startCaptureWithCompletionHandler:]:939 0x\(String(stream, radix: 16)) streamID=<private>"
}

private func stopCapture(_ stream: UInt64 = 1) -> String {
    " [INFO] -[SCStream stopCaptureWithCompletionHandler:]:983 0x\(String(stream, radix: 16)) streamID=<private>"
}

private func released(_ stream: UInt64) -> String {
    " [INFO] -[SCStream dealloc]:697 0x\(String(stream, radix: 16)) streamID=<private>"
}

private func addOutput(_ stream: UInt64, type: Int) -> String {
    " [INFO] -[SCStream addStreamOutput:type:sampleHandlerQueue:error:]:824 0x\(String(stream, radix: 16)) streamID=<private> "
        + "output=0x7ce6cbcaa0 type=\(type) sampleHandlerQueue=0x7ce7ae5080"
}

private extension CaptureStreams {
    /// 从 start 起按秒数偏移依次喂进去
    mutating func feed(_ start: Date, _ script: [(TimeInterval, CaptureLogEvent)]) {
        for (t, event) in script { apply(CaptureLogRecord(date: start + t, event: event)) }
    }

    /// 按日志原文依次解析、喂进去
    mutating func feed(_ source: CaptureSource, _ lines: [(String, String)]) {
        let parser = CaptureLogParser(source)
        for (time, text) in lines { if let r = parser.parse(line: message(text, at: time)) { apply(r) } }
    }
}

@Suite("推流日志 CaptureLogParser / CaptureStreams")
struct CaptureLogTests {
    @Test("逐类识别：开推、停、释放、登记声音输出都带流的地址")
    func classify() {
        let p = CaptureLogParser(separate)
        #expect(p.parse(line: message(startCapture(0x7ce642ab80)))?.event == .captureStarted(stream: 0x7ce642ab80))
        #expect(p.parse(line: message(stopCapture(0x7ce642ab80)))?.event == .captureStopped(stream: 0x7ce642ab80))
        #expect(p.parse(line: message(addOutput(0x7ce6429080, type: 1)))?.event == .soundAdded(stream: 0x7ce6429080))
        #expect(p.parse(line: message(addOutput(0x7ce6429080, type: 2)))?.event == .soundAdded(stream: 0x7ce6429080))
        #expect(p.parse(line: message(addOutput(0x7ce642ab80, type: 0))) == nil)   // 画面输出，每路都有
        #expect(p.parse(line: message(released(0x7ce642ab80)))?.event == .released(stream: 0x7ce642ab80))
    }

    @Test("不相干的行一律忽略：不带地址的开推和停、停流回调的报错、登记输出的收尾、编码会话、别的进程、非 JSON、log 的结尾统计")
    func ignores() {
        let p = CaptureLogParser(separate)
        #expect(p.parse(line: message(" [INFO] -[SCStream startCaptureWithCompletionHandler:]:939 streamID=<private>")) == nil)
        #expect(p.parse(line: message(" [INFO] _SCStream_UpdateAndHandleFrameStatus:1729 Stopping stream due to stream frameStatus=7")) == nil)
        #expect(p.parse(line: message(" [ERROR] -[SCStream stopCaptureWithCompletionHandler:]_block_invoke_2:995 error=Error Domain=x Code=-3808")) == nil)
        #expect(p.parse(line: message(" [INFO] -[SCStream addStreamOutput:type:sampleHandlerQueue:error:]:828")) == nil)
        #expect(p.parse(line: message("<<<< VT-CS >>>> VTCompressionSessionInvalidate: [0x1:CS/ZDF] invalidating compression session: encoded 750 dropped 0 duration 19581 [ms]")) == nil)
        #expect(p.parse(line: message(startCapture(), process: "/usr/libexec/other")) == nil)
        #expect(p.parse(line: message(startCapture(), process: "/Applications/Recorder.app/Contents/MacOS/NotRecorder")) == nil)
        #expect(p.parse(line: "Filtering the log data using \"process == Recorder\"") == nil)
        #expect(p.parse(line: #"{"count":28,"finished":1}"#) == nil)
        #expect(p.parse(line: message("CGSDisplayNotifyProc: got notification kCGSDisplayWillReconfigure")) == nil)
    }

    @Test("时间戳按日志自带的时区解析；带上打日志的进程号，没有就是 nil")
    func timestampAndProcess() {
        let p = CaptureLogParser(separate)
        #expect(p.parse(line: message(startCapture()))?.date == ts("19:01:43.417"))
        #expect(p.parse(line: message(startCapture(), processID: 18369))?.processID == 18369)
        #expect(p.parse(line: message(startCapture()))?.processID == nil)
    }

    @Test("SCDisplay initWithDict 的 displayID 解析成「描述了哪块屏」")
    func describesDisplay() {
        let p = CaptureLogParser(separate)
        #expect(p.parse(line: message(scDisplay(14)))?.event == .displayDescribed(14))
        #expect(p.parse(line: message(" [INFO] -[SCDisplay initWithDict:]:196 (0x1) frame=(0,0,1,1)")) == nil)
    }

    @Test("推的屏是开推前最后描述的那块；中途枚举别的屏不改；停了过了宽限就清空")
    func streamingDisplay() {
        // 形态取自 2026-11-12 20:00:41–44 与 20:01:03 的真实日志：先枚举 1、14，再为 1 建过滤器并开推；
        // 关屏后停流，枚举 14、为 14 建过滤器并开推；20:01:03.772 停流
        var s = CaptureStreams(audio: .separateStream)
        #expect(s.streamingDisplay(at: ts("20:00:41.000")) == nil)
        s.feed(separate, [("20:00:41.830000", scDisplay(1)), ("20:00:41.830100", scDisplay(14)), ("20:00:41.831000", scDisplay(1)),
                          ("20:00:41.831500", startCapture(0x1))])
        #expect(s.streamingDisplay(at: ts("20:00:43.000")) == 1)
        s.feed(separate, [("20:00:43.940000", stopCapture(0x1)),
                          ("20:00:44.046000", scDisplay(14)), ("20:00:44.075000", scDisplay(14)), ("20:00:44.075500", startCapture(0x2))])
        #expect(s.streamingDisplay(at: ts("20:00:49.000")) == 14)
        s.feed(separate, [("20:00:50.000000", scDisplay(1))])
        #expect(s.streamingDisplay(at: ts("20:01:00.000")) == 14)   // 50.000 枚举了 1，不算换屏
        s.feed(separate, [("20:01:03.772000", stopCapture(0x2))])
        #expect(s.streamingDisplay(at: ts("20:01:06.700")) == 14)   // 03.772 + 3 = 06.772 之前仍在宽限里
        #expect(s.streamingDisplay(at: ts("20:01:06.800")) == nil)
    }

    @Test("声音另走一路时，声音流不盖掉画面：画面开在手机屏 79，紧跟着为主屏 1 起的声音流不算；只剩声音流时不知道在推哪块")
    func separateSoundKeepsDisplay() {
        // 形态取自 2026-11-12 22:57 一次远程（声音流同时登记声音和画面输出）
        var s = CaptureStreams(audio: .separateStream)
        s.feed(separate, [("22:57:12.968000", scDisplay(79)), ("22:57:12.969000", addOutput(0x1, type: 0)), ("22:57:12.969100", startCapture(0x1)),
                          ("22:57:13.023000", scDisplay(1)), ("22:57:13.023100", addOutput(0x2, type: 1)), ("22:57:13.023200", addOutput(0x2, type: 0)),
                          ("22:57:13.023300", startCapture(0x2))])
        #expect(s.streamingDisplay(at: ts("22:57:14.000")) == 79)
        s.feed(separate, [("22:57:20.000000", stopCapture(0x1))])
        #expect(s.isActive(at: ts("22:57:30.000")))
        #expect(s.streamingDisplay(at: ts("22:57:30.000")) == nil)
    }

    @Test("没有单独的声音流时（声音和画面同一路），带声音的流就是画面：连上推主屏 1，切屏先停旧的、0.44 秒后开新的，一直算在推、认出新屏")
    func soundWithPicture() {
        // 形态取自 2026-11-30 01:55:27 的真实日志：每路流都登记画面和声音输出
        var s = CaptureStreams(audio: .noSeparateStream)
        s.feed(together, [("01:54:53.400000", scDisplay(1)), ("01:54:53.400100", scDisplay(5)), ("01:54:53.410000", scDisplay(1)),
                          ("01:54:53.420000", addOutput(0x1, type: 0)), ("01:54:53.420100", addOutput(0x1, type: 1)), ("01:54:53.430000", startCapture(0x1))])
        #expect(s.streamingDisplay(at: ts("01:55:00.000")) == 1)
        s.feed(together, [("01:55:27.750000", stopCapture(0x1)), ("01:55:28.050000", released(0x1)),
                          ("01:55:28.150000", scDisplay(1)), ("01:55:28.150100", scDisplay(5)), ("01:55:28.160000", scDisplay(5))])
        #expect(s.isActive(at: ts("01:55:28.170")))
        #expect(s.streamingDisplay(at: ts("01:55:28.170")) == 1)   // 旧的还在宽限里，新的还没开
        s.feed(together, [("01:55:28.170000", addOutput(0x2, type: 0)), ("01:55:28.170100", addOutput(0x2, type: 1)), ("01:55:28.190000", startCapture(0x2))])
        #expect(s.streamingDisplay(at: ts("01:55:28.200")) == 5)
        s.feed(together, [("02:01:30.810000", stopCapture(0x2))])
        #expect(s.isActive(at: ts("02:01:33.800")))
        #expect(!s.isActive(at: ts("02:01:33.900")))
        #expect(s.streamingDisplay(at: ts("02:01:33.900")) == nil)
    }

    @Test("一轮推流开头列出的屏：连上那次开推前列的；同一轮里切屏再列不改；停了过了宽限就没有，下一轮重新记")
    func listedAtStart() {
        // 形态取自 2026-11-30 02:27–02:29 的真实日志：连上时列 54、1、5；会话中加了 55，切屏时列出来了，控制端的列表却没变
        let start = ts("02:27:17.000")
        var s = CaptureStreams(audio: .noSeparateStream)
        #expect(s.listedAtStart(at: start) == nil)
        s.feed(start, [(0.421, .displayDescribed(54)), (0.421, .displayDescribed(1)), (0.421, .displayDescribed(5)),
                       (0.427, .displayDescribed(1)), (0.465, .captureStarted(stream: 1))])
        #expect(s.listedAtStart(at: start + 1) == [54, 1, 5])
        s.feed(start, [(39.321, .captureStopped(stream: 1)),
                       (39.706, .displayDescribed(54)), (39.706, .displayDescribed(1)), (39.706, .displayDescribed(5)), (39.706, .displayDescribed(55)),
                       (39.711, .displayDescribed(5)), (39.756, .captureStarted(stream: 2))])
        #expect(s.sample(at: start + 40) == CaptureSample(active: true, display: 5, listed: [54, 1, 5]))
        s.feed(start, [(60, .captureStopped(stream: 2))])
        #expect(s.listedAtStart(at: start + 63.1) == nil)
        s.feed(start, [(70, .displayDescribed(5)), (70, .displayDescribed(56)), (70, .displayDescribed(1)),
                       (70.005, .displayDescribed(56)), (70.04, .captureStarted(stream: 3))])
        #expect(s.listedAtStart(at: start + 71) == [5, 56, 1])
    }

    @Test("开头那次开推比回看的范围还早（没看到列屏）：不知道列了哪些")
    func listedUnknownWithoutEnumeration() {
        let start = ts("02:00:00.000")
        var s = CaptureStreams(audio: .noSeparateStream)
        s.feed(start, [(0, .captureStarted(stream: 1))])
        #expect(s.isActive(at: start + 1))
        #expect(s.listedAtStart(at: start + 1) == nil)
    }

    @Test("回看从一轮推流的中途接上：先看到表里没有的流停了，宽限内接着开推的是切屏，这一轮列出的屏不知道；停够宽限再开推的才是新一轮")
    func listedUnknownWhenJoinedMidRun() {
        // 形状取自连连控夹具 0225 的开头：先停掉回看之前开的流，列一遍屏，0.47 秒后开推
        let start = ts("02:26:11.481")
        var s = CaptureStreams(audio: .noSeparateStream)
        s.feed(start, [(0, .captureStopped(stream: 9)), (0.3, .displayDescribed(54)), (0.3, .displayDescribed(1)),
                       (0.3, .displayDescribed(5)), (0.35, .displayDescribed(5)), (0.47, .captureStarted(stream: 1))])
        #expect(s.isActive(at: start + 1) && s.streamingDisplay(at: start + 1) == 5)
        #expect(s.listedAtStart(at: start + 1) == nil)
        s.feed(start, [(10, .captureStopped(stream: 1)), (20, .displayDescribed(1)), (20, .displayDescribed(58)),
                       (20.05, .displayDescribed(1)), (20.1, .captureStarted(stream: 2))])
        #expect(s.listedAtStart(at: start + 21) == [1, 58])
    }

    @Test("先开新画面、过几秒才停旧的（#56）：开推那一刻就认出新屏，旧的停了也一直算在推")
    func newPictureBeforeOldStops() {
        // 时刻取自 #56：19:06:51 画面开在外接屏 3，57.382 为电脑屏 152 开推，19:07:02.516 才停旧的
        let start = ts("19:06:51.000")
        var s = CaptureStreams(audio: .separateStream)
        s.feed(start, [(0, .displayDescribed(3)), (0.1, .captureStarted(stream: 1)),
                       (0.3, .displayDescribed(1)), (0.3, .soundAdded(stream: 2)), (0.4, .captureStarted(stream: 2)),
                       (6.3, .displayDescribed(152)), (6.382, .captureStarted(stream: 3))])
        #expect(s.streamingDisplay(at: start + 7) == 152)
        s.feed(start, [(11.516, .captureStopped(stream: 1))])
        #expect(s.isActive(at: start + 15.8))
        #expect(s.streamingDisplay(at: start + 15.8) == 152)
        s.feed(start, [(20, .captureStopped(stream: 2)), (20.002, .captureStopped(stream: 3))])
        #expect(s.isActive(at: start + 22.9))
        #expect(!s.isActive(at: start + 23.1))
    }

    @Test("停的那句没记到时，释放那句照样让这路流收尾")
    func releaseEndsStream() {
        let start = ts("21:00:00.000")
        var s = CaptureStreams(audio: .separateStream)
        s.feed(start, [(0, .displayDescribed(32)), (0.1, .captureStarted(stream: 1)), (10, .released(stream: 1))])
        #expect(s.isActive(at: start + 12.9))
        #expect(!s.isActive(at: start + 13.1))
    }

    @Test("有没有开推后一直没停的流：开推后有，停或释放之后没有（正常收尾先停流；抓屏进程这时退出算崩溃）")
    func unstoppedStream() {
        let start = ts("21:00:00.000")
        var s = CaptureStreams(audio: .noSeparateStream)
        #expect(!s.hasUnstoppedStream)
        s.feed(start, [(0, .displayDescribed(1)), (0.1, .captureStarted(stream: 1))])
        #expect(s.hasUnstoppedStream)
        s.feed(start, [(5, .captureStopped(stream: 1))])
        #expect(!s.hasUnstoppedStream)
        s.feed(start, [(6, .captureStarted(stream: 2)), (9, .released(stream: 2))])
        #expect(!s.hasUnstoppedStream)
    }

    @Test("换手接管（V12）：前一台的两路停掉 0.6～0.7 秒后新的一台起推流，一直算推流中；新的一台推的是它开推前描述的屏（主屏）")
    func takeoverKeepsStreaming() {
        let start = ts("21:00:00.000")
        var s = CaptureStreams(audio: .separateStream)
        s.feed(start, [(0, .displayDescribed(79)), (0.1, .captureStarted(stream: 1)),
                       (0.2, .displayDescribed(1)), (0.3, .soundAdded(stream: 2)), (0.3, .captureStarted(stream: 2)),
                       (30, .captureStopped(stream: 1)), (30.002, .captureStopped(stream: 2))])
        #expect(s.isActive(at: start + 30.4))
        s.feed(start, [(30.69, .displayDescribed(1)), (30.7, .captureStarted(stream: 3))])
        #expect(s.isActive(at: start + 40))
        #expect(s.streamingDisplay(at: start + 40) == 1)
    }

    @Test("监听中途启动：回放启动前的日志再接上实时日志，认得出正在推、推的是哪块屏")
    func resumedFromHistory() {
        let d = ts("22:00:00.000")
        let history = [
            CaptureLogRecord(date: d, event: .displayDescribed(79), processID: 100),
            CaptureLogRecord(date: d + 0.1, event: .captureStarted(stream: 1), processID: 100),
            CaptureLogRecord(date: d + 600, event: .captureStopped(stream: 1), processID: 100),
        ]
        // 实时这段和回放的最后一条重叠，之后又开推
        let live = [
            CaptureLogRecord(date: d + 600, event: .captureStopped(stream: 1)),
            CaptureLogRecord(date: d + 600.5, event: .displayDescribed(5)),
            CaptureLogRecord(date: d + 600.6, event: .captureStarted(stream: 2)),
        ]
        let s = CaptureStreams.resumed(history: history, live: live, process: 100, audio: .separateStream)
        #expect(s.isActive(at: d + 700))
        #expect(s.streamingDisplay(at: d + 700) == 5)
        // 没有回放时（回看失败）只靠实时日志
        #expect(CaptureStreams.resumed(history: [], live: Array(live.prefix(1)), process: 100, audio: .separateStream).isActive(at: d + 700) == false)
    }

    @Test("回放只认此刻的抓屏进程：上一个进程崩溃前开的推流不算；抓屏进程没在运行、读不到进程号的都不认")
    func resumedIgnoresOtherProcesses() {
        let d = ts("22:00:00.000")
        // 进程 100 开推后崩溃，没留下停流的日志；现在的抓屏进程是 200
        let crashed = [
            CaptureLogRecord(date: d, event: .displayDescribed(79), processID: 100),
            CaptureLogRecord(date: d + 0.1, event: .captureStarted(stream: 1), processID: 100),
        ]
        let later = d + 600
        func resumed(_ history: [CaptureLogRecord], _ process: pid_t?) -> Bool {
            CaptureStreams.resumed(history: history, live: [], process: process, audio: .noSeparateStream).isActive(at: later)
        }
        #expect(!resumed(crashed, 200))
        #expect(!resumed(crashed, nil))
        #expect(resumed(crashed, 100))
        #expect(!resumed(crashed.map { CaptureLogRecord(date: $0.date, event: $0.event) }, 100))
        // 当前进程自己开的推流照样认
        #expect(resumed(crashed + [CaptureLogRecord(date: d + 300, event: .captureStarted(stream: 2), processID: 200)], 200))
    }

    @Test("按字节切行：一行切在两块里、一块里有多行、结尾半行等到 finish 才解析")
    func lineBuffer() {
        let a = message(startCapture(), at: "19:01:43.000000"), b = message(stopCapture(), at: "19:01:44.000000")
        let bytes = Array((a + "\n" + b).utf8)
        var buffer = CaptureLogLineBuffer(separate)
        let cut = a.utf8.count / 2
        #expect(buffer.feed(Data(bytes[..<cut])).isEmpty)
        #expect(buffer.feed(Data(bytes[cut...])).map(\.event) == [.captureStarted(stream: 1)])
        #expect(buffer.finish().map(\.event) == [.captureStopped(stream: 1)])
        var many = CaptureLogLineBuffer(separate)
        #expect(many.feed(Data((a + "\n" + b + "\n").utf8)).map(\.event) == [.captureStarted(stream: 1), .captureStopped(stream: 1)])
    }

    @Test("日志过滤条件：只要这个进程；解析器认得的每类行都含其中一个关键词（过滤了不会漏）")
    func predicateCoversClassified() {
        for text in [scDisplay(1), startCapture(), stopCapture(), addOutput(2, type: 1), released(1)] {
            #expect(CaptureLogParser.classify(text) != nil)
            #expect(CaptureLogParser.keywords.contains { text.contains($0) })
        }
        #expect(separate.predicate.hasPrefix("process == \"Recorder\" AND ("))
    }
}
