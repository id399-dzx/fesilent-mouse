import Foundation
import RemoteAskLink
import SnugCore
import Testing

private let streaming = CaptureSample(active: true, display: 57, listed: [1, 5, 57])
private let stopped = CaptureSample(active: false, display: nil, listed: nil)

@Suite("连连控的信号 AskLinkSignals")
struct AskLinkSignalsTests {
    @Test("在场：浮窗、推流任一路亮了就算；推流不知道、浮窗也没有不算（不出浮窗的时候靠推流）")
    func presence() {
        #expect(AskLinkSignals(overlayVisible: true, capture: stopped).isPresent)
        #expect(AskLinkSignals(overlayVisible: false, capture: streaming).isPresent)
        #expect(!AskLinkSignals(overlayVisible: false, capture: stopped).isPresent)
        #expect(!AskLinkSignals(overlayVisible: false, capture: .unknown).isPresent)
    }

    @Test("观测：推的屏照交；认不出控制端；选不到的屏是此刻顺序里排在连上时块数之外的（主屏在前，其余按编号）")
    func observation() {
        let o = AskLinkSignals(overlayVisible: false, capture: streaming).observation(online: [1, 5, 57, 58], main: 1)
        #expect(o.present && o.controllers.isEmpty && o.streamedDisplay == 57)
        #expect(o.unreachableDisplays == [58])
        #expect(AskLinkSignals(overlayVisible: false, capture: streaming).observation(online: [1, 57], main: 1).unreachableDisplays == [])
        // 设为主屏的 Snug 屏排第一：连上时列了 3 块，主屏 60 加上 1、5 就满了
        let snugMain = CaptureSample(active: true, display: 60, listed: [1, 5, 60])
        #expect(AskLinkSignals(overlayVisible: false, capture: snugMain).observation(online: [1, 5, 58, 60], main: 60).unreachableDisplays == [58])
    }

    @Test("撤掉一块列出的屏、再建一块：控制端按顺序取，新屏顶上那一项选得到（夹具 0225 的 02:28:40：列出 54、1、5，撤 54 建 55，选 Monitor2 推 55）")
    func replacedScreenIsReachable() {
        let after = CaptureSample(active: true, display: 55, listed: [54, 1, 5])
        #expect(AskLinkSignals(overlayVisible: false, capture: after).observation(online: [1, 5, 55], main: 1).unreachableDisplays == [])
        #expect(AskLinkSignals(overlayVisible: false, capture: after).observation(online: [1, 5, 55, 60], main: 1).unreachableDisplays == [60])
        // 正在推的那块一定选得到，哪怕按顺序排在块数之外
        let shown = CaptureSample(active: true, display: 60, listed: [1, 5])
        #expect(AskLinkSignals(overlayVisible: false, capture: shown).observation(online: [1, 5, 58, 60], main: 1).unreachableDisplays == [58])
    }

    @Test("选不到的屏不知道或不用报：没在连着（下次连上会重新列）、不知道连上时列了哪些、读不到在线的屏")
    func unreachableUnknown() {
        #expect(AskLinkSignals(overlayVisible: false, capture: stopped).observation(online: [1, 58], main: 1).unreachableDisplays == nil)
        let overlayOnly = AskLinkSignals(overlayVisible: true, capture: CaptureSample(active: false, display: nil, listed: nil))
        #expect(overlayOnly.observation(online: [1, 58], main: 1).unreachableDisplays == nil)
        #expect(AskLinkSignals(overlayVisible: false, capture: streaming).observation(online: nil, main: nil).unreachableDisplays == nil)
    }

    @Test("往返：信号快照写进日志再读回，浮窗和推流两路对得上", arguments: [true, false] as [Bool])
    func snapshotRoundTrip(overlay: Bool) {
        for capture in [streaming, stopped, .unknown] {
            let back = CaptureCheck.signals(in: AskLinkSignals(overlayVisible: overlay, capture: capture).description)
            #expect(back?.overlay == overlay)
            #expect(back.map { $0.capture == capture.active } == true)
        }
        #expect(AskLinkSignals(overlayVisible: true, capture: streaming).description == "overlay=是 capture=是 连上时列出=#1、#5、#57")
    }

    @Test("身份：注入事件的是主程序 AskLink；每次连接时认屏；连上先推主屏；手势直通")
    func identity() {
        let id = AskLinkRemote.identity
        #expect(id.injector.matches(executablePath: "/Applications/AskLink.app/Contents/MacOS/AskLink"))
        #expect(!id.injector.matches(executablePath: "/Applications/UURemote.app/Contents/Helpers/UURemoteServer"))
        #expect(id.screenDiscovery == .perConnection)
        #expect(id.opensOnMainScreen)
        #expect(ObjectIdentifier(id.normalizer) == ObjectIdentifier(DirectTouch.self))
        #expect(id.bundleIDs == [AskLinkRemote.bundleID])
    }
}
