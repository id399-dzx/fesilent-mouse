// 手机屏开着时自动关掉 Snug（F-1107）
import Testing
@testable import PhoneScreenCore

struct EvictionTests {
    @Test func 没有冲突的就直接开始() {
        var eviction = Eviction()
        #expect(eviction.look([], now: 100) == .clear)
    }

    @Test func 先请它退出_几秒没走再请一次() {
        var eviction = Eviction()
        #expect(eviction.look([7], now: 100) == .ask)
        #expect(eviction.look([7], now: 101) == .wait, "别一直催")
        #expect(eviction.look([7], now: 100 + Eviction.interval) == .ask, "刚启动的 App 可能没听见头一次")
        #expect(eviction.look([7], now: 101 + Eviction.interval) == .wait)
        #expect(eviction.look([], now: 105) == .clear)
    }

    @Test func 等够了还在就交给用户_不再催() {
        var eviction = Eviction()
        _ = eviction.look([7], now: 100)
        #expect(eviction.look([7], now: 99.9 + Eviction.patience) != .giveUp, "上游收尾最多要 15 秒")
        #expect(eviction.look([7], now: 100 + Eviction.patience) == .giveUp)
        #expect(eviction.look([7], now: 200 + Eviction.patience) == .giveUp)
        #expect(eviction.look([], now: 300) == .clear, "用户自己关掉了")
    }

    @Test func 又打开的那份从头请起() {
        var eviction = Eviction()
        _ = eviction.look([7], now: 100)
        #expect(eviction.look([7], now: 100 + Eviction.patience) == .giveUp)
        #expect(eviction.look([8], now: 130) == .ask, "换了一份")
        #expect(eviction.look([8], now: 131) == .wait)
        _ = eviction.look([], now: 132)
        #expect(eviction.look([8], now: 133) == .ask, "走了再来")
    }
}
