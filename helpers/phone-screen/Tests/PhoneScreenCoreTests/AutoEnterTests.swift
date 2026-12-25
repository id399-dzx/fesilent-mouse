// 手机连上后什么时候把画面带到手机屏（F-1101）
import Testing
@testable import PhoneScreenCore

struct AutoEnterTests {
    static let monitor: UInt32 = 1
    static let phone: UInt32 = 62

    /// 手机用 UU 连着，手机屏建好了，画面还停在主屏
    private func ready(_ change: (inout AutoEnter.Sight) -> Void = { _ in }) -> AutoEnter.Sight {
        var sight = AutoEnter.Sight(link: .connected, follows: true, controllers: ["iPhone 17 Pro Max"], phone: Self.phone,
                                    streamed: Self.monitor, awake: true)
        change(&sight)
        return sight
    }

    /// 两秒前就连上了，屏还没建好
    private func connected() -> AutoEnter {
        var plan = AutoEnter()
        _ = plan.look(ready { $0.phone = nil }, now: -2)
        return plan
    }

    @Test func 手机屏建好而画面还在主屏就动手() {
        var plan = connected()
        #expect(plan.look(ready { $0.phone = nil }, now: 0) == .rest, "屏还没建好")
        #expect(plan.look(ready { $0.streamed = nil }, now: 1) == .rest, "还不知道在传哪块屏")
        #expect(plan.look(ready(), now: 2) == .enter(phone: Self.phone))
    }

    @Test func 刚连上先等两秒() {
        // UU 连上时会改主屏的分辨率；头一次连有建屏的时间垫着，断开后马上重新连上时手机屏还在，得自己等
        var plan = AutoEnter()
        #expect(plan.look(ready(), now: 10) == .lookAgain)
        #expect(plan.look(ready(), now: 11.9) == .lookAgain)
        #expect(plan.look(ready { $0.link = .reconnecting }, now: 11.95) == .rest)
        #expect(plan.look(ready(), now: 20) == .lookAgain, "断开过，重新算")
        #expect(plan.look(ready(), now: 22) == .enter(phone: Self.phone))
    }

    @Test func 每次连接只切一次() {
        var plan = connected()
        #expect(plan.look(ready(), now: 0) == .enter(phone: Self.phone))
        #expect(plan.look(ready(), now: 1) == .rest, "正在切")
        plan.finished(entered: true, now: 3)
        #expect(plan.look(ready { $0.streamed = Self.phone }, now: 4) == .rest)
        #expect(plan.look(ready(), now: 60) == .rest, "用户自己切回主屏，不能再拽回来")
    }

    @Test func 没切成的不反复试() {
        var plan = connected()
        _ = plan.look(ready(), now: 0)
        plan.finished(entered: false, now: 5)
        #expect(plan.look(ready(), now: 6) == .rest)
        #expect(plan.look(ready { $0.link = .reconnecting }, now: 40) == .rest)
        #expect(plan.look(ready(), now: 45) == .rest, "这次远程里不再试")
        #expect(plan.look(ready { $0.link = .none }, now: 90) == .rest)
        #expect(plan.look(ready { $0.phone = nil }, now: 98) == .rest)
        #expect(plan.look(ready(), now: 100) == .enter(phone: Self.phone), "下一次远程照常")
    }

    @Test func 已经在手机屏上就不动() {
        var plan = connected()
        #expect(plan.look(ready { $0.streamed = Self.phone }, now: 0) == .rest)
        #expect(plan.look(ready(), now: 5) == .rest, "用户自己选过，之后切去哪都听用户的")
    }

    @Test func 锁着屏先等解锁() {
        var plan = connected()
        #expect(plan.look(ready { $0.awake = false }, now: 0) == .lookAgain)
        #expect(plan.look(ready { $0.awake = false }, now: 30) == .lookAgain)
        #expect(plan.look(ready(), now: 31) == .enter(phone: Self.phone))
    }

    @Test(arguments: ["DESKTOP-AB12CD3", "laptop-9f8e7d6c", "WIN-1A2B3C4D5E6", "小王的MacBook Pro", "iMac", "Mac-mini", "Mac Studio"])
    func 电脑连进来不切(name: String) {
        var plan = connected()
        #expect(plan.look(ready { $0.controllers = [name] }, now: 0) == .skip("连进来的是电脑"))
        #expect(plan.look(ready { $0.controllers = [name] }, now: 1) == .rest, "只说一次")
    }

    @Test(arguments: [["iPhone 17 Pro Max"], ["Mac 的 iPhone"], ["HUAWEI Mate 60 Pro"], ["win 的手机"], []])
    func 手机和读不到名字的都切(names: [String]) {
        var plan = connected()
        #expect(plan.look(ready { $0.controllers = names }, now: 0) == .enter(phone: Self.phone))
    }

    @Test func 名字比手机屏先读出来就按名字() {
        // 真实时间线：连入 0.5 秒后才读到电脑的名字，手机屏 2.5 秒以后才建好
        var plan = connected()
        #expect(plan.look(ready { $0.controllers = []; $0.phone = nil }, now: 0) == .rest)
        #expect(plan.look(ready { $0.controllers = ["DESKTOP-AB12CD3"]; $0.phone = nil }, now: 0.5) == .rest)
        #expect(plan.look(ready { $0.controllers = ["DESKTOP-AB12CD3"] }, now: 2.5) == .skip("连进来的是电脑"))
    }

    @Test func 没试过的远控不切() {
        var plan = connected()
        #expect(plan.look(ready { $0.follows = false }, now: 0) == .skip("这家远控没试过会不会跟着换屏"))
        #expect(plan.look(ready { $0.follows = false }, now: 1) == .rest)
    }

    @Test func 用了一阵断开再连上要再切() {
        var plan = connected()
        _ = plan.look(ready(), now: 0)
        plan.finished(entered: true, now: 3)
        #expect(plan.look(ready { $0.link = .reconnecting }, now: 13) == .rest)
        #expect(plan.look(ready(), now: 18) == .lookAgain)
        #expect(plan.look(ready(), now: 20) == .enter(phone: Self.phone), "UU 重新连上又从主屏开始")
    }

    @Test func 刚切完就断不再切() {
        // 切屏要是会让 UU 断线重连，再切又断，显示器就会一直闪
        var plan = connected()
        _ = plan.look(ready(), now: 0)
        plan.finished(entered: true, now: 3)
        #expect(plan.look(ready { $0.link = .reconnecting }, now: 12.9) == .rest)
        #expect(plan.look(ready(), now: 15) == .rest)
    }

    @Test func 正在切时断开_收完尾才算下一次() {
        var plan = connected()
        _ = plan.look(ready(), now: 0)
        #expect(plan.look(ready { $0.link = .none }, now: 1) == .rest)
        #expect(plan.look(ready(), now: 2) == .rest, "上一次还没收完尾")
        plan.finished(entered: false, now: 5)
        #expect(plan.look(ready { $0.link = .none }, now: 5) == .rest)
        #expect(plan.look(ready { $0.phone = nil }, now: 6) == .rest)
        #expect(plan.look(ready(), now: 8) == .enter(phone: Self.phone))
    }
}
