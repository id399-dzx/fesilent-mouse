// 程序坞不移入 Snug 屏幕（#77、#79）：程序坞只在 Mac 自己的屏上，不落到 Snug 的屏上。
// 程序坞换屏有两条路，各拦一条（12-02、12-03 实测，见 docs/architecture/how-it-works.md「程序坞不移入」）：
// - 放在底部：指针在哪块屏的最下面一行停约 0.3 秒，就搬到哪块 → 拦 Snug 屏的最下面一行（DockFence）
// - 放在左右两侧：不随指针动，落在紧贴主屏那条侧边、一路接出去的屏上 → 把那一侧的 Snug 屏挪到主屏另一头（DockPlacement）
// Mac 的主屏不拦：设为主屏的那块、无显示器的 Mac 上那块，程序坞本该在上面
import CoreGraphics
import SnugCore

/// 程序坞放在屏幕的哪一边（系统设置「桌面与程序坞」）
public enum DockEdge: String, Sendable {
    case bottom, left, right

    /// com.apple.dock 里 orientation 的值：没设过就是底部
    public init(preference: String?) {
        self = preference.flatMap(Self.init(rawValue:)) ?? .bottom
    }
}

/// 此刻怎么拦：拦哪几条底边、把哪几块 Snug 屏挪到哪
public struct DockPlan: Equatable, Sendable {
    public let fence: DockFence
    /// 要挪的 Snug 屏和新原点（CGEvent 坐标）
    public let moves: [DisplayID: CGPoint]

    /// screens：每块在线屏的范围（CGEvent 坐标，含 Mac 自己的屏）；snug：Snug 的屏，传空就是不拦
    public init(edge: DockEdge, screens: [DisplayID: CGRect], snug: Set<DisplayID>, main: DisplayID) {
        let guests = screens.filter { snug.contains($0.key) && $0.key != main }
        fence = DockFence(edge == .bottom ? guests : [:])
        moves = DockPlacement.moves(edge: edge, screens: screens, guests: Set(guests.keys), main: main)
    }
}
