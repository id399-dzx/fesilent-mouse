// 远控此刻开着的抓屏流，记成一张表（纯值类型，时间由调用方给）。
// 每路流是一个 SCStream 对象，日志里带着它的地址：登记输出 → 开推 → 停 → 释放，前后对得上（见 CaptureLog）。
// 表按地址记每路流推哪块屏、带不带声音、何时开推、何时停；「在不在推」「推哪块屏」都从表里查，不按事件的先后去猜：
// - 声音另走一路的（CaptureAudio.separateStream），那一路挂在主屏上，不是用户在看的屏，不算推流屏。
//   UU远程 一次远程开头起两路：一路画面，紧跟着一路登记了声音输出，一直推到远程结束（2026-11-23 22:24、22:26 两次远程）
// - 切屏时新旧两路谁先谁后不一定：UU远程 本机是先停旧画面、30 毫秒后开新的（2026-11-23），#56 里是先开新的、5 秒后才停旧的；
//   连连控先停旧的、约 0.4 秒后开新的（2026-11-30）。推的屏取最近开推的那路画面，几种都对
// - 停了的流在表里再留 restartGrace：UU远程 加屏、撤屏时会停流再重开（2026-11-12），接管时前一台停了不到 1 秒新的一台才开（V12），
//   宽限内仍算在推、推的屏照旧
// - 一轮推流（从没在推到开推，到停了过了宽限）开头列出的屏也记下：每次连接时才列屏的远控，控制端的屏幕列表就是这一份
//   （连连控连上时列一次，之后切屏再列也不刷新控制端，2026-11-30）
import Foundation

/// 一拍里推流日志给出的：在不在推、推哪块屏、这一轮开头列出的屏
public struct CaptureSample: Equatable, Sendable {
    /// nil = 不知道（日志监听没在跑、还在回看）
    public var active: Bool?
    /// 不知道、没在推为 nil
    public var display: DisplayID?
    /// 这一轮推流开头列出的屏（见 CaptureStreams.listedAtStart）
    public var listed: Set<DisplayID>?

    public init(active: Bool?, display: DisplayID?, listed: Set<DisplayID>?) {
        self.active = active
        self.display = display
        self.listed = listed
    }

    public static let unknown = CaptureSample(active: nil, display: nil, listed: nil)
}

public struct CaptureStreams: Sendable {
    /// 停了之后等这么久，没有重新开推才算真的停了
    public static let restartGrace: TimeInterval = 3

    private struct Stream: Sendable {
        /// 开推前最后描述的那块屏（先枚举全部屏幕，再为要推的那块建过滤器、开推）
        let display: DisplayID?
        /// 登记了声音输出
        let sound: Bool
        let started: Date
        var stopped: Date?

        /// 还开着，或停了还在宽限里
        func alive(at now: Date) -> Bool {
            stopped.map { now.timeIntervalSince($0) <= CaptureStreams.restartGrace } ?? true
        }
    }

    private let audio: CaptureAudio
    /// 按 SCStream 的地址记；地址之后给新开的流用时，开推那一刻整条换掉。过了宽限的流去掉，表不越记越长
    private var streams: [UInt64: Stream] = [:]
    /// 登记了声音输出、还没开推的流
    private var soundOutputs: Set<UInt64> = []
    private var lastDescribed: DisplayID?
    /// 上一次开推之后描述过的屏：下一次开推前的那遍枚举
    private var describedSinceStart: Set<DisplayID> = []
    /// 这一轮开头那次开推前列出的屏
    private var runListing: Set<DisplayID>?

    public init(audio: CaptureAudio) {
        self.audio = audio
    }

    public mutating func apply(_ record: CaptureLogRecord) {
        streams = streams.filter { $0.value.alive(at: record.date) }
        switch record.event {
        case .displayDescribed(let id):
            lastDescribed = id
            describedSinceStart.insert(id)
        case .soundAdded(let stream):
            soundOutputs.insert(stream)
        case .captureStarted(let stream):
            // 表里已经没有活着的流（上面刚按这一刻清过）：这是新一轮的开头
            if streams.isEmpty { runListing = describedSinceStart }
            describedSinceStart = []
            streams[stream] = Stream(display: lastDescribed, sound: soundOutputs.remove(stream) != nil, started: record.date)
        case .captureStopped(let stream), .released(let stream):
            // 表里没有的流是回看范围之前开推的（回看从一轮推流的中途接上）：记一路占位，
            // 宽限内接着开推的仍算这一轮，这一轮开头列出的屏就是不知道，不拿中途切屏时的那遍枚举充数
            if streams[stream] == nil { streams[stream] = Stream(display: nil, sound: false, started: .distantPast) }
            // 停和释放各打一句（停有时还重复一句），按第一句算
            if streams[stream]?.stopped == nil { streams[stream]?.stopped = record.date }
        }
    }

    public func isActive(at now: Date) -> Bool {
        streams.values.contains { $0.alive(at: now) }
    }

    /// 有没有开推后一直没停的流：正常收尾都先停流，抓屏进程这时退出多半是崩溃了
    public var hasUnstoppedStream: Bool {
        streams.values.contains { $0.stopped == nil }
    }

    /// 此刻在推的屏：最近开推的那路画面推的屏。没在推、只剩另走的声音流、开推前没看到屏的描述时为 nil
    public func streamingDisplay(at now: Date) -> DisplayID? {
        streams.values.filter { $0.alive(at: now) && carriesPicture($0) }.max { $0.started < $1.started }?.display
    }

    /// 这一轮推流开头那次开推前列出的屏；没在推、这一轮的开头没看到（比回看的范围还早）时为 nil
    public func listedAtStart(at now: Date) -> Set<DisplayID>? {
        guard isActive(at: now), let runListing, !runListing.isEmpty else { return nil }
        return runListing
    }

    public func sample(at now: Date) -> CaptureSample {
        CaptureSample(active: isActive(at: now), display: streamingDisplay(at: now), listed: listedAtStart(at: now))
    }

    private func carriesPicture(_ stream: Stream) -> Bool {
        audio == .noSeparateStream || !stream.sound
    }

    /// 日志监听（重新）启动时：先按时间回放启动前的日志（有的流整次远程只开推一次，不回放就以为没在推），
    /// 再接上启动后收到的；两段重叠的部分按时间去掉。
    /// 启动前的日志只认 process（此刻的抓屏进程）打的：进程崩溃时不留停流日志，上一个进程开的流
    /// 永远等不到「停」，放进来会一直算推流中。process 为 nil（没在运行）时启动前的日志一条不认
    public static func resumed(history: [CaptureLogRecord], live: [CaptureLogRecord], process: pid_t?, audio: CaptureAudio) -> CaptureStreams {
        var streams = CaptureStreams(audio: audio)
        for r in history where process != nil && r.processID == process { streams.apply(r) }
        let after = history.last?.date ?? .distantPast
        for r in live where r.date > after { streams.apply(r) }
        return streams
    }
}
