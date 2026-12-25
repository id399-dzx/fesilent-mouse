// 一拍里对连连控的观测：浮窗、推流两路信号，怎么算在场，怎么交给核心。
// 推流是主信号：被远程就开推，断开就停（控制端突然消失时 20 秒后停）。浮窗是补充：有时不出（2026-11-30 真机那次），
// 出的时候比推流多留一会（控制端突然消失时 56 秒后才收）。电源断言本机当控制端时也有，不用
import Foundation
import SnugCore

package struct AskLinkSignals: Equatable, Sendable, CustomStringConvertible {
    /// 被远程时的浮窗在屏
    package var overlayVisible: Bool
    /// 推流日志：在不在推、推哪块屏、这一轮开头列出的屏
    package var capture: CaptureSample

    package init(overlayVisible: Bool, capture: CaptureSample) {
        self.overlayVisible = overlayVisible
        self.capture = capture
    }

    /// 任一路给出了在场的正面证据。推流「不知道」（日志监听没在跑、还在回看）不算缺席的证据
    package var isPresent: Bool { overlayVisible || capture.active == true }

    /// 交给核心的中性观测。online：此刻在线的屏，读不到为 nil（不在场时不用读）；main：此刻的主屏
    package func observation(online: Set<DisplayID>?, main: DisplayID?) -> RemoteObservation {
        RemoteObservation(present: isPresent, controllers: [], streamedDisplay: capture.display, evidence: description,
                          unreachableDisplays: unreachable(online: online, main: main))
    }

    /// 这次连接选不到的屏。控制端的屏幕列表连上时就定了块数（那一刻列出几块就几项），
    /// 选第 N 项时 Mac 端按此刻的顺序取第 N 块：主屏在前，其余按编号从小到大（2026-11-30 实测：撤掉 Monitor2 那块、另建一块再选 Monitor2，推的是新建的）。
    /// 所以排在块数之外的选不到；正在推的那块显然选得到。没在连着（下次连上会重新列）、不知道连上时列了几块、读不到在线的屏时为 nil
    func unreachable(online: Set<DisplayID>?, main: DisplayID?) -> Set<DisplayID>? {
        guard isPresent, let listed = capture.listed, let online else { return nil }
        let order = online.sorted { ($0 == main ? 0 : 1, $0) < ($1 == main ? 0 : 1, $1) }
        var reachable = Set(order.prefix(listed.count))
        if let shown = capture.display { reachable.insert(shown) }
        return online.subtracting(reachable)
    }

    /// 写进连入、断开日志；自检按 CaptureCheck.signals(in:) 读回 overlay、capture 两项，改写法时和往返测试一起改
    package var description: String {
        let streaming = capture.active.map { $0 ? "是" : "否" } ?? "未知"
        let listed = capture.listed.map { " 连上时列出=" + $0.sorted().map { "#\($0)" }.joined(separator: "、") } ?? ""
        return "overlay=\(overlayVisible ? "是" : "否") capture=\(streaming)\(listed)"
    }
}
