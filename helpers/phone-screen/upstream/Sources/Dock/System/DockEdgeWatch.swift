// 盯程序坞放在哪一边：系统设置写、程序坞读的那份偏好设置（com.apple.dock 的 orientation），没有公开接口能直接问程序坞。
// 系统设置里一改，KVO 就通知（12-03 实测：别的进程改的也收得到，0.4 秒内，5 次全中；读的值也是新的，不用手动同步）。
// 要先读一次再订阅：没读过就订阅，第一次改动收不到（实测）
import Dock
import Foundation

@MainActor
final class DockEdgeWatch {
    private let observer: Observer

    /// onChange：程序坞换了一边，在主线程上调
    init(onChange: @escaping @MainActor @Sendable () -> Void) {
        observer = Observer(onChange: onChange)
    }

    var edge: DockEdge { DockEdge(preference: observer.defaults.string(forKey: Observer.key)) }
}

private final class Observer: NSObject {
    static let key = "orientation"
    // 只有传自己的 bundle id 或全局域时才是 nil，这里两样都不是
    let defaults = UserDefaults(suiteName: "com.apple.dock")!
    private let onChange: @MainActor @Sendable () -> Void

    init(onChange: @escaping @MainActor @Sendable () -> Void) {
        self.onChange = onChange
        super.init()
        _ = defaults.string(forKey: Self.key)
        defaults.addObserver(self, forKeyPath: Self.key, options: [], context: nil)
    }

    deinit { defaults.removeObserver(self, forKeyPath: Self.key) }

    override func observeValue(forKeyPath keyPath: String?, of object: Any?, change: [NSKeyValueChangeKey: Any]?,
                               context: UnsafeMutableRawPointer?) {
        let onChange = onChange
        Task { @MainActor in onChange() }
    }
}
