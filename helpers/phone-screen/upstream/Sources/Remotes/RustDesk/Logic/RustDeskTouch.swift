// RustDesk 的手势整理（源码依据 1.5.5 flutter/lib/common/widgets/remote_input.dart；手机端用触屏模式）。
// 手机在本地认好手势再发鼠标事件，都是先把光标移到手指处、再发按键：
// - 点按：移动，左键按下、抬起；双击：先移动，约 75ms 后两次按下、抬起
// - 单指滑：移到落点，左键按下，之后移动、拖动，抬起。手机过了起滑距离才发按下，所以按下后有挪动就是滑动
// - 长按：移动，右键按下、抬起，松手时多一个左键抬起。按住再拖也是这样、之后的拖动不发，选不了字
// - 双指只在手机上缩放画面，结束时多一个左键抬起；三指上下发滚轮（不看，原样放行）
// 被控端处理按键不看坐标，enigo 取系统此刻的光标位置（src/server/input_service.rs、macos_impl.rs 的 mouse_down），
// 紧跟在移动后面时系统还没挪过去，按键就落在上一次的位置（不开 Snug 点按 36 次错 4 次，iPhone 录制 18 次错 13 次）。
// 所以这里的规则只有一句：按键落在 RustDesk 上一次把光标移到的地方。
// 长按发的右键交给翻译器当「长按松手」，在纠正后的位置补一个右键，原来那对作废。
// 手机已经认好了手势，Snug 不再按到达的间隔重判：没挪过就抬起的左键是点按，抬起用按下的时刻（网络把抬起拖晚了也不会变成长按）
import Foundation
import SnugCore

package struct RustDeskTouch: TouchNormalizer {
    package static let consumes: Set<PointerEvent.Kind> = [.move, .leftDown, .leftDrag, .leftUp, .rightDown, .rightUp]

    /// 这一按是什么
    private enum Press: Equatable {
        /// 左键还没挪过：手机认好的点按，记着按下的时刻
        case tap(since: TimeInterval)
        /// 左键按下后挪过：滑动
        case slide
        /// 右键：手机认出的长按
        case right
    }

    /// RustDesk 上一次把光标移到哪（移动、拖动都算）；还没见过为 nil
    private var cursor: CGPoint?
    private var press: Press?

    package init() {}

    package mutating func normalize(_ event: PointerEvent) -> Normalized {
        switch event.kind {
        case .move, .leftDrag:
            cursor = event.location
            // 按着左键时的移动也是滑动的一段：enigo 看系统的按键状态决定发移动还是拖动，按下被 Snug 扣着、或刚按下系统还没记上时发的是移动
            let drag = TouchInput(.drag, at: event.location, time: event.time)
            switch press {
            case .tap:
                press = .slide
                return Normalized(before: [TouchInput(.recognized(.slide), at: event.location, time: event.time)], current: drag)
            case .slide: return Normalized(current: drag)
            case .right, nil: return .ignored
            }
        case .leftDown, .rightDown:
            let before = lostRelease(event)
            press = event.kind == .leftDown ? .tap(since: event.time) : .right
            return Normalized(before: before, current: TouchInput(.press, at: cursor ?? event.location, time: event.time))
        case .leftUp:
            let at = cursor ?? event.location
            switch press {
            case .tap(let since):
                press = nil
                return Normalized(current: TouchInput(.release, at: at, time: since))
            case .slide:
                press = nil
                return Normalized(current: TouchInput(.release, at: at, time: event.time))
            // 长按、双指之后多出的那个抬起没有对应的按下：不交翻译器
            case .right, nil: return .ignored
            }
        case .rightUp:
            guard press == .right else { return .ignored }
            press = nil
            let at = cursor ?? event.location
            return Normalized(before: [TouchInput(.recognized(.hold), at: at, time: event.time)], current: TouchInput(.release, at: at, time: event.time))
        }
    }

    /// 按着时又来按下：上一下的抬起丢了（监听被系统停用过；手机上单指滑到一半加成三指，RustDesk 不发抬起）。
    /// 当成滑动收掉：不点、不出右键，扣着的按下作废，翻译器从这一下重新来
    private func lostRelease(_ event: PointerEvent) -> [TouchInput] {
        let at = cursor ?? event.location, time = event.time
        switch press {
        case nil: return []
        case .slide: return [TouchInput(.release, at: at, time: time)]
        case .tap, .right: return [TouchInput(.recognized(.slide), at: at, time: time), TouchInput(.release, at: at, time: time)]
        }
    }
}
