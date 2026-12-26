// 推流日志：远控用 ScreenCaptureKit 抓屏时，ScreenCaptureKit 在抓屏的进程里打的几类调试日志（屏的描述、抓屏流的登记输出、开推、停、释放）。
// 走 ScreenCaptureKit 的远控打的都是这一种，各家只差哪个进程在抓、有没有单独的声音流（CaptureSource）。
// 解析在这里，推流表在 CaptureStreams，盯日志的子进程在系统层的 CaptureLogWatcher。
// 这些行不是公开接口，所以只认几条稳定的关键字，认不出的行一律忽略。格式变了，认不出开始事件时推流信号缺席，
// 停止和释放都认不出时推流会一直显示在进行，后果见 ConnectionTracker。
// ScreenCaptureKit 自己停流时还会打一句不带地址的「Stopping stream due to」，紧跟着每路流都有带地址的停止（2026-11-12 四次都是），不另外认
import Foundation

/// 一家远控有没有另起一路只传声音的抓屏流：决定哪几路流推的是用户在看的屏
public enum CaptureAudio: Equatable, Sendable {
    /// 另起一路只为传声音，挂在主屏上，不是用户在看的屏（UU远程：远程开头紧跟画面起一路，推到远程结束）
    case separateStream
    /// 没有单独的声音流，每路流都推画面
    /// （连连控每路同时登记画面和声音输出；ToDesk 只登记画面，声音不走 ScreenCaptureKit）
    case noSeparateStream
}

/// 一家远控怎么抓屏：哪个进程在抓（日志按它过滤，回看只认它此刻的进程号），有没有单独的声音流
public struct CaptureSource: Equatable, Sendable {
    /// 抓屏进程的可执行文件名，也是日志里的进程名
    public let process: String
    public let audio: CaptureAudio

    public init(process: String, audio: CaptureAudio) {
        self.process = process
        self.audio = audio
    }

    /// `log stream` / `log show` 的 --predicate：只要这个进程打的、解析器认得的几类行
    public var predicate: String {
        "process == \"\(process)\" AND (" + CaptureLogParser.keywords.map { "eventMessage CONTAINS \"\($0)\"" }.joined(separator: " OR ") + ")"
    }
}

/// stream：SCStream 对象的地址。同一进程里同时开着的流各不相同，停了以后可能给新开的流用
public enum CaptureLogEvent: Equatable, Sendable {
    /// -[SCDisplay initWithDict:] … displayID=N：ScreenCaptureKit 描述了一块屏。
    /// 开推前先枚举全部屏幕，每块出现一次；为要推的那块建过滤器时再出现一次，紧接着推流开始
    case displayDescribed(DisplayID)
    /// -[SCStream addStreamOutput:type:…] 0x… type=N，N 不是 0（画面）而是 1（声音）或 2（麦克风）：这路流带声音
    case soundAdded(stream: UInt64)
    /// -[SCStream startCaptureWithCompletionHandler:] 0x…
    case captureStarted(stream: UInt64)
    /// -[SCStream stopCaptureWithCompletionHandler:] 0x…
    case captureStopped(stream: UInt64)
    /// -[SCStream dealloc] 0x…：这路流的对象释放了。紧跟在停之后（2026-11-23 六路流 6～36 毫秒，2026-11-30 0.3 秒），停的那句没记到时靠它收尾
    case released(stream: UInt64)
}

public struct CaptureLogRecord: Equatable, Sendable {
    public let date: Date
    public let event: CaptureLogEvent
    /// 打这条日志的进程号；读不到为 nil
    public let processID: pid_t?

    public init(date: Date, event: CaptureLogEvent, processID: pid_t? = nil) {
        self.date = date
        self.event = event
        self.processID = processID
    }
}

public struct CaptureLogParser {
    /// classify 认的几类行都含其中一个词。log 子进程按它过滤：Snug 少收、少解析，回看几个小时的日志也只有几百行
    static let keywords = ["SCDisplay initWithDict:", "CaptureWithCompletionHandler:]", "addStreamOutput:type:", "SCStream dealloc]"]

    private let process: String
    private let formatter: DateFormatter

    public init(_ source: CaptureSource) {
        process = source.process
        formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        // log 的 ndjson 时间戳形如 2026-11-12 19:01:43.417100-0800
        formatter.dateFormat = "yyyy-MM-dd HH:mm:ss.SSSSSSZ"
    }

    /// 一行 ndjson → 事件；不是抓屏进程打的、认不出的、非 JSON 的都返回 nil
    public func parse(line: String) -> CaptureLogRecord? {
        guard line.hasPrefix("{"),
              let object = try? JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any],
              let message = object["eventMessage"] as? String,
              let stamp = object["timestamp"] as? String,
              let date = formatter.date(from: stamp) else { return nil }
        if let path = object["processImagePath"] as? String, !path.hasSuffix("/" + process) { return nil }
        let processID = (object["processID"] as? Int).flatMap(pid_t.init(exactly:))
        return Self.classify(message).map { CaptureLogRecord(date: date, event: $0, processID: processID) }
    }

    static func classify(_ message: String) -> CaptureLogEvent? {
        if message.contains("SCDisplay initWithDict:") {
            return token(after: "displayID=", in: message, \.isNumber).flatMap { DisplayID($0) }.map { .displayDescribed($0) }
        }
        // 只认方法名后面紧跟「:行号 0x地址」的那句：停流回调里的报错（…]_block_invoke_2…error=）、登记输出的收尾（…]:828）都不带地址
        guard let stream = token(after: " 0x", in: message, \.isHexDigit).flatMap({ UInt64($0, radix: 16) }) else { return nil }
        if message.contains("startCaptureWithCompletionHandler:]:") { return .captureStarted(stream: stream) }
        if message.contains("stopCaptureWithCompletionHandler:]:") { return .captureStopped(stream: stream) }
        if message.contains("SCStream dealloc]:") { return .released(stream: stream) }
        guard message.contains("addStreamOutput:type:"),
              let type = token(after: " type=", in: message, \.isNumber).flatMap({ Int($0) }) else { return nil }
        return type == 0 ? nil : .soundAdded(stream: stream)
    }

    /// key 之后连着的一串 kind 字符；没有 key 为 nil
    private static func token(after key: String, in message: String, _ kind: (Character) -> Bool) -> Substring? {
        message.range(of: key).map { message[$0.upperBound...].prefix(while: kind) }
    }
}

/// 把 log 子进程的输出切成行再解析：一行常被切在两块数据里，按字节攒到换行再解码（先解码会把切在中间的汉字解坏）
public struct CaptureLogLineBuffer {
    private var pending = Data()
    private let parser: CaptureLogParser

    public init(_ source: CaptureSource) {
        parser = CaptureLogParser(source)
    }

    public mutating func feed(_ data: Data) -> [CaptureLogRecord] {
        pending.append(data)
        var records: [CaptureLogRecord] = []
        while let newline = pending.firstIndex(of: 0x0A) {
            if let r = parse(pending[pending.startIndex..<newline]) { records.append(r) }
            pending.removeSubrange(pending.startIndex...newline)
        }
        return records
    }

    /// 输出结束：最后一行可能没有换行
    public mutating func finish() -> [CaptureLogRecord] {
        defer { pending.removeAll() }
        return parse(pending).map { [$0] } ?? []
    }

    private func parse(_ line: Data) -> CaptureLogRecord? {
        parser.parse(line: String(decoding: line, as: UTF8.self))
    }
}
