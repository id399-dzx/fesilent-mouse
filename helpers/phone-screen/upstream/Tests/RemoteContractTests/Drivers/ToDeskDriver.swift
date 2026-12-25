import CoreGraphics
import Foundation
import RemoteToDesk
import SnugCore

/// ToDesk：会话进程、推流两路。推流走正式的推流表（CaptureStreams），不是直接填
struct ToDeskDriver: RemoteDriver {
    let identity = ToDeskRemote.identity
    let namesControllers = false
    let reportsStreamedDisplay = true
    let injectorPath = "/Applications/ToDesk.app/Contents/Helpers/ToDesk_Session.app/Contents/MacOS/ToDesk_Session"
    let appBundleID = ToDeskRemote.bundleID

    func idle() -> RemoteObservation {
        signals(session: false, capture: [])
    }

    func unreadable() -> RemoteObservation {
        ToDeskSignals(sessionRunning: false, capture: .unknown).observation
    }

    func connected(controllers: [String]) -> RemoteObservation {
        signals(session: true, capture: [.displayDescribed(1), .captureStarted(stream: 1)])
    }

    func streaming(_ display: DisplayID) -> RemoteObservation {
        signals(session: true, capture: [.displayDescribed(display), .captureStarted(stream: 1)])
    }

    /// 随时认屏：会话中新建的屏手机端马上选得到，不报选不到的屏
    func reaching(listed: Set<DisplayID>, online: Set<DisplayID>) -> RemoteObservation? { nil }

    /// 触摸模式（2026-12-09 iPhone 真机实测，docs/remotes/todesk/README.md）：点按是左键按下、二三十到六十多毫秒后抬起，不挪光标；
    /// 长按松手、单指直接滑什么都不发；按住约半秒再拖，开拖时才发左键按下，接着约每 20～40 毫秒一次拖动、抬起，抬起后在松手处挪一下光标。
    /// 安卓端的方言只差在点按、长按都是松手时同一毫秒按下抬起（长按因此成单击），单指滑在松手处挪一下光标
    func touchEvents(_ gesture: FingerGesture) -> [PointerEvent] {
        let p = CGPoint(x: 200, y: 400)
        switch gesture {
        case .tap:
            return [PointerEvent(.leftDown, at: p, time: 10), PointerEvent(.leftUp, at: p, time: 10.03)]
        case .holdRelease, .slide:
            return []
        case .holdDrag:
            let drags = (1...12).map { i in PointerEvent(.leftDrag, at: CGPoint(x: 200, y: 400 - Double(i) * 12), time: 10 + Double(i) * 0.03) }
            let end = CGPoint(x: 200, y: 256)
            return [PointerEvent(.leftDown, at: p, time: 10)] + drags + [PointerEvent(.leftUp, at: end, time: 10.4), PointerEvent(.move, at: end, time: 10.403)]
        }
    }

    /// 长按松手、单指滑：iPhone 端都不发，App 什么也收不到（安卓端长按是单击）。右键用双指点，ToDesk 自己发。
    /// 长按拖：按住再拖是唯一发得出手指轨迹的单指操作，照连连控的定法换成滚动，不再是选择
    func outcome(_ gesture: FingerGesture) -> GestureOutcome {
        switch gesture {
        case .tap: gesture.standard
        case .holdRelease, .slide: GestureOutcome()
        case .holdDrag: GestureOutcome(scrolls: 1)
        }
    }

    /// 按顺序回放这几条推流事件，再在最后一条之后问推流状态
    private func signals(session: Bool, capture events: [CaptureLogEvent]) -> RemoteObservation {
        let start = Date(timeIntervalSinceReferenceDate: 0)
        var streams = CaptureStreams(audio: ToDeskRemote.capture.audio)
        for (i, event) in events.enumerated() { streams.apply(CaptureLogRecord(date: start + Double(i) * 0.1, event: event)) }
        return ToDeskSignals(sessionRunning: session, capture: streams.sample(at: start + 1)).observation
    }
}
