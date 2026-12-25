// 不能和手机屏一起运行的 App：它们也会在手机连入时建屏、翻译手势，两边一起来，手机上会多出一块屏、滑一次动两次
import AppKit
import SnugCore

@MainActor
enum Conflicts {
    private nonisolated static let names = ["com.zephyr4123.snug": "Snug", "com.corndog.uudisplay": "UU远程伴侣"]

    /// 此刻在运行的那个
    static var running: String? { apps.first?.bundleIdentifier.flatMap { names[$0] } }

    /// 请它们正常退出（它们会先把自己放过的窗口还原）
    static func quit() {
        for app in apps {
            let name = app.bundleIdentifier.flatMap { names[$0] } ?? "它"
            if app.terminate() { Log.info("已请 \(name) 退出") } else { Log.warn("请 \(name)（pid \(app.processIdentifier)）退出没有成功") }
        }
    }

    /// 其中哪个启动、退出时回调
    static func observe(_ onChange: @escaping @MainActor () -> Void) -> [any NSObjectProtocol] {
        let center = NSWorkspace.shared.notificationCenter
        return [NSWorkspace.didLaunchApplicationNotification, NSWorkspace.didTerminateApplicationNotification].map { name in
            center.addObserver(forName: name, object: nil, queue: .main) { note in
                let app = note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication
                guard let id = app?.bundleIdentifier, names[id] != nil else { return }
                MainActor.assumeIsolated { onChange() }
            }
        }
    }

    private static var apps: [NSRunningApplication] {
        names.keys.sorted(by: >).flatMap(NSRunningApplication.runningApplications(withBundleIdentifier:)).filter { !$0.isTerminated }
    }
}

extension Remotes {
    /// 装着的远控（界面上的名字）
    static var installed: [String] {
        all.map(\.identity).filter { remote in
            remote.bundleIDs.contains { NSWorkspace.shared.urlForApplication(withBundleIdentifier: $0) != nil }
        }.map(\.displayName)
    }
}
