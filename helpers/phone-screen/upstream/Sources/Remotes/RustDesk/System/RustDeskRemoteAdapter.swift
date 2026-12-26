// RustDesk 的适配器：每拍看一眼两份被控端日志新长出来的行，按时刻合起来跟推流（RustDeskStreams），有一路在推就算在场。
// 头一拍从头读正在写的整份：远程中途打开 Snug 也认得出在推的那几路；比这份更早开始的（跨了日志滚动），要等下一次开推才认得出。
// RustDesk 没在运行就全部清掉：退出、崩溃时来不及打停推，残留的推流说明不了现在。
// 日志读不了、目录写不进时不算在场，原因记一次日志（诊断命令、自检也报）
import Foundation
import RemoteRustDesk
import SnugCore
import SnugSystem

@MainActor
package final class RustDeskRemoteAdapter: RemoteAdapter {
    package static let identity = RustDeskRemote.identity
    private var tails = RustDeskLogs.current.map { LogTail(url: $0, initialWindow: nil) }
    private var streams = RustDeskStreams()
    /// 此刻读不到信号的原因；只在出现、变了、恢复时记日志，不每拍刷
    package private(set) var logProblem: String?
    private var streamed: DisplayID?

    package init() {}

    package func start() {}
    package func stop() {}

    package func sample(wallClock: Date) -> RemoteObservation {
        let unwritable = RustDeskLogs.unwritable()
        var problems = unwritable.isEmpty ? [] : [RustDeskRemote.unwritableLogs(unwritable)]
        var logs: [[RustDeskLogLine]] = []
        for index in tails.indices {
            do { logs.append(try tails[index].poll().compactMap { RustDeskLogLine($0) }) }
            catch { problems.append("读不了 \(tails[index].url.path)：\(error)") }
        }
        RustDeskLogLine.merged(logs).forEach { streams.take($0.event) }
        if ProcessTable.pid(executableName: RustDeskRemote.executable) == nil { streams = RustDeskStreams() }
        note(problems.isEmpty ? nil : problems.joined(separator: "；"))

        let observation = RustDeskRemote.observation(streams, readable: logProblem == nil)
        if observation.streamedDisplay != streamed, let display = observation.streamedDisplay { Log.info("RustDesk 推的屏：#\(display)") }
        streamed = observation.streamedDisplay
        return observation
    }

    private func note(_ problem: String?) {
        guard problem != logProblem else { return }
        if let problem { Log.error("认不出 RustDesk 的远程：\(problem)") } else { Log.info("RustDesk 的日志又读得到了") }
        logProblem = problem
    }
}
