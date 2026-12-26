// 盯着几个 App 的启动和退出。
// 不用系统的 didLaunch / didTerminate 通知：只在菜单栏的 App（LSUIElement，Snug 就是）启动、退出时系统都不发（TECH-REVIEW B-27）
import AppKit

@MainActor
public final class AppWatch {
    private let ids: Set<String>
    private let executables: Set<String>
    private let onChange: @MainActor () -> Void
    private var pids: Set<pid_t>
    private var observation: NSKeyValueObservation?

    /// 其中哪个启动、退出时回调。没有 bundle ID 的后台进程按可执行文件名认
    public init(_ ids: Set<String>, executables: Set<String> = [], onChange: @escaping @MainActor () -> Void) {
        self.ids = ids
        self.executables = executables
        self.onChange = onChange
        pids = Self.pids(ids, executables)
        // 别的 App 启动、退出也会走到这里，由 refresh 挑
        observation = NSWorkspace.shared.observe(\.runningApplications) { [weak self] _, _ in
            DispatchQueue.main.async { MainActor.assumeIsolated { self?.refresh() } }
        }
    }

    /// 此刻在运行的
    public static func running(_ ids: Set<String>, executables: Set<String> = []) -> [NSRunningApplication] {
        NSWorkspace.shared.runningApplications.filter {
            !$0.isTerminated && (ids.contains($0.bundleIdentifier ?? "") || executables.contains($0.executableURL?.lastPathComponent ?? ""))
        }
    }

    private func refresh() {
        let now = Self.pids(ids, executables)
        guard now != pids else { return }
        pids = now
        onChange()
    }

    private static func pids(_ ids: Set<String>, _ executables: Set<String>) -> Set<pid_t> {
        Set(running(ids, executables: executables).map(\.processIdentifier))
    }
}
