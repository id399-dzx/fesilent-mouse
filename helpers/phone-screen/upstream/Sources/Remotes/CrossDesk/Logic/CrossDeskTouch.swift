// CrossDesk 的手势整理：把它注入的鼠标事件整理成标准手指输入，交给 Snug 共用的翻译器（滚动带惯性、长按选择、长按松手右键、关闭按钮）。
// CrossDesk 的线上只有鼠标，手机端的手势先在手机上认好再发，iOS 和安卓发法不同（手机端都要收起 1.7.8 起默认显示的虚拟鼠标，
// 显示时点按落在箭头处，见 docs/remotes/crossdesk）。
// iOS（1.7.6 起，RemoteTouchInputView.swift）：
// - 点一下：在手指处发移动、左键按下、抬起，同一时刻发出（真机 13/13 在 2ms 内到齐）
// - 长按 0.35 秒：在手指处发移动、左键按下；之后拖动（按着左键的移动），松手发抬起
// - 单指滑：「绝对鼠标」下只发不按键的移动，坐标就是手指位置，开始和结束都没有信号；
//   「相对鼠标」（默认）下只发光标位移，拿不到手指位置，翻译不了
// - 虚拟鼠标键：在光标处发左键按下、抬起，前面不带移动
// 所以这里：不按键的移动合成手指的按下、拖动，停 slideEnd 没有新移动、或手指落到别处就补抬起；
// 左键按下后没有很快抬起的是长按，告诉翻译器「已认出长按」；虚拟鼠标键原样放行。
// 「绝对鼠标」还是「相对鼠标」看每一下开头落在哪：相对鼠标每一下都从光标停的地方开始，绝对鼠标从手指落点开始。
// 安卓（1.7.8，RemoteVideoView.java；模拟器录制）：手指当左键。落下时发一个移动；滑动挪过防抖距离时在落点再发一个移动和左键按下，
// 之后左键拖动、抬起；点按在抬起处发移动和左键（真手机上偏开落点几点）；按住到系统的长按时限（默认约 0.4 秒）直接发右键。
// 认出滑动的那个左键按下（见 pressesLikeAButton）后按直通整理（左键按下、拖动、抬起一对一交给翻译器），移动原样放行；
// 之后见到相对鼠标（vote）或 iOS 的单指滑（escapesButton）再改过来
import Foundation
import SnugCore

