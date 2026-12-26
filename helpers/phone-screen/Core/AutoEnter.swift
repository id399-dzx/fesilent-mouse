// 手机连上后自动进手机屏：什么时候动手（怎么动见 Sources/PhoneEntry.swift）。
// UU远程 每次连接都从主屏开始，只有正在传的那块屏没了，才会改传当时的主屏（TECH-REVIEW B-28）。所以手机屏建好以后，
// 把别的屏临时镜像到它上面，让它成为唯一能选的一块；画面过来了马上恢复。
import Foundation

public struct AutoEnter: Sendable {
    /// 切好以后至少连着这么久，断开再连上才再切一次
    static let steady: TimeInterval = 10
    /// 刚连上时 UU 会改主屏的分辨率，等它改完再动
    static let settle: TimeInterval = 2

    public enum Link: Sendable { case none, connected, reconnecting }

    /// 此刻的情况
    public struct Sight: Sendable {
        public var link: Link
        /// 这家远控会跟着换屏。只有 UU远程 试过
        public var follows: Bool
        /// 连进来的设备；读不到名字时为空
        public var controllers: [String]
        /// 建好了的手机屏
        public var phone: UInt32?
        /// 远控正在传的屏；不知道时为空
        public var streamed: UInt32?
        /// 没锁屏、显示器也醒着：输密码的界面只在主屏上，这时换走就没法解锁了
        public var awake: Bool

        public init(link: Link, follows: Bool, controllers: [String], phone: UInt32?, streamed: UInt32?, awake: Bool) {
            self.link = link
            self.follows = follows
            self.controllers = controllers
            self.phone = phone
            self.streamed = streamed
            self.awake = awake
        }
    }

    public enum Decision: Equatable, Sendable {
        /// 没什么要做，情况变了再来问
        case rest
        /// 刚连上，或者锁着屏：什么时候能动没人通知，过会儿再来问
        case lookAgain
        /// 动手；做完调 finished
        case enter(phone: UInt32)
        /// 这次不切，附上原因；只说一次
        case skip(String)
    }

    private enum Phase: Equatable {
        /// 这次连接还没处理
        case fresh
        case moving
        /// 画面到过手机屏，附上是什么时候
        case entered(TimeInterval)
        /// 这次远程里不再动
        case over
    }

    private var phase = Phase.fresh
    private var connectedAt: TimeInterval?

    public init() {}

    public mutating func look(_ sight: Sight, now: TimeInterval) -> Decision {
        connectedAt = sight.link == .connected ? connectedAt ?? now : nil
        guard phase != .moving else { return .rest }
        switch sight.link {
        case .none:
            phase = .fresh
            return .rest
        case .reconnecting:
            // 用了一阵才断的，UU 重新连上又从主屏开始，要再切；刚切完就断多半是切屏惹的，再切显示器会一直闪
            if case .entered(let at) = phase { phase = now - at >= Self.steady ? .fresh : .over }
            return .rest
        case .connected:
            break
        }
        // 等手机屏建好再认是谁连进来的：名字常要半秒才读得到，那时屏还没建好
        guard phase == .fresh, let phone = sight.phone else { return .rest }
        if sight.streamed == phone {
            phase = .entered(now)
            return .rest
        }
        guard sight.follows else { return skip("这家远控没试过会不会跟着换屏") }
        guard sight.controllers.isEmpty || !sight.controllers.allSatisfy(Self.isComputer) else { return skip("连进来的是电脑") }
        guard sight.streamed != nil else { return .rest }
        guard sight.awake, let connectedAt, now - connectedAt >= Self.settle else { return .lookAgain }
        phase = .moving
        return .enter(phone: phone)
    }

    /// entered：做完时画面在手机屏上
    public mutating func finished(entered: Bool, now: TimeInterval) {
        phase = entered ? .entered(now) : .over
    }

    private mutating func skip(_ reason: String) -> Decision {
        phase = .over
        return .skip(reason)
    }

    /// 只认系统默认起的电脑名。改过名的认不出，会当成手机切一次
    private static func isComputer(_ name: String) -> Bool {
        let name = name.lowercased()
        let mac = name.replacingOccurrences(of: "-", with: " ")
        return ["desktop-", "laptop-", "win-"].contains(where: name.hasPrefix)
            || ["macbook", "imac", "mac mini", "mac studio", "mac pro"].contains(where: mac.contains)
    }
}
