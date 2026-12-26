// 组件的一生：等到没有冲突、上一份也收完尾，才开始管屏；主程序让退出、或者主程序没了，先放回窗口再退出。
// 照上游的 AppDelegate，去掉菜单栏、窗口、更新和登录项，加上和主程序的来往
import AppKit
import Observation
import PhoneScreenCore
import SnugCore

@MainActor
final class HelperDelegate: NSObject, NSApplicationDelegate {
    /// 让位给别的 App 时用这个退出码：主程序马上再启动一份等着，不算出错
    static let yieldCode: Int32 = 10
    static let busyCode: Int32 = 4
    /// 上一份组件最多收尾 15 秒（QuitFlow.userQuitTimeout），多等一倍
    static let lockTimeout: TimeInterval = 30

    /// 自测时设了它，屏建好后把「自动进手机屏」也走一遍（显示器会闪一下）
    static let rehearsalKey = "FESILENT_PHONE_REHEARSE"

    private let controller: AppController
    private let entry: PhoneEntry
    private let own: HelperState
    private let preview: Bool
    private var rehearsal: Bool
    private let quitFlow: QuitFlow
    private let lock: InstanceLock
    private let bridge = Bridge()
    private let launchedAt = Date()
    private var panels: ScreenPanels?
    private var conflictWatch: AppWatch?
    private var eviction = Eviction()
    private var evicting: Timer?
    private var termSource: (any DispatchSourceSignal)?
    private var started = false
    private var yielding = false

    init(paths: SnugPaths, preview: Bool) {
        controller = AppController(paths: paths, preview: preview)
        entry = PhoneEntry(controller: controller)
        own = HelperState(paths: paths)
        self.preview = preview
        rehearsal = preview && ProcessInfo.processInfo.environment[Self.rehearsalKey] == "1"
        quitFlow = QuitFlow(controller: controller)
        lock = InstanceLock(url: paths.dataDirectory.appendingPathComponent("lock"))
        super.init()
        controller.onQuitRequested = { [weak self] in self?.quitFlow.userQuit() }
    }

    func applicationDidFinishLaunching(_ note: Notification) {
        let version = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "开发版"
        Log.info("启动手机屏组件 \(version)，辅助功能权限：\(controller.state.accessibilityTrusted ? "已授权" : "未授权")")
        let controller = controller
        panels = ScreenPanels(state: controller.state, catalog: controller.catalog) { ScreenIntents(id: $0, app: controller) }
        handleSIGTERM()
        conflictWatch = Conflicts.watch { [weak self] in self?.conflictsChanged() }
        bridge.listen { [weak self] in self?.run($0) }
        startWhenClear()
        publish()
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        quitFlow.shouldTerminate(sender)
    }

    func applicationWillTerminate(_ notification: Notification) {
        guard yielding else { return }
        Log.flush()
        exit(Self.yieldCode)
    }

    private func run(_ command: Command) {
        switch command {
        case .quit:
            quitFlow.userQuit()
        case .forceQuitConflict:
            Conflicts.forceQuit()
        case .setZoom(let steps):
            controller.setZoomSteps(steps, for: phone?.device.kind.zoomGroup ?? .phone)
        case .setDevice(let name):
            guard let phone, let model = controller.state.devices.model(id: name) else {
                Log.warn("型号库里没有「\(name)」，型号没改")
                return
            }
            controller.setScreenDevice(phone.id, DeviceChoice(model))
        case .setResolution(let width):
            guard let phone else { return }
            controller.setScreenResolution(phone.id, PhoneSettings.stored(width: width, phone, remotes: controller.state.fitRemotes))
        case .setOption(let option, let on):
            set(option, on)
        case .openHost:
            Hosts.open()
        case .allowRecording:
            // 第一次要时系统自己弹窗、把本软件列进名单；要过了就不再弹，得把人带到那一页
            if !CGRequestScreenCaptureAccess(), let page = Self.recordingPage { NSWorkspace.shared.open(page) }
        }
    }

    private static let recordingPage = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")

    private func set(_ option: Command.Option, _ on: Bool) {
        switch option {
        case .gestures: controller.setGestures(on)
        case .screenshot: controller.setScreenshot(on)
        case .dockOff: controller.setKeepDockOff(on)
        case .toolbarRoom:
            guard let phone else { return }
            controller.setScreenFitRemote(phone.id, on ? .remote(controller.state.fitRemotes.fallback) : .fullScreen)
        }
    }

