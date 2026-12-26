// 在跑的 App 被激活、退出：订阅系统的「App 被激活」「App 退出了」通知，把是哪个 App 原样报上来，不排序（规则在 AppList.ordered）。
// 激活和 ⌘Tab 切换器同一个口径：在 Mac 上直接用、在 Snug 屏上放窗口（放窗口时会激活那个 App，见 WindowService.focus）都走这一条，
// 不另记「在 Snug 屏上用过」。退出也要报：激活记录靠它去掉退出的 App，不拿刷新读到的在跑列表去比（那份读得早，比不上刚激活的）
import AppKit

@MainActor
public final class AppActivityWatch {
    private let center = NSWorkspace.shared.notificationCenter
    private var tokens: [any NSObjectProtocol] = []

    /// onActivate：激活了哪个 App（pid）；onTerminate：哪个 App 退出了。都在主线程上调
    public init(onActivate: @escaping @MainActor (Int32) -> Void, onTerminate: @escaping @MainActor (Int32) -> Void) {
        tokens = [observe(NSWorkspace.didActivateApplicationNotification, onActivate),
                  observe(NSWorkspace.didTerminateApplicationNotification, onTerminate)]
    }

    private func observe(_ name: Notification.Name, _ handler: @escaping @MainActor (Int32) -> Void) -> any NSObjectProtocol {
        center.addObserver(forName: name, object: nil, queue: .main) { note in
            guard let app = note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication else { return }
            let pid = app.processIdentifier
            MainActor.assumeIsolated { handler(pid) }
        }
    }

    isolated deinit {
        for token in tokens { center.removeObserver(token) }
    }
}
