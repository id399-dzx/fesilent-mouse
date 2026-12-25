import CoreGraphics
import Foundation
import RemoteRustDesk
import SnugCore
import Testing

private let finger = CGPoint(x: 200, y: 400)
/// 上一次的光标位置：RustDesk 的按键常落在这里
private let stale = CGPoint(x: 480, y: 120)

private func e(_ kind: PointerEvent.Kind, _ at: CGPoint, _ time: Double) -> PointerEvent { PointerEvent(kind, at: at, time: time) }

@Suite("RustDesk 手势整理")
struct RustDeskTouchTests {
    @Test("要看移动、左键三种和右键按下、抬起：按键的位置要靠之前的移动纠正，长按是右键")
    func consumes() {
        #expect(RustDeskTouch.consumes == [.move, .leftDown, .leftDrag, .leftUp, .rightDown, .rightUp])
    }

    @Test("点按：按下、抬起落在上一次移动到的地方（手指处），不用按键自带的旧位置")
    func tapAtCursor() {
        var run = RustDeskRun()
        run.feed([e(.move, finger, 0), e(.leftDown, stale, 0.001), e(.leftUp, stale, 0.002)])
        #expect(run.kinds == [.press, .release])
        #expect(run.inputs.map(\.location) == [finger, finger])
        #expect(run.problems.isEmpty)
    }

    @Test("还没见过移动（Snug 中途打开）：按键就用自带的位置")
    func pressWithoutMove() {
        var run = RustDeskRun()
        run.feed([e(.leftDown, stale, 0), e(.leftUp, stale, 0.1)])
        #expect(run.inputs.map(\.location) == [stale, stale])
    }

    @Test("单指滑：按下在落点；按下后第一次挪动（移动或拖动都算）先告诉翻译器「认出滑动」，之后只交拖动；抬起在最后的位置")
    func slide() {
        var run = RustDeskRun()
        let a = CGPoint(x: 200, y: 430), b = CGPoint(x: 200, y: 490)
        run.feed([e(.move, finger, 0), e(.leftDown, stale, 0.001), e(.move, a, 0.05), e(.leftDrag, b, 0.1), e(.leftUp, b, 0.2)])
        #expect(run.kinds == [.press, .recognized(.slide), .drag, .drag, .release])
        #expect(run.inputs.map(\.location) == [finger, a, a, b, b])
        #expect(run.problems.isEmpty)
    }

    @Test("长按：右键按下当按下（在手指处），右键抬起时「认出长按」再抬起；松手时多出的左键抬起不交翻译器")
    func longPress() {
        var run = RustDeskRun()
        run.feed([e(.move, finger, 0), e(.rightDown, stale, 0.6), e(.rightUp, stale, 0.601), e(.leftUp, finger, 1)])
        #expect(run.kinds == [.press, .recognized(.hold), .release])
        #expect(run.inputs.map(\.location) == [finger, finger, finger])
        #expect(run.ignored.map(\.kind) == [.move, .leftUp])
        #expect(run.problems.isEmpty)
    }

    @Test("没按着时的移动、拖动、抬起（双指之后多出的那个）都不交翻译器")
    func strays() {
        var run = RustDeskRun()
        run.feed([e(.move, finger, 0), e(.leftDrag, stale, 0.1), e(.leftUp, stale, 0.2), e(.rightUp, stale, 0.3)])
        #expect(run.inputs.isEmpty)
        #expect(run.ignored.map(\.kind) == [.move, .leftDrag, .leftUp, .rightUp])
    }

    @Test("上一下的抬起丢了，又来按下：上一下当滑动收掉（点按、滑动、长按都一样），这一下照常；合标准语法")
    func lostRelease() {
        let next = CGPoint(x: 300, y: 600)
        for (first, closing) in [([e(.leftDown, finger, 0.001)], [TouchInput.Kind.recognized(.slide), .release]),
                                 ([e(.leftDown, finger, 0.001), e(.move, stale, 0.05)], [.release]),
                                 ([e(.rightDown, finger, 0.6)], [.recognized(.slide), .release])] {
            var run = RustDeskRun()
            run.feed([e(.move, finger, 0)] + first)
            let before = run.inputs.count
            run.feed([e(.leftDown, next, 1), e(.leftUp, next, 1.001)])
            #expect(Array(run.kinds.dropFirst(before)) == closing + [.press, .release], "\(first.map(\.kind))")
            #expect(run.problems.isEmpty, "\(run.problems)")
        }
    }

