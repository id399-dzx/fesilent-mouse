// 推流信号：起一个 `/usr/bin/log stream` 子进程，只看一家远控抓屏进程推流相关的几类日志（CaptureSource.predicate），逐行交给 CaptureLogParser。
// 每次（重新）启动先用 `log show` 回看 replayWindow：有的流整次远程只开推一次（UU远程 的声音流、连连控不切屏时的那一路），
// 远程中途打开 Snug（升级、崩溃后自启）或子进程重启时不回看，就会以为没在推。回看完成前推流状态报「未知」。
// 子进程挂了按退避重启（1→2→5→10→30→60s），跑满 60s 算稳定、退避清零；每次退出与重启都记日志。
// 抓屏进程换了（崩溃重启），旧的推流状态作废：它崩溃时不会留下停流的日志。回看也只认当前进程打的日志。
// 没在跑的时候推流状态报「未知」（nil），连接判定照样靠这家的其他信号
import Foundation
import SnugCore

@MainActor
public final class CaptureLogWatcher {
    static let restartDelays: [TimeInterval] = [1, 2, 5, 10, 30, 60]
    static let stableAfter: TimeInterval = 60
    /// 回看多久（实测 4 小时约 2 秒、几百行）。比这更早开始的远程，要等远控下一次开推（切屏）才认得出
    nonisolated static let replayWindow = "4h"

    /// 日志里的远控名字（「UU 正在推流」）
    private let remote: String
    private let source: CaptureSource
    /// 此刻抓屏进程的进程号；没在运行为 nil。有的远控每次连接单独起一个抓屏进程，没人连着时就是 nil
    private let currentProcess: @MainActor () -> pid_t?
    private var process: Process?
    private var generation = 0
    private var failures = 0
    private var launchedAt = Date.distantPast
    private var wanted = false
    private var streams: CaptureStreams
    /// 回看还没做完：这期间收到的实时记录先攒在这里
    private var buffered: [CaptureLogRecord]?
    /// 推流状态是哪个抓屏进程的（换了进程就作废）
    private var processID: pid_t?

    private var isRunning: Bool { process?.isRunning ?? false }

    public init(remote: String, source: CaptureSource, currentProcess: @escaping @MainActor () -> pid_t?) {
        self.remote = remote
        self.source = source
        self.currentProcess = currentProcess
        streams = CaptureStreams(audio: source.audio)
    }

    public func start() {
        guard !wanted else { return }
        wanted = true
        launch()
    }

    public func stop() {
        wanted = false
        generation += 1
        if let p = process, p.isRunning { p.terminate() }
        process = nil
    }

    /// 此刻在不在推流、推的是哪块屏、这一轮开头列出的屏。监听没在跑，或刚启动、还在回看时都不知道
    public func sample(at date: Date) -> CaptureSample {
        guard isRunning, buffered == nil else { return .unknown }
        noteProcess()
        return streams.sample(at: date)
    }

    /// 抓屏进程换了（或没了），旧的推流状态作废：崩溃的进程不留停流日志，它开的流不清掉会一直算在推。
    /// 流都停过再退出是正常收尾（每次连接单独起抓屏进程的远控，每次断开都这样），记 info；还有流没停就退出、一拍内换了进程，记 warn
    private func noteProcess() {
        let pid = currentProcess()
        guard pid != processID else { return }
        if let old = processID {
            if let pid {
                Log.warn("\(source.process) 进程变了（\(old) → \(pid)），推流状态重来")
            } else if streams.hasUnstoppedStream {
                Log.warn("\(source.process) 进程 \(old) 退出时还有流没停（多半崩溃了），推流状态清空")
            } else {
                Log.info("\(source.process) 进程 \(old) 退出了，推流状态清空")
            }
            streams = CaptureStreams(audio: source.audio)
        }
        processID = pid
    }

