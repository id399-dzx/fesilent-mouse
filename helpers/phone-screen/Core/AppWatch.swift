// 盯着几个 App 的启动和退出。
// 不用系统的 didLaunch / didTerminate 通知：只在菜单栏的 App（LSUIElement，Snug 就是）启动、退出时系统都不发（TECH-REVIEW B-27）
import AppKit

@MainActor
public final class AppWatch {
    private let ids: Set<String>
    private let onChange: @MainActor () -> Void
    private var pids: Set<pid_t>
    private var observation: NSKeyValueObservation?

    /// 其中哪个启动、退出时回调
    public init(_ ids: Set<String>, onChange: @escaping @MainActor () -> Void) {
        self.ids = ids
        self.onChange = onChange
        pids = Self.pids(ids)
        // 别的 App 启动、退出也会走到这里，由 refresh 挑
        observation = NSWorkspace.shared.observe(\.runningApplications) { [weak self] _, _ in
            DispatchQueue.main.async { MainActor.assumeIsolated { self?.refresh() } }
        }
    }

    /// 此刻在运行的
    public static func running(_ ids: Set<String>) -> [NSRunningApplication] {
        NSWorkspace.shared.runningApplications.filter { !$0.isTerminated && ids.contains($0.bundleIdentifier ?? "") }
    }

    private func refresh() {
        let now = Self.pids(ids)
        guard now != pids else { return }
        pids = now
        onChange()
    }

    private static func pids(_ ids: Set<String>) -> Set<pid_t> {
        Set(running(ids).map(\.processIdentifier))
    }
}
