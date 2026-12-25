// 程序坞放在底部时：指针在哪块屏的最下面一行停约 0.3 秒，macOS 就把程序坞搬过去（往上 0.5 点就不搬，实测）。
// 远控的指针碰到 Snug 屏的底边，程序坞就离开了本机的屏。拦法：指针落在最下面一行时挪上一行，程序坞认不到。
// 这里只算拦哪几条底边、指针挪到哪；真去拦的在 DockSystem.DockFenceTap
import CoreGraphics
import SnugCore

public struct DockFence: Equatable, Sendable {
    /// 拦着的底边：每块要拦的屏最下面一行，1 点高（CGEvent 坐标）
    public let edges: [DisplayID: CGRect]

    /// screens：要拦的屏和它们的范围
    public init(_ screens: [DisplayID: CGRect]) {
        edges = screens.mapValues { CGRect(x: $0.minX, y: $0.maxY - 1, width: $0.width, height: 1) }
    }

    public var isEmpty: Bool { edges.isEmpty }

    /// 指针落在拦着的底边上时挪上一行；不在时返回 nil
    public func nudge(_ point: CGPoint) -> CGPoint? {
        edges.values.contains { $0.contains(point) } ? CGPoint(x: point.x, y: point.y - 1) : nil
    }
}
