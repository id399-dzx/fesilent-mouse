// 没人连着时少看几次（F-1118）
import Testing
@testable import PhoneScreenCore

struct TickPaceTests {
    private let quiet = TickPace(connected: false, hasScreens: false, trusted: true, wakes: true)

    @Test func 没人连着_没有屏_会被叫醒_才放慢() {
        #expect(quiet.interval(sinceWake: nil) == TickPace.idle)
        for change in [\TickPace.connected, \.hasScreens] {
            var pace = quiet
            pace[keyPath: change] = true
            #expect(pace.interval(sinceWake: nil) == TickPace.busy)
        }
        for change in [\TickPace.trusted, \.wakes] {
            var pace = quiet
            pace[keyPath: change] = false
            #expect(pace.interval(sinceWake: nil) == TickPace.busy)
        }
    }

    @Test func 刚被叫醒时照每拍看_过一阵没事再放慢() {
        #expect(quiet.interval(sinceWake: 0) == TickPace.busy)
        #expect(quiet.interval(sinceWake: TickPace.alert - 0.1) == TickPace.busy)
        #expect(quiet.interval(sinceWake: TickPace.alert) == TickPace.idle)
    }
}
