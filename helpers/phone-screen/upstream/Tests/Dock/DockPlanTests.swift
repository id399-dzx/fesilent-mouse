import CoreGraphics
import Testing
@testable import Dock
import SnugCore

@Suite("程序坞不移入 Snug 屏幕：按程序坞在哪一边，拦底边或挪屏 DockPlan")
struct DockPlanTests {
    // 照 12-03 实测时的排布：内建屏 #1 是主屏，外接屏 #5 在它上方、比它宽，Snug 屏 #108 1180×820
    private let builtIn: DisplayID = 1
    private let monitor: DisplayID = 5
    private let snug: DisplayID = 108
    private let home = CGRect(x: 0, y: 0, width: 1512, height: 982)
    private let above = CGRect(x: -217, y: -1080, width: 1920, height: 1080)

    private func plan(_ edge: DockEdge, snugAt origin: CGPoint, main: DisplayID? = nil) -> DockPlan {
        let screens = [builtIn: home, monitor: above, snug: CGRect(origin: origin, size: CGSize(width: 1180, height: 820))]
        return DockPlan(edge: edge, screens: screens, snug: [snug], main: main ?? builtIn)
    }

    @Test("在底部：拦 Snug 屏的底边，不挪屏")
    func bottom() {
        let plan = plan(.bottom, snugAt: CGPoint(x: 1512, y: 0))
        #expect(Set(plan.fence.edges.keys) == [snug])
        #expect(plan.moves.isEmpty)
    }

    @Test("在右侧，Snug 屏紧贴主屏右边（实测程序坞落在它上面）：挪到主屏左边，顶边对齐；不拦底边")
    func rightMovesToLeft() {
        let plan = plan(.right, snugAt: CGPoint(x: 1512, y: 0))
        #expect(plan.moves == [snug: CGPoint(x: -1180, y: 0)])
        #expect(plan.fence.isEmpty)
    }

    @Test("在右侧，上下错开一部分也算紧贴（实测接走程序坞）：照样挪")
    func rightPartlyBeside() {
        #expect(plan(.right, snugAt: CGPoint(x: 1512, y: 600)).moves == [snug: CGPoint(x: -1180, y: 0)])
    }

    @Test("在左侧，Snug 屏在主屏左边（实测程序坞落在它上面）：挪到主屏右边")
    func leftMovesToRight() {
        #expect(plan(.left, snugAt: CGPoint(x: -1180, y: 0)).moves == [snug: CGPoint(x: 1512, y: 0)])
    }

    @Test("Snug 屏已在另一头、在主屏下方往右伸（实测都接不走程序坞）：不挪")
    func staysWhereSafe() {
        #expect(plan(.right, snugAt: CGPoint(x: -1180, y: 0)).moves.isEmpty)
        #expect(plan(.right, snugAt: CGPoint(x: 800, y: 982)).moves.isEmpty)
        #expect(plan(.left, snugAt: CGPoint(x: 1512, y: 0)).moves.isEmpty)
        #expect(plan(.left, snugAt: CGPoint(x: -500, y: 982)).moves.isEmpty)
    }

    @Test("在主屏右边、隔着空当或在外接屏那一行的（实测接不走）也挪：说不准会不会经别的屏接过去")
    func beyondEdgeAlwaysMoves() {
        #expect(plan(.right, snugAt: CGPoint(x: 1703, y: -1080)).moves == [snug: CGPoint(x: -1180, y: 0)])
    }

    @Test("设为主屏的、无显示器的 Mac 上当主屏的那块 Snug 屏：程序坞本该在上面，不拦不挪")
    func mainIsNotGuest() {
        let plan = plan(.right, snugAt: CGPoint(x: 1512, y: 0), main: snug)
        #expect(plan.moves.isEmpty)
        #expect(plan.fence.isEmpty)
        #expect(DockPlan(edge: .bottom, screens: [snug: home], snug: [snug], main: snug).fence.isEmpty)
    }

    @Test("无显示器的 Mac 上，另一块 Snug 屏在主屏那块的右边：挪到它左边")
    func headlessSecondScreen() {
        let screens: [DisplayID: CGRect] = [snug: home, 109: CGRect(x: 1512, y: 0, width: 1180, height: 820)]
        #expect(DockPlan(edge: .right, screens: screens, snug: [snug, 109], main: snug).moves == [109: CGPoint(x: -1180, y: 0)])
    }

    @Test("几块 Snug 屏都在右边，左边还有块外接屏：依次接在最外面，互不重叠")
    func severalGuests() {
        let left = CGRect(x: -1920, y: 0, width: 1920, height: 1080)
        let screens: [DisplayID: CGRect] = [builtIn: home, 2: left,
                                            108: CGRect(x: 1512, y: 0, width: 1180, height: 820),
                                            109: CGRect(x: 2692, y: 0, width: 700, height: 500)]
        let plan = DockPlan(edge: .right, screens: screens, snug: [108, 109], main: builtIn)
        #expect(plan.moves == [108: CGPoint(x: -3100, y: 0), 109: CGPoint(x: -3800, y: 0)])
    }

    @Test("挪完再算：不用再挪")
    func settles() {
        let first = plan(.right, snugAt: CGPoint(x: 1512, y: 0))
        let moved = first.moves[snug] ?? .zero
        #expect(plan(.right, snugAt: moved).moves.isEmpty)
    }

    @Test("程序坞的位置：没设过是底部，认不得的值也按底部")
    func edgeFromPreference() {
        #expect(DockEdge(preference: nil) == .bottom)
        #expect(DockEdge(preference: "right") == .right)
        #expect(DockEdge(preference: "left") == .left)
        #expect(DockEdge(preference: "top") == .bottom)
    }
}