    private func launch() {
        generation += 1
        let gen = generation
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/usr/bin/log")
        p.arguments = ["stream", "--style", "ndjson", "--predicate", source.predicate]
        let out = Pipe(), err = Pipe()
        p.standardOutput = out
        p.standardError = err
        // readabilityHandler 不保证每次在同一个线程上回调
        let lines = Locked(CaptureLogLineBuffer(source))
        out.fileHandleForReading.readabilityHandler = { [weak self] handle in
            let data = handle.availableData
            guard !data.isEmpty else {
                handle.readabilityHandler = nil
                return
            }
            let records = lines.withLock { $0.feed(data) }
            guard !records.isEmpty else { return }
            DispatchQueue.main.async { [weak self] in
                MainActor.assumeIsolated { self?.receive(records, generation: gen) }
            }
        }
        p.terminationHandler = { [weak self] proc in
            let status = proc.terminationStatus
            let stderr = String(decoding: err.fileHandleForReading.availableData.prefix(300), as: UTF8.self)
            DispatchQueue.main.async {
                MainActor.assumeIsolated { self?.exited(status: status, stderr: stderr, generation: gen) }
            }
        }
        do {
            try p.run()
        } catch {
            Log.error("\(remote) 推流日志监听启动失败：\(error)")
            process = nil
            scheduleRestart(generation: gen)
            return
        }
        process = p
        launchedAt = Date()
        streams = CaptureStreams(audio: source.audio)
        buffered = []
        Log.info("\(remote) 推流日志监听已启动（log pid \(p.processIdentifier)\(failures > 0 ? "，第 \(failures) 次重启" : "")），回看 \(Self.replayWindow)")
        replay(generation: gen)
    }

    private func receive(_ records: [CaptureLogRecord], generation gen: Int) {
        guard gen == generation else { return }
        if buffered != nil {
            buffered?.append(contentsOf: records)
        } else {
            for r in records { streams.apply(r) }
        }
    }

    /// 回看启动前的日志（log show 要一两秒，放在后台），做完接上这期间攒下的实时记录
    private func replay(generation gen: Int) {
        let source = source, remote = remote
        DispatchQueue.global(qos: .utility).async { [weak self] in
            let history = Self.readHistory(source, remote: remote)
            DispatchQueue.main.async {
                MainActor.assumeIsolated { self?.finishReplay(history, generation: gen) }
            }
        }
    }

    /// 回看失败返回 nil：照常只靠实时日志
    nonisolated private static func readHistory(_ source: CaptureSource, remote: String) -> [CaptureLogRecord]? {
        do {
            return try SystemLog.capture(source, last: replayWindow).records
        } catch {
            Log.warn("\(remote) 推流日志回看失败：\(error)")
            return nil
        }
    }

    private func finishReplay(_ history: [CaptureLogRecord]?, generation gen: Int) {
        guard gen == generation, let live = buffered else { return }
        buffered = nil
        // 按回看做完这一刻的进程筛：回看要一两秒，这期间抓屏进程可能换了（每次连接单独起的远控刚好连上），
        // 按启动时的进程筛会把新进程的开推丢掉（它在回看里被筛掉，实时那份又因早于回看末尾被去重）
        processID = currentProcess()
        streams = CaptureStreams.resumed(history: history ?? [], live: live, process: processID, audio: source.audio)
        let now = Date()
        let summary = streams.isActive(at: now)
            ? "\(remote) 正在推流（屏 \(streams.streamingDisplay(at: now).map(String.init) ?? "未知")）" : "\(remote) 没在推流"
        // 只数当前进程的：上一个进程的记录不参与回放，日志里要看得出来
        let mine = history.map { h in h.filter { processID != nil && $0.processID == processID }.count }
        Log.info("\(remote) 推流日志回看完成（\(history.map { "\($0.count) 条，当前 \(source.process) 的 \(mine ?? 0) 条" } ?? "失败，只看实时日志")）：\(summary)")
    }

    private func exited(status: Int32, stderr: String, generation gen: Int) {
        guard gen == generation, wanted else { return }
        process = nil
        let ran = Date().timeIntervalSince(launchedAt)
        let detail = stderr.trimmingCharacters(in: .whitespacesAndNewlines)
        Log.warn("\(remote) " + String(format: "推流日志监听退出（状态 %d，跑了 %.0fs）", status, ran) + (detail.isEmpty ? "" : "：\(detail)"))
        scheduleRestart(generation: gen, ranFor: ran)
    }

    private func scheduleRestart(generation gen: Int, ranFor ran: TimeInterval = 0) {
        failures = ran >= Self.stableAfter ? 1 : failures + 1
        let delay = Self.restartDelays[min(failures, Self.restartDelays.count) - 1]
        Log.info("\(remote) 推流日志监听 \(Int(delay))s 后第 \(failures) 次重启")
        DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in
            MainActor.assumeIsolated {
                guard let self, self.wanted, self.generation == gen else { return }
                self.launch()
            }
        }
    }
}
