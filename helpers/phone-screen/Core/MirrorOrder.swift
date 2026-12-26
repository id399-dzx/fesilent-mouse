// 交给镜像帮手的话：把哪些屏镜像到哪块屏上、最多多久（帮手见 Sources/ScreenMirror.swift）
import Foundation

public struct MirrorOrder: Equatable, Sendable {
    public static let flag = "--mirror-onto"
    /// 再久就是写错了：镜像期间用户的显示器显示的是手机屏
    static let longest: TimeInterval = 10

    public let phone: UInt32
    public let seconds: TimeInterval
    public let hidden: [UInt32]

    public init(onto phone: UInt32, seconds: TimeInterval, hiding hidden: [UInt32]) {
        self.phone = phone
        self.seconds = seconds
        self.hidden = hidden
    }

    public var arguments: [String] { [Self.flag, "\(phone)", "\(seconds)"] + hidden.map(String.init) }

    /// 不是这个命令，或者写错了，返回 nil
    public init?(_ arguments: [String]) {
        guard arguments.count >= 4, arguments[0] == Self.flag, let phone = UInt32(arguments[1]), let seconds = TimeInterval(arguments[2]),
              seconds > 0, seconds <= Self.longest else { return nil }
        let hidden = arguments.dropFirst(3).compactMap(UInt32.init)
        guard hidden.count == arguments.count - 3, !hidden.contains(phone) else { return nil }
        self.init(onto: phone, seconds: seconds, hiding: hidden)
    }
}
