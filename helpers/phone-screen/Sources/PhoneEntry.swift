// 手机连上后把画面带到手机屏（F-1101）。什么时候动手由 Core/AutoEnter.swift 定，为什么这样做见 TECH-REVIEW B-28。
// 只有真手机连进来才看得到全过程，所以每一步都记日志：镜像多久生效、UU 多久跟过来、显示器多久恢复、恢复后画面还在不在手机屏
import AppKit
import Observation
import PhoneScreenCore
import SnugCore
import SnugSystem

@MainActor
@Observable
final class PhoneEntry {
    /// 镜像以后最多等 UU 这么久。12-24 14:02 显示器掉线那次，它 0.5 秒就改传了手机屏
    static let patience: TimeInterval = 4
    /// 它改过来以后再留这么久，等它认准这块屏
    static let linger: TimeInterval = 1
    /// 只有它试过会跟着换屏
    private static let uu = "com.netease.uuremote"

    /// 正在切。主程序据此写「正在准备手机屏」
    private(set) var moving = false
    @ObservationIgnored private let controller: AppController
    @ObservationIgnored private var plan = AutoEnter()
    @ObservationIgnored private var lookingAgain = false
    private var state: AppState { controller.state }

    init(controller: AppController) { self.controller = controller }

    /// 状态一变就来看一眼要不要动手
    func look() {
        switch plan.look(sight, now: Self.now) {
        case .rest:
            break
        case .lookAgain:
            guard !lookingAgain else { return }
            lookingAgain = true
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { [weak self] in
                MainActor.assumeIsolated {
                    self?.lookingAgain = false
                    self?.look()
                }
            }
        case .skip(let reason):
            Log.info("自动进手机屏：不切，\(reason)")
        case .enter(let phone):
            enter(phone, patience: Self.patience)
        }
    }

    /// 自测：没有手机连着，把同样的过程走一遍（当然等不到 UU 跟过来）
    func rehearse() {
        guard !moving, let phone = state.desks.desks[.phone]?.display else { return }
        enter(phone, patience: 1)
    }

    private var sight: AutoEnter.Sight {
        let link: AutoEnter.Link = switch state.connection {
        case .idle: .none
        case .connected: .connected
        case .reconnecting: .reconnecting
        }
        let remote = state.remotes.first { $0.displayName == state.remoteName }
        return AutoEnter.Sight(link: link, follows: remote?.bundleIDs.contains(Self.uu) == true, controllers: state.controllers,
                               phone: state.desks.desks[.phone]?.display, streamed: state.streamedDisplay, awake: Self.awake(state.streamedDisplay))
    }

    /// 没锁屏，正在传的那块屏也醒着
    private static func awake(_ display: DisplayID?) -> Bool {
        let session = CGSessionCopyCurrentDictionary() as? [String: Any]
        return session?["CGSSessionScreenIsLocked"] as? Bool != true && display.map { CGDisplayIsAsleep($0) == 0 } != false
    }

    private func enter(_ phone: DisplayID, patience: TimeInterval) {
        moving = true
        Log.info("自动进手机屏：画面在 \(streamed)，别的屏临时镜像到 #\(phone)")
        // 排进调度的队里做：期间不加撤屏、不挪窗口；做完它把别的屏的模式、位置和被挪走的窗口放回
        let job = controller.desks.disturb("自动进手机屏") { [weak self] in await self?.lend(to: phone, patience: patience) }
        Task {
            await job.value
            let entered = state.streamedDisplay == phone
            if entered {
                Log.info("自动进手机屏：成了，都恢复以后画面还在 #\(phone)")
            } else {
                Log.warn("自动进手机屏：没成，都恢复以后画面在 \(streamed)；要在远控的屏幕列表里手动选")
            }
            plan.finished(entered: entered, now: Self.now)
            moving = false
            look()
        }
    }

    /// 镜像 → 等 UU 改传手机屏 → 恢复。最多 patience + linger 秒，另加起、收帮手的时间
    private func lend(to phone: DisplayID, patience: TimeInterval) async {
        let before = Set(Screens.standalone() ?? []).subtracting([phone])
        let hidden = (Screens.online() ?? []).filter { $0 != phone }
        guard !hidden.isEmpty else { return Log.info("自动进手机屏：没有别的屏，不用镜像") }
        let began = Self.now
        func passed() -> String { String(format: "第 %.1f 秒", Self.now - began) }

        let helper: HelperLease
        do {
            let program = Bundle.main.executableURL ?? URL(fileURLWithPath: CommandLine.arguments[0])
            helper = try HelperLease(program, MirrorOrder(onto: phone, seconds: patience + Self.linger + 1, hiding: hidden).arguments)
        } catch {
            return Log.error("自动进手机屏：帮手起不来：\(error)")
        }
        guard await helper.started(within: 3) else {
            await helper.end(patience: 1)
            return Log.warn("自动进手机屏：镜像没做成（\(passed())）")
        }
        var story = "\(passed())镜像生效"
        let deadline = Self.now + patience
        while state.streamedDisplay != phone, Self.now < deadline, wanted { await Self.pause() }
        if state.streamedDisplay == phone {
            story += "，\(passed())画面跟过来"
            try? await Task.sleep(for: .seconds(Self.linger))
        } else {
            story += "，等到\(passed())画面没跟过来"
        }
        await helper.end(patience: 1)
        let limit = Self.now + 3
        while !before.isSubset(of: Screens.standalone() ?? []), Self.now < limit { await Self.pause() }
        let back = before.isSubset(of: Screens.standalone() ?? [])
        Log.info("自动进手机屏：\(story)，\(passed())别的屏\(back ? "恢复" : "还没恢复")")
        if !back { Log.error("自动进手机屏：别的屏 3 秒没恢复；手机断开、撤掉手机屏时系统会恢复") }
    }

    /// 手机断开了、要退出了就不等
    private var wanted: Bool { !state.quitting && (state.previewing || state.connection == .connected) }

    private var streamed: String { state.streamedDisplay.map { "#\($0)" } ?? "哪块屏不知道" }

    private static var now: TimeInterval { ProcessInfo.processInfo.systemUptime }
    private static func pause() async { try? await Task.sleep(for: .milliseconds(100)) }
}
