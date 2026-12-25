// 一拍里对 ToDesk 的观测：会话进程、推流两路，怎么算在场，怎么交给核心。
// 在场看会话进程：进入桌面才起，断开后约 1 秒退出；手机切到后台、会话还留着时它也在，回来接着看。文件传输不起会话进程。
// 推流只用来认推的是哪块屏。被控面板（文件传输也弹）、电源断言（比连上早 20 多秒）都不用
import Foundation
import SnugCore

package struct ToDeskSignals: Equatable, Sendable, CustomStringConvertible {
    /// 会话进程在：有人进入了桌面
    package var sessionRunning: Bool
    /// 推流日志：在不在推、推哪块屏
    package var capture: CaptureSample

    package init(sessionRunning: Bool, capture: CaptureSample) {
        self.sessionRunning = sessionRunning
        self.capture = capture
    }

    /// 交给核心的中性观测。随时认屏，不报选不到的屏
    package var observation: RemoteObservation {
        RemoteObservation(present: sessionRunning, controllers: [], streamedDisplay: capture.display, evidence: description)
    }

    /// 写进连入、断开日志，排查误判时看是哪一路在变
    package var description: String {
        "session=\(sessionRunning ? "是" : "否") capture=\(capture.active.map { $0 ? "是" : "否" } ?? "未知")"
    }
}