    @Test("手机认好的点按，抬起晚到也还是点击：抬起用按下的时刻，翻译器不会判成长按")
    func lateReleaseStaysTap() {
        let phone = TouchRegion(frame: CGRect(x: 0, y: 0, width: 540, height: 950), scale: 1)
        var pipeline = TouchPipeline(normalizers: [RustDeskTouch.self])
        _ = pipeline.take(e(.move, finger, 0), from: 0, regions: [phone])
        _ = pipeline.take(e(.leftDown, stale, 0.001), from: 0, regions: [phone])
        let up = pipeline.take(e(.leftUp, stale, 0.8), from: 0, regions: [phone])
        #expect(up.actions.contains(.perform(.replayCurrent, in: phone)))
        #expect(!up.actions.contains { if case .perform(.rightClick, _) = $0 { true } else { false } })
    }

    @Test("经管线点按：交给翻译器的、补发的原事件都在手指处（TouchStep 带上纠正后的位置）")
    func pipelineCorrectsTap() {
        let phone = TouchRegion(frame: CGRect(x: 0, y: 0, width: 540, height: 950), scale: 1)
        var pipeline = TouchPipeline(normalizers: [RustDeskTouch.self])
        #expect(pipeline.take(e(.move, finger, 0), from: 0, regions: [phone]) == .pass)
        let down = pipeline.take(e(.leftDown, stale, 0.001), from: 0, regions: [phone])
        #expect(down.correctedLocation == finger)
        #expect(down.actions == [.holdOriginal])
        let up = pipeline.take(e(.leftUp, stale, 0.002), from: 0, regions: [phone])
        #expect(up.correctedLocation == finger)
        #expect(up.actions.contains(.perform(.replayCurrent, in: phone)))
    }

    // MARK: 录制回放

    @Test("iPhone 录制：18 次按下全部落在上一次移动的位置（RustDesk 自带的位置有 13 次是旧的）；10 次滑动、8 次点按，合标准语法")
    func iPhoneRecording() throws {
        let events = try RustDeskFixtures.recording("ios-touch-mode-20261201").flatMap(\.events)
        let cursor = Self.cursorAtPresses(events)
        let raw = events.filter { $0.kind == .leftDown }.map(\.location)
        #expect(cursor.count == 18)
        #expect(zip(cursor, raw).filter { $0 != $1 }.count == 13)
        var run = RustDeskRun()
        run.feed(events)
        #expect(run.problems.isEmpty, "\(run.problems.prefix(3))")
        #expect(run.inputs.filter { $0.kind == .press }.map(\.location) == cursor)
        #expect(run.kinds.filter { $0 == .recognized(.slide) }.count == 10)
    }

    @Test("模拟器录制，逐段：点按、双击落在手指处；长按、按住再拖都是右键；慢滑、快滑、轻按就拖都是滑动；双指只多一个抬起，三指只有滚轮")
    func emulatorRecording() throws {
        let segments = try RustDeskFixtures.recording("android-emulator-touch-20261203")
        let tap: [TouchInput.Kind] = [.press, .release], hold: [TouchInput.Kind] = [.press, .recognized(.hold), .release]
        let exact: [String: [TouchInput.Kind]] = ["点按A": tap, "点按B": tap, "点按C": tap, "双击": tap + tap, "长按1秒": hold, "按0.6后拖": hold,
                                                 "三指上": [], "双指上": []]
        let slides: Set = ["单指慢上", "单指快上", "按0.3后拖"]
        #expect(Set(segments.map(\.name)) == Set(exact.keys).union(slides))
        for segment in segments {
            var run = RustDeskRun()
            run.feed(segment.events)
            #expect(run.problems.isEmpty, "\(segment.name)：\(run.problems)")
            if slides.contains(segment.name) {
                #expect(run.kinds.prefix(2) == [.press, .recognized(.slide)] && run.kinds.last == .release, "\(segment.name)：\(run.kinds)")
            } else {
                #expect(run.kinds == exact[segment.name], "\(segment.name)")
            }
            #expect(run.inputs.filter { $0.kind == .press }.map(\.location) == Self.cursorAtPresses(segment.events), "\(segment.name)：按下应在手指处")
        }
    }

    /// 每次按下（左键、右键）之前最后一个移动、拖动的位置
    private static func cursorAtPresses(_ events: [PointerEvent]) -> [CGPoint] {
        var cursor: CGPoint?
        var points: [CGPoint] = []
        for event in events {
            switch event.kind {
            case .move, .leftDrag: cursor = event.location
            case .leftDown, .rightDown: if let cursor { points.append(cursor) }
            case .leftUp, .rightUp: break
            }
        }
        return points
    }
}
