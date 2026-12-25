import CoreGraphics
import Testing
@testable import Dock
import SnugCore

@Suite("程序坞在底部：拦 Snug 屏的最下面一行 DockFence")
struct DockFenceTests {
    // 照 12-02 实测时的排布：Snug 屏 #105 在内建屏左边
    private let snug: DisplayID = 105
    private let snugBounds = CGRect(x: -1180, y: 0, width: 1180, height: 820)

    @Test("指针落在最下面一行：挪上一行（实测停在 y=819 时程序坞约 0.3 秒后搬过去，818.5 不搬）")
    func nudgesBottomRow() {
        let fence = DockFence([snug: snugBounds])
        #expect(fence.nudge(CGPoint(x: -590, y: 819)) == CGPoint(x: -590, y: 818))
        #expect(fence.nudge(CGPoint(x: -590, y: 819.75)) == CGPoint(x: -590, y: 818.75))
    }

    @Test("最下面一行整行都拦，左右两头也算；倒数第二行、屏外不动")
    func onlyTheBottomRow() {
        let fence = DockFence([snug: snugBounds])
        #expect(fence.nudge(CGPoint(x: -1180, y: 819)) == CGPoint(x: -1180, y: 818))
        #expect(fence.nudge(CGPoint(x: -0.5, y: 819)) == CGPoint(x: -0.5, y: 818))
        #expect(fence.nudge(CGPoint(x: -590, y: 818.9)) == nil)
        #expect(fence.nudge(CGPoint(x: -590, y: 820)) == nil)
        #expect(fence.nudge(CGPoint(x: 756, y: 981)) == nil)
    }

    @Test("几块屏各拦各的底边；没有屏时什么都不拦")
    func severalScreens() {
        let fence = DockFence([snug: snugBounds, 106: CGRect(x: 1512, y: 0, width: 1180, height: 820)])
        #expect(fence.nudge(CGPoint(x: -590, y: 819)) == CGPoint(x: -590, y: 818))
        #expect(fence.nudge(CGPoint(x: 2000, y: 819.5)) == CGPoint(x: 2000, y: 818.5))
        #expect(DockFence([:]).isEmpty)
    }
}
