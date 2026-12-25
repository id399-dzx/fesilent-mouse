import Foundation
import RemoteToDesk
import SnugCore
import Testing

private let streaming = CaptureSample(active: true, display: 34, listed: [1, 5, 34])
private let stopped = CaptureSample(active: false, display: nil, listed: nil)

@Suite("ToDesk 的信号 ToDeskSignals")
struct ToDeskSignalsTests {
    @Test("在场只看会话进程：进入桌面才有；推流停了、不知道都不影响；文件传输不起会话进程，推流也没有，不算")
    func presence() {
        #expect(ToDeskSignals(sessionRunning: true, capture: streaming).observation.present)
        #expect(ToDeskSignals(sessionRunning: true, capture: stopped).observation.present)   // 切屏时重开推流的间隙
        #expect(ToDeskSignals(sessionRunning: true, capture: .unknown).observation.present)  // Snug 刚启动、推流还在回看
        #expect(!ToDeskSignals(sessionRunning: false, capture: stopped).observation.present) // 文件传输：只弹被控面板
        #expect(!ToDeskSignals(sessionRunning: false, capture: .unknown).observation.present)
    }

    @Test("观测：推的屏照交；认不出控制端；随时认屏，不报选不到的屏")
    func observation() {
        let o = ToDeskSignals(sessionRunning: true, capture: streaming).observation
        #expect(o.present && o.controllers.isEmpty && o.streamedDisplay == 34)
        #expect(o.unreachableDisplays == nil)
        let idle = ToDeskSignals(sessionRunning: false, capture: stopped).observation
        #expect(!idle.present && idle.streamedDisplay == nil && idle.unreachableDisplays == nil)
    }

    @Test("信号快照：会话进程、推流两路都写进连入、断开日志")
    func snapshot() {
        #expect(ToDeskSignals(sessionRunning: true, capture: streaming).description == "session=是 capture=是")
        #expect(ToDeskSignals(sessionRunning: false, capture: stopped).description == "session=否 capture=否")
        #expect(ToDeskSignals(sessionRunning: true, capture: .unknown).description == "session=是 capture=未知")
        #expect(ToDeskSignals(sessionRunning: true, capture: streaming).observation.evidence == "session=是 capture=是")
    }

    @Test("身份：注入事件的是会话进程 ToDesk_Session，不是主程序；随时认屏；连上先推主屏；手势直通；画面区域按 iPhone 实测")
    func identity() {
        let id = ToDeskRemote.identity
        #expect(id.injector.matches(executablePath: "/Applications/ToDesk.app/Contents/Helpers/ToDesk_Session.app/Contents/MacOS/ToDesk_Session"))
        #expect(!id.injector.matches(executablePath: "/Applications/ToDesk.app/Contents/MacOS/ToDesk"))
        #expect(!id.injector.matches(executablePath: "/Applications/ToDesk.app/Contents/MacOS/ToDesk_Session_Proxy"))
        #expect(id.screenDiscovery == .anytime)
        #expect(id.opensOnMainScreen)
        #expect(ObjectIdentifier(id.normalizer) == ObjectIdentifier(DirectTouch.self))
        #expect(id.bundleIDs == [ToDeskRemote.bundleID])
        #expect(id.viewport == RemoteViewport(phoneLandscape: .init(horizontal: 62), phoneCutout: 62))
    }
}
