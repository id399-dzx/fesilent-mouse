// --dump-remote asklink：打印从连连控读到的东西和此刻的屏幕。推流按最近一小时的日志回放到此刻（和正式运行同一套推流表）。
// 只读，不碰连连控、不碰屏幕
import CoreGraphics
import Foundation
import RemoteAskLink
import SnugCore
import SnugSystem

@MainActor
package enum AskLinkDump {
    static let replayHours = 1

    package static func run() -> Int32 {
        print("屏幕：")
        RemoteCheckTools.displayLines().forEach { print($0) }
        guard let pid = AskLinkHost.pid() else {
            print("连连控没有在运行")
            return 1
        }
        print("主程序：\(AskLinkRemote.process) \(pid)")
        let windows = AskLinkHost.windows(of: pid)
        print("在屏的窗口：" + (windows.isEmpty ? "没有" : ""))
        for w in windows {
            print("  层级 \(w.layer) @\(Int(w.bounds.minX)),\(Int(w.bounds.minY)) \(Int(w.bounds.width))×\(Int(w.bounds.height))"
                + (w.layer == AskLinkRemote.overlayLayer ? "（被远程时的浮窗）" : ""))
        }
        guard let log = RemoteCheckTools.captureLog(AskLinkRemote.capture, hours: replayHours) else {
            print("推流：读不出系统日志")
            return 1
        }
        let mine = log.records.filter { $0.processID == pid }
        let streams = CaptureStreams.resumed(history: mine, live: [], process: pid, audio: AskLinkRemote.capture.audio)
        let signals = AskLinkSignals(overlayVisible: AskLinkHost.overlayVisible(), capture: streams.sample(at: Date()))
        print("推流：最近 \(replayHours) 小时 \(mine.count) 条")
        print("信号：\(signals)")
        let observation = signals.observation(online: Screens.online().map(Set.init), main: CGMainDisplayID())
        print("在场：\(observation.present ? "是" : "否")；推的屏：\(observation.streamedDisplay.map { "#\($0)" } ?? "不知道")"
            + (observation.unreachableDisplays.map { $0.isEmpty ? "；在线的屏这次连接都选得到" : "；这次连接选不到：" + $0.sorted().map { "#\($0)" }.joined(separator: "、") } ?? ""))
        return 0
    }
}
