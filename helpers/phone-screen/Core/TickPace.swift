// 多久看一次有没有人连进来（F-1118）：没人连着时隔几秒看一次就够，远控一开推流会马上叫醒，不用干等
import Foundation

public struct TickPace: Equatable, Sendable {
    /// 有事时每拍的间隔
    public static let busy: TimeInterval = 0.5
    /// 没事时隔这么久看一次：万一没被叫醒，最多晚这么久认出来
    public static let idle: TimeInterval = 5
    /// 被叫醒后这么久之内照每拍看：开推比认出控制端早几秒
    public static let alert: TimeInterval = 15

    /// 正在远程，或断开后还在等重连
    public var connected: Bool
    /// 有手机屏在（提前备好的、还没撤完的）：指针滑进去要马上拉回来
    public var hasScreens: Bool
    /// 有了辅助功能授权。没有的时候用户多半正在系统设置里开，界面要马上跟着变
    public var trusted: Bool
    /// 装着的远控开推流时都会叫醒我们，而且监听都正常
    public var wakes: Bool

    public init(connected: Bool, hasScreens: Bool, trusted: Bool, wakes: Bool) {
        self.connected = connected
        self.hasScreens = hasScreens
        self.trusted = trusted
        self.wakes = wakes
    }

    /// 下一拍隔多久
    /// - sinceWake: 距上次被叫醒多久；没被叫醒过为 nil
    public func interval(sinceWake: TimeInterval?) -> TimeInterval {
        if let sinceWake, sinceWake < Self.alert { return Self.busy }
        return !connected && !hasScreens && trusted && wakes ? Self.idle : Self.busy
    }
}
