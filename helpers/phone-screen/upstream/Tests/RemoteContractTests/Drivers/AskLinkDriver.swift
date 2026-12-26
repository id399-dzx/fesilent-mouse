import CoreGraphics
import Foundation
import RemoteAskLink
import SnugCore

/// 连连控：浮窗、推流两路。推流走正式的推流表（CaptureStreams），不是直接填
struct AskLinkDriver: RemoteDriver {
    let identity = AskLinkRemote.identity
    let namesControllers = false
    let reportsStreamedDisplay = true
    let injectorPath = "/Applications/AskLink.app/Contents/MacOS/AskLink"
    let appBundleID = AskLinkRemote.bundleID

    func idle() -> RemoteObservation {
        signals(overlay: false, capture: [])
    }

    func unreadable() -> RemoteObservation {
        AskLinkSignals(overlayVisible: false, capture: .unknown).observation(online: nil, main: nil)
    }

    func connected(controllers: [String]) -> RemoteObservation {
        signals(overlay: true, capture: [.displayDescribed(1), .captureStarted(stream: 1)])
    }

    func streaming(_ display: DisplayID) -> RemoteObservation {
        signals(overlay: false, capture: [.displayDescribed(display), .captureStarted(stream: 1)])
    }

    /// 连连控每次连接时列一次屏：连上那次开推前列出的就是控制端的屏幕列表（主屏取编号最小的那块）
    func reaching(listed: Set<DisplayID>, online: Set<DisplayID>) -> RemoteObservation? {
        signals(overlay: true, capture: listed.sorted().map { .displayDescribed($0) } + [.captureStarted(stream: 1)], online: online, main: online.min())
    }

    /// 触控模式（2026-11-30 安卓端实测，docs/remotes/asklink/README.md）：点按在落点发左键按下、20 毫秒后抬起；
    /// 按住约半秒再拖，发按下处的左键按下、约 60 次每秒的拖动、抬起。按住约 1 秒它自己发右键，单指直接滑不发
    func touchEvents(_ gesture: FingerGesture) -> [PointerEvent] {
        let p = CGPoint(x: 200, y: 400)
        let down = PointerEvent(.leftDown, at: p, time: 10)
        return switch gesture {
        case .tap: [down, PointerEvent(.leftUp, at: p, time: 10.02)]
        case .holdRelease, .slide: []
        case .holdDrag:
            [down] + (1...6).map { PointerEvent(.leftDrag, at: CGPoint(x: 200, y: 400 + Double($0) * 15), time: 10.004 + Double($0) * 0.016) }
                + [PointerEvent(.leftUp, at: CGPoint(x: 200, y: 490), time: 10.12)]
        }
    }

    /// 长按松手：右键是连连控自己发的，不经 Snug。长按拖：按住再拖是唯一发得出手指轨迹的单指操作，换成滚动（主人 11-30 定），
    /// 不再是选择。单指滑：连连控不发（手机本地平移，竖屏铺满时也不发，真机实测）
    func outcome(_ gesture: FingerGesture) -> GestureOutcome {
        switch gesture {
        case .tap: gesture.standard
        case .holdRelease, .slide: GestureOutcome()
        case .holdDrag: GestureOutcome(scrolls: 1)
        }
    }

    /// 按顺序回放这几条推流事件，再在最后一条之后问推流状态
    private func signals(overlay: Bool, capture events: [CaptureLogEvent], online: Set<DisplayID>? = nil, main: DisplayID? = nil) -> RemoteObservation {
        let start = Date(timeIntervalSinceReferenceDate: 0)
        var streams = CaptureStreams(audio: AskLinkRemote.capture.audio)
        for (i, event) in events.enumerated() { streams.apply(CaptureLogRecord(date: start + Double(i) * 0.1, event: event)) }
        return AskLinkSignals(overlayVisible: overlay, capture: streams.sample(at: start + 1)).observation(online: online, main: main)
    }
}