    /// 只管一块屏
    private var phone: ScreenConfig? { controller.state.config.screens.first }

    // MARK: 开始与让位

    private func startWhenClear() {
        guard !started, !controller.state.quitting else { return }
        // 自测时手机没连着，Snug 这时不建屏也不管手势，不用关它；它退出时 conflictsChanged 会再来
        guard preview || evictConflicts() else { return }
        guard lock.acquire() else {
            guard Date().timeIntervalSince(launchedAt) < Self.lockTimeout else {
                Log.error("上一份组件 \(Int(Self.lockTimeout)) 秒还没退出，放弃")
                Log.flush()
                exit(Self.busyCode)
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { [weak self] in
                MainActor.assumeIsolated { self?.startWhenClear() }
            }
            return
        }
        started = true
        controller.start()
        controller.refreshRemoteInstalls()
    }

    private func conflictsChanged() {
        guard !preview, !controller.state.quitting else { return }
        if started { _ = evictConflicts() } else { startWhenClear() }
    }

    /// 关掉不能一起运行的 App，返回此刻是不是一个都没有了。还有的话每秒来看一次，直到走了或者关不掉
    private func evictConflicts() -> Bool {
        let name = Conflicts.running
        let step = eviction.look(Conflicts.pids, now: ProcessInfo.processInfo.systemUptime)
        if let conflict = own.conflict, step == .clear { Log.info("\(conflict) 已退出") }
        own.conflict = name
        own.closing = step == .ask || step == .wait
        guard own.closing else {
            evicting?.invalidate()
            evicting = nil
            if step == .giveUp { conflictStays(name ?? "") }
            return step == .clear
        }
        if step == .ask { Conflicts.quit() }
        if evicting == nil {
            evicting = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
                MainActor.assumeIsolated { self?.conflictsChanged() }
            }
        }
        return false
    }

    /// 请不走。手机屏还没开始就等用户强制关闭；已经在管了的话，两边会各建各的屏、把一次滑动翻译成两次，
    /// 只能放回窗口退出，新的一份等它走了再开始
    private func conflictStays(_ name: String) {
        Log.error("\(name) 过了 \(Int(Eviction.patience)) 秒还没退出\(started ? "，收尾让位" : "，等用户强制关闭")")
        guard started else { return }
        yielding = true
        quitFlow.userQuit()
    }

    // MARK: 告诉主程序

    /// 状态一变就写一条；读到的每一项都会被盯着
    private func publish() {
        withObservationTracking {
            bridge.send(message)
        } onChange: { [weak self] in
            DispatchQueue.main.async { MainActor.assumeIsolated { self?.publish() } }
        }
        if rehearsal, controller.state.desks.desks[.phone]?.display != nil {
            rehearsal = false
            entry.rehearse()
        }
        entry.look()
        own.note(connected: controller.state.connection != .idle)
    }

    private var message: StateMessage {
        let state = controller.state
        let screen: StateMessage.Screen = switch state.desks.desks[.phone]?.screen ?? .off {
        case .off: .off
        case .preparing: .preparing
        case .ready: .ready
        case .failed: .failed
        }
        let phase: StateMessage.Phase = switch state.connection {
        case .idle: .waiting
        case .connected: .connected
        case .reconnecting: .reconnecting
        }
        return StateMessage(trusted: state.accessibilityTrusted, phase: phase, controllers: state.controllers, remote: state.remoteName,
                            screen: screen, entering: entry.moving, watching: state.watchedScreen != nil, conflict: own.conflict, closing: own.closing,
                            host: own.host, lastConnected: own.lastConnected.map { Int($0.timeIntervalSince1970) },
                            settings: PhoneSettings(state.config, remotes: state.fitRemotes, recordingAllowed: state.screenRecordingTrusted))
    }

    /// kill、活动监视器「退出」发的 SIGTERM：照样先收尾
    private func handleSIGTERM() {
        signal(SIGTERM, SIG_IGN)
        let source = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .main)
        source.setEventHandler { [weak self] in
            MainActor.assumeIsolated {
                Log.info("收到 SIGTERM，先收尾再退出")
                self?.quitFlow.userQuit()
            }
        }
        source.resume()
        termSource = source
    }
}