package struct CrossDeskTouch: TouchNormalizer {
    /// 手机端在发什么
    package enum Feed: Equatable, Sendable {
        /// 还看不出（刚开监听）：不合成滑动
        case unknown
        /// 绝对鼠标：手指位置
        case finger
        /// 相对鼠标：光标位移，翻译不了滑动
        case cursor
        /// 安卓绝对鼠标：手指当左键（按下、拖动、抬起），和直通一样
        case button
    }

    /// iOS 客户端按住 0.35 秒才认长按（heldDrag.minimumPressDuration）：左键按下到达时，手指已经按了这么久
    static let clientHoldDelay: TimeInterval = 0.35
    /// 左键按下后这么久还没抬起就是长按：Snug 按住 0.5 秒算长按，减掉客户端已经等的
    static let holdAfterDown = TouchTranslator.holdDuration - clientHoldDelay
    /// 点按、长按的那个移动和左键按下同一时刻发出：按下前这么久内、同一位置有移动才是手指，否则是虚拟鼠标键
    static let touchMoveLead: TimeInterval = 0.02
    /// 安卓滑动的左键按下最多比落下时那个移动晚这么久：过了系统的长按时限（默认约 0.4 秒，可在无障碍设置里调大）就发右键、不再滑。
    /// 只有上限有意义（模拟器上落点到左键 27–117ms，双击第二下只隔 1–3ms）；放得太宽会把 iOS 的点按误认成安卓
    static let buttonPressLag: TimeInterval = 0.6
    /// 单指滑停这么久没有新的移动，算松手（真机：滑动中停顿最长 0.275 秒，下一下最快隔 0.296 秒）
    static let slideEnd: TimeInterval = 0.3
    /// 隔开至少这么久、又跳出这么远的移动，是手指抬起后落到了别处：抬手再落下、再挪出客户端的防抖，比这快不了。
    /// 网络成团时滑动中也会隔 60–100ms 跳一大步（真机最大 85 点）；隔 0.15 秒以上的单步最大 73 点
    static let landingGap: TimeInterval = 0.15
    static let landingJump = 80.0
    /// 滑动中停了这么久以后的那个移动先扣一下（最多 touchMoveLead），看是不是点按的移动
    static let pauseGap: TimeInterval = 0.06
    /// 落点之后挪不到这么远的移动也先扣一下：真安卓手机点按时，抬起处那个移动偏开落点几点、紧跟左键按下，是点按不是滑动
    static let tapWobble = TouchTranslator.slop
    /// 认作安卓后，开头落到别处的一下连着这么多个挪动的不按键移动（连开头），是 iOS 绝对鼠标的单指滑：
    /// 安卓按左键前最多发落点和它附近的一个移动，凑不到 3 个
    static let strayMoves = 3
    /// 安静这么久之后的第一个移动算一下的开头，拿来判手机端在发什么；隔太久（本机的鼠标可能动过光标）的不算
    static let gestureGap: TimeInterval = 0.25
    static let voteWindow: TimeInterval = 10
    /// 开头和上一个事件在同一点（相对鼠标每一下都从光标停的地方开始）；连续这么多下都这样才认作相对鼠标，中间有一下挪开就重新数。
    /// 绝对鼠标原地再点、按住不动再接着滑也会这样，分不出来：误认了只是一下滑动不滚，下一下手指落到别处就恢复。
    /// 11-23 手机实测中途从绝对鼠标切到相对鼠标时没认出来（原因未查，见上下文文档 6.3）；一开始就是相对鼠标的不受影响（从没认作绝对鼠标，移动照常放行）
    static let samePlace = 0.5
    static let cursorVotes = 3

    package static let consumes: Set<PointerEvent.Kind> = [.move, .leftDown, .leftDrag, .leftUp]

    package private(set) var feed = Feed.unknown
    /// 安卓手指当左键，按直通整理
    private var direct = DirectTouch()

    /// 连续几下开头落在上一个事件的位置上
    private var cursorRun = 0
    /// 认作安卓后，这一下（开头落到别处）连着几个挪动的不按键移动
    private var strays = 0
    /// 这一按：手指的（交翻译器）还是虚拟鼠标键的（原样放行）
    private enum Press { case finger(down: PointerEvent, held: Bool), virtual }
    private var press: Press?
    /// 正在合成的滑动：上一个移动
    private var slide: PointerEvent?
    /// 扣着的移动：滑动中停了一下后的、或落点之后挪得不远的那个。可能是点按、长按的移动（紧跟着就是同一点的左键按下），
    /// 先扣着看下一个事件
    private var paused: PointerEvent?
    /// 一个孤立的移动：可能是滑动的头，也可能是点按前那个移动（看下一个事件）
    private var candidate: PointerEvent?
    /// 一下的落点：前面安静的那个移动（上一个事件不是移动，或隔了 gestureGap 以上），之后同一点的移动不顶掉它；
    /// 安卓落下时的那个移动就是它，认安卓看它（pressesLikeAButton）
    private var landing: PointerEvent?
    private var last: PointerEvent?

    package init() {}

    package var deadline: TimeInterval? {
        // 扣着的移动说明手指在 slideEnd 之内又动了：先等它见分晓，滑动的收尾从它算起（不然停 0.28–0.3 秒时收尾先到，抬起记在扣着的移动之前）
        if let paused { return paused.time + Self.touchMoveLead }
        return slide.map { $0.time + Self.slideEnd }
    }

    package mutating func tick(at time: TimeInterval) -> [TouchInput] {
        var inputs: [TouchInput] = []
        if let p = paused, time >= p.time + Self.touchMoveLead {
            paused = nil
            inputs += slideOn(to: p)
        }
        // 停手收尾：抬起记在最后一个移动的时刻，翻译器按松手前的速度带惯性
        if let s = slide, time >= s.time + Self.slideEnd {
            slide = nil
            inputs.append(TouchInput(.release, at: s.location, time: s.time))
        }
        return inputs
    }

    package mutating func normalize(_ event: PointerEvent) -> Normalized {
        defer {
            trackLanding(event)
            last = event
        }
        var before = settlePaused(by: event)
        if event.kind == .leftDown, feed != .button, pressesLikeAButton(event) {
            before += interruptSlide(at: event.time)
            candidate = nil
            press = nil
            strays = 0
            feed = .button
        }
        vote(event)
        if feed == .button, escapesButton(event) {
            feed = .finger
            // 这一下前面的移动已经原样放行，从上一个接着滑
            candidate = last
        }
        if feed == .button {
            let current = direct.normalize(event)
            return Normalized(before: before + current.before, current: current.current)
        }
        switch event.kind {
        case .move: return move(event, before: before)
        case .leftDown:
            before += interruptSlide(at: event.time)
            candidate = nil
            guard let l = last, l.kind == .move, distance(l.location, event.location) <= Self.samePlace,
                  event.time - l.time <= Self.touchMoveLead else {
                press = .virtual
                return Normalized(before: before, current: nil)
            }
            press = .finger(down: event, held: false)
            return Normalized(before: before, current: TouchInput(.press, at: event.location, time: event.time))
        case .leftDrag:
            guard case .finger(let down, let held) = press else { return Normalized(before: before, current: nil) }
            // 左键按下后有拖动：客户端认出了长按（单指滑不按键），之后是选择
            press = .finger(down: down, held: true)
            if !held { before.append(TouchInput(.recognized(.hold), at: event.location, time: event.time)) }
            return Normalized(before: before, current: TouchInput(.drag, at: event.location, time: event.time))
        case .leftUp:
            defer { press = nil }
            guard case .finger(let down, let held) = press else { return Normalized(before: before, current: nil) }
            if !held, event.time - down.time >= Self.holdAfterDown {
                before.append(TouchInput(.recognized(.hold), at: event.location, time: event.time))
            }
            return Normalized(before: before, current: TouchInput(.release, at: event.location, time: event.time))
        case .rightDown, .rightUp:
            // 不在 consumes 里，管线不会交来
            return Normalized(before: before, current: nil)
        }
    }

    private mutating func move(_ event: PointerEvent, before: [TouchInput]) -> Normalized {
        var before = before
        // 按着左键时 CrossDesk 发的是拖动；这时来了不按键的移动，说明抬起丢了（监听被系统停用过）：这一按作罢
        press = nil
        guard feed == .finger else {
            slide = nil
            candidate = nil
            return Normalized(before: before, current: nil)
        }
        if let s = slide {
            if landed(event, after: s) {
                before.append(TouchInput(.release, at: s.location, time: event.time))
                slide = nil
                candidate = event
                return Normalized(before: before, current: nil)
            }
            if event.time - s.time >= Self.pauseGap {
                // 停了一下：先吞掉、内容不动，看下一个事件是不是同一点的左键按下
                paused = event
                return Normalized(before: before, current: TouchInput(.drag, at: s.location, time: event.time))
            }
            slide = event
            return Normalized(before: before, current: TouchInput(.drag, at: event.location, time: event.time))
        }
        if let c = candidate, event.time - c.time < Self.slideEnd, !landed(event, after: c) {
            let d = distance(c.location, event.location)
            // 同一点又来一个移动、没挪动：不算滑动开始（安卓滑动挪过防抖距离时会在落点再发一个，紧跟左键）
            if d <= Self.samePlace { return Normalized(before: before, current: nil) }
            if d < Self.tapWobble {
                paused = event
                return Normalized(before: before, current: nil)
            }
            var inputs = slideOn(to: event)
            let drag = inputs.removeLast()
            return Normalized(before: before + inputs, current: drag)
        }
        candidate = event
        return Normalized(before: before, current: nil)
    }

    /// 扣着的移动见分晓：紧跟着同一点的左键按下，它是点按、长按的移动，滑动在它之前就结束了（抬起交给按下那一支补）；否则接着滑
    private mutating func settlePaused(by event: PointerEvent) -> [TouchInput] {
        guard let p = paused else { return [] }
        paused = nil
        if event.kind == .leftDown, distance(p.location, event.location) <= Self.samePlace, event.time - p.time <= Self.touchMoveLead {
            return []
        }
        return slideOn(to: p)
    }

    /// 滑到这个移动：还没开始的（只有落点），在落点补按下、「已认出滑动」
    private mutating func slideOn(to event: PointerEvent) -> [TouchInput] {
        var inputs: [TouchInput] = []
        if slide == nil, let c = candidate {
            candidate = nil
            inputs = [TouchInput(.press, at: c.location, time: c.time), TouchInput(.recognized(.slide), at: c.location, time: c.time)]
        }
        slide = event
        return inputs + [TouchInput(.drag, at: event.location, time: event.time)]
    }

    /// 被左键按下打断的滑动：抬起记在此刻，翻译器算不出速度就不甩（否则惯性马上被这一按停住，这一下点按会被吞成「只是停住」）
    private mutating func interruptSlide(at time: TimeInterval) -> [TouchInput] {
        guard let s = slide else { return [] }
        slide = nil
        return [TouchInput(.release, at: s.location, time: time)]
    }

    /// 安卓滑动的左键按下：紧跟着同一点的一个移动，而这一下落下时，同一点早就有过一个移动（落点）。
    /// iOS 的点按、长按，移动和左键同一时刻到，那个移动就是落点；之前同一点一般不会有别的移动
    /// （显示虚拟鼠标时点按落在上一下滑动停住的地方，可能撞上，误认了由 escapesButton 改回来）
    private func pressesLikeAButton(_ down: PointerEvent) -> Bool {
        guard let land = landing, let l = last, l.kind == .move, l.time > land.time, down.time - l.time <= Self.touchMoveLead,
              distance(l.location, down.location) <= Self.samePlace, distance(land.location, down.location) <= Self.samePlace else { return false }
        return l.time - land.time <= Self.buttonPressLag
    }

    /// 认作安卓后又来了 iOS 绝对鼠标的单指滑（见 strayMoves）：重连窗口里换了台 iPhone，或者 iOS 的一次点按被误认
    private mutating func escapesButton(_ event: PointerEvent) -> Bool {
        guard event.kind == .move, let l = last else {
            strays = 0
            return false
        }
        let d = distance(l.location, event.location)
        if event.time - l.time >= Self.gestureGap {
            strays = d >= Self.landingJump ? 1 : 0
        } else if strays > 0, d > Self.samePlace {
            strays += 1
        }
        guard strays >= Self.strayMoves else { return false }
        strays = 0
        return true
    }

    private mutating func trackLanding(_ event: PointerEvent) {
        guard event.kind == .move else {
            landing = nil
            return
        }
        if let land = landing, distance(land.location, event.location) <= Self.samePlace { return }
        let quiet = last.map { $0.kind != .move || event.time - $0.time >= Self.gestureGap } ?? true
        landing = quiet ? event : nil
    }

    /// 一下的开头落在哪，判手机端在发手指位置还是光标位移
    private mutating func vote(_ event: PointerEvent) {
        guard event.kind == .move, press == nil, slide == nil, let l = last else { return }
        let gap = event.time - l.time
        guard gap >= Self.gestureGap, gap <= Self.voteWindow else { return }
        let d = distance(l.location, event.location)
        if d <= Self.samePlace {
            cursorRun += 1
            if cursorRun >= Self.cursorVotes { feed = .cursor }
        } else {
            cursorRun = 0
            // 安卓每一下开头也跳到落点：认出安卓后不因此改回 iOS 的整理
            if d >= Self.landingJump, feed != .button { feed = .finger }
        }
    }

    private func landed(_ event: PointerEvent, after previous: PointerEvent) -> Bool {
        event.time - previous.time >= Self.landingGap && distance(event.location, previous.location) >= Self.landingJump
    }

    private func distance(_ a: CGPoint, _ b: CGPoint) -> Double { hypot(Double(a.x - b.x), Double(a.y - b.y)) }
}
