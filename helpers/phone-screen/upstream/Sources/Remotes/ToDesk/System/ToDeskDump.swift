// --dump-remote todesk：打印从 ToDesk 读到的东西和此刻的屏幕。推流按最近一小时的日志回放到此刻（和正式运行同一套推流表，只认此刻的会话进程）。
// 只读，不碰 ToDesk、不碰屏幕
import Foundation
import RemoteToDesk
import SnugCore
import SnugSystem

@MainActor
package enum ToDeskDump {
    static let replayHours = 1

    package static func run() -> Int32 {
        print("屏幕：")
        RemoteCheckTools.displayLines().forEach { print($0) }
        let session = ToDeskHost.sessionPID()
        print("会话进程：" + (session.map { "\(ToDeskRemote.sessionProcess) \($0)" } ?? "没有（没人连着）"))
        guard let log = RemoteCheckTools.captureLog(ToDeskRemote.capture, hours: replayHours) else {
            print("推流：读不出系统日志")
            return 1
        }
        let streams = CaptureStreams.resumed(history: log.records, live: [], process: session, audio: ToDeskRemote.capture.audio)
        let signals = ToDeskSignals(sessionRunning: session != nil, capture: streams.sample(at: Date()))
        let mine = log.records.filter { session != nil && $0.processID == session }.count
        print("推流：最近 \(replayHours) 小时 \(log.records.count) 条，此刻的会话进程 \(mine) 条")
        print("信号：\(signals)")
        let observation = signals.observation
        print("在场：\(observation.present ? "是" : "否")；推的屏：\(observation.streamedDisplay.map { "#\($0)" } ?? "不知道")")
        return 0
    }
}
