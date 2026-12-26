// 不能和手机屏一起运行的 App：它们也会在手机连入时建屏、翻译手势，两边一起来，手机上会多出一块屏、滑一次动两次
import AppKit
import PhoneScreenCore
import SnugCore

@MainActor
enum Conflicts {
    private nonisolated static let names = ["com.zephyr4123.snug": "Snug", "com.corndog.uudisplay": "UU远程伴侣"]

    /// 此刻在运行的那个
    static var running: String? { apps.first.map(name) }

    static var pids: Set<pid_t> { Set(apps.map(\.processIdentifier)) }

    /// 请它们正常退出（它们会先把自己放过的窗口还原）
    static func quit() {
        for app in apps {
            let name = name(of: app)
            if app.terminate() { Log.info("已请 \(name) 退出") } else { Log.warn("请 \(name)（pid \(app.processIdentifier)）退出没有成功") }
        }
    }

    /// 请不走，用户点了「强制关闭」
    static func forceQuit() {
        for app in apps {
            let name = name(of: app)
            if app.forceTerminate() { Log.warn("已强制关闭 \(name)") } else { Log.error("强制关闭 \(name)（pid \(app.processIdentifier)）没有成功") }
        }
    }

    /// 其中哪个启动、退出时回调
    static func watch(_ onChange: @escaping @MainActor () -> Void) -> AppWatch {
        AppWatch(Set(names.keys), onChange: onChange)
    }

    private static func name(of app: NSRunningApplication) -> String { app.bundleIdentifier.flatMap { names[$0] } ?? "它" }

    private static var apps: [NSRunningApplication] {
        AppWatch.running(Set(names.keys)).sorted { ($0.bundleIdentifier ?? "") > ($1.bundleIdentifier ?? "") }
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
