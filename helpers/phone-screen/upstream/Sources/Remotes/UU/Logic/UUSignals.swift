// 一拍里对 UU远程 的观测：三路信号，怎么算在场，怎么交给核心
import Foundation
import SnugCore

package struct UUSignals: Equatable, Sendable, CustomStringConvertible {
    /// UURemoteServer 的覆盖窗口在屏
    package var overlayVisible: Bool
    /// UU 主窗口的控制端表格
    package var controllers: ControllerTable
    /// UURemoteServer 是否在推流。nil = 未知（日志监听没在跑）
    package var captureActive: Bool?

    package init(overlayVisible: Bool, controllers: ControllerTable, captureActive: Bool?) {
        self.overlayVisible = overlayVisible
        self.controllers = controllers
        self.captureActive = captureActive
    }

    /// 任一路信号给出了在场的正面证据：覆盖窗口在屏、认出了控制端、推流在进行。
    /// 表格读不到或没认出控制端都不算缺席的证据（见 ControllerTable）
    package var isPresent: Bool { overlayVisible || !controllers.names.isEmpty || captureActive == true }

    /// 交给核心的中性观测。信号快照就是 description，日志里的写法和抽出适配层之前逐字一样；
    /// 自检按 CaptureCheck.signals(in:) 读回 overlay、capture 两项，改写法时和往返测试一起改
    package func observation(streamedDisplay: DisplayID?) -> RemoteObservation {
        RemoteObservation(present: isPresent, controllers: controllers.names, streamedDisplay: streamedDisplay, evidence: description)
    }

    package var description: String {
        let capture = captureActive.map { $0 ? "是" : "否" } ?? "未知"
        return "overlay=\(overlayVisible ? "是" : "否") 控制端=\(controllers) capture=\(capture)"
    }
}
