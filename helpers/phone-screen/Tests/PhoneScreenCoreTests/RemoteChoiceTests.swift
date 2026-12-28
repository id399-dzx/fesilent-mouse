// 手机会从哪家远控连进来，画面比例、提前备屏都跟着它（F-1108）。用的是上游登记的那五家，不是编的
import RemoteAskLink
import RemoteCrossDesk
import RemoteRustDesk
import RemoteToDesk
import RemoteUU
import SnugCore
import Testing
@testable import PhoneScreenCore

private let uu = UURemote.identity
private let crossDesk = CrossDeskRemote.identity
private let askLink = AskLinkRemote.identity
private let rustDesk = RustDeskRemote.identity
private let toDesk = ToDeskRemote.identity

/// 五家此刻的情况，没写到的就是没装
private func remotes(running: [RemoteIdentity] = [], closed: [RemoteIdentity] = []) -> [RemotePresence] {
    [uu, crossDesk, askLink, rustDesk, toDesk].map {
        RemotePresence(remote: $0, installed: running.contains($0) || closed.contains($0), running: running.contains($0))
    }
}

struct RemoteChoiceTests {
    @Test func 装着的都会在开推流时打日志_才不用每拍去看() {
        #expect(remotes(running: [uu], closed: [askLink, toDesk]).logCapture)
        for silent in [crossDesk, rustDesk] {
            #expect(!remotes(running: [uu], closed: [silent]).logCapture, "\(silent.logName) 没有这种日志")
        }
    }

    private func likely(_ all: [RemotePresence], connected: RemoteIdentity? = nil, last: String? = nil) -> String? {
        all.likely(connected: connected, last: last)?.remote.displayName
    }

    @Test func 正连着哪家就是哪家() {
        #expect(likely(remotes(running: [uu, toDesk]), connected: toDesk, last: "UU远程") == "ToDesk")
    }

    @Test func 开着好几家就取上次用的那家() {
        let all = remotes(running: [uu, crossDesk, rustDesk])
        #expect(likely(all, last: "RustDesk") == "RustDesk")
        #expect(likely(all) == "UU远程", "没用过就取排在前面的")
        #expect(likely(all, last: "连连控") == "UU远程", "上次用的没开着，手机连不进来")
    }

    @Test func 都没开就取装着的() {
        #expect(likely(remotes(closed: [crossDesk, toDesk])) == "CrossDesk")
        #expect(likely(remotes(closed: [crossDesk, toDesk]), last: "ToDesk") == "ToDesk")
        #expect(likely(remotes(running: [toDesk], closed: [uu]), last: "UU远程") == "ToDesk", "开着的优先")
    }

    @Test func 一家都没装就取排在最前的() {
        #expect(likely(remotes()) == "UU远程")
        #expect(likely(remotes(), last: "ToDesk") == "UU远程", "上次用的已经删了")
        #expect(likely([]) == nil)
    }

    @Test func 报给主程序时分清开着_没开_没装() {
        let host = { (all: [RemotePresence]) in all.likely(connected: nil, last: nil).map(StateMessage.Host.init) }
        #expect(host(remotes(running: [toDesk])) == .init(name: "ToDesk", state: .running))
        #expect(host(remotes(closed: [toDesk])) == .init(name: "ToDesk", state: .closed))
        #expect(host(remotes()) == .init(name: "UU远程", state: .missing))
    }

    /// CrossDesk、连连控 只在连上那一刻认屏，连上以后再建就选不到了
    @Test func 只给连上时才认屏的远控提前备屏() {
        #expect(remotes(running: [uu, crossDesk]).needScreenReady)
        #expect(remotes(running: [askLink]).needScreenReady)
        #expect(!remotes(running: [uu, rustDesk, toDesk]).needScreenReady, "它们随时认屏")
        #expect(!remotes(closed: [crossDesk, askLink]).needScreenReady, "没开着，手机连不进来")
    }
}

struct FollowTests {
    private func screen(_ stored: String? = nil) -> ScreenConfig {
        var config = PhoneScreenConfig.imported(from: nil)
        config.screens[0].fitRemote = stored
        return config.screens[0]
    }

    private func settings(_ remote: RemoteIdentity, stored: String? = nil) -> PhoneSettings {
        var config = PhoneScreenConfig.imported(from: nil)
        config.screens[0] = screen(stored)
        return PhoneSettings(config, remotes: FitRemotes(following: remote), recordingAllowed: false)
    }

    @Test(arguments: [uu, crossDesk, askLink, rustDesk, toDesk])
    func 画面按手机在用的那家算(remote: RemoteIdentity) {
        let fits = FitRemotes(following: remote)
        #expect(fits.choice(for: screen()) == .remote(remote))
        #expect(fits.choice(for: screen("没听说过的")) == .remote(remote))
    }

    @Test func 从snug带过来的那家不作数() {
        #expect(FitRemotes(following: crossDesk).choice(for: screen("UU")) == .remote(crossDesk), "换了一家，比例要跟着换")
    }

    /// 只有 UU远程 的工具栏占着地方；别家的浮在画面上，存过的「铺满整屏」用在它们身上会被刘海挡住
    @Test func 只有uu有工具栏要不要让位这一项() {
        #expect(settings(uu).toolbarRoom == true)
        #expect(settings(uu, stored: "full-screen").toolbarRoom == false)
        for remote in [crossDesk, askLink, rustDesk, toDesk] {
            #expect(settings(remote).toolbarRoom == nil, "\(remote.displayName)")
            #expect(FitRemotes(following: remote).choice(for: screen("full-screen")) == .remote(remote), "\(remote.displayName)")
        }
    }

    @Test func 换一家比例真的不一样() {
        #expect(settings(uu).resolution?.stops.first != settings(crossDesk).resolution?.stops.first)
    }
}
