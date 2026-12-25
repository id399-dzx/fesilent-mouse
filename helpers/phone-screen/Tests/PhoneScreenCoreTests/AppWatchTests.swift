// 盯 App 的启动、退出。拿一个真的菜单栏应用来试：要看的正是系统会不会告诉我们（F-1100）
import AppKit
import Testing
@testable import PhoneScreenCore

@MainActor
struct AppWatchTests {
    @Test(.timeLimit(.minutes(1))) func 菜单栏应用启动和退出都会通知() async throws {
        let stub = try MenuBarStub()
        defer { stub.delete() }
        let calls = Counter()
        let named = Counter()
        let others = Counter()
        let watch = AppWatch([MenuBarStub.id]) { calls.count += 1 }
        // UU远程 的后台进程没有 bundle ID，只能按可执行文件名认
        let byName = AppWatch([], executables: ["MenuBarStub"]) { named.count += 1 }
        let unrelated = AppWatch(["com.fesilent.mouse.test.none"]) { others.count += 1 }

        let app = try await stub.launch()
        await expect(calls, 1, "启动")
        await expect(named, 1, "启动（按文件名）")
        #expect(AppWatch.running([], executables: ["MenuBarStub"]).map(\.processIdentifier) == [app.processIdentifier])
        #expect(app.terminate())
        await expect(calls, 2, "退出")
        await expect(named, 2, "退出（按文件名）")

        #expect(others.count == 0, "不相干的应用不该打扰")
        withExtendedLifetime((watch, byName, unrelated)) {}
    }

    /// 最多等 10 秒
    private func expect(_ calls: Counter, _ count: Int, _ what: String) async {
        for _ in 0..<200 where calls.count < count {
            try? await Task.sleep(for: .milliseconds(50))
        }
        #expect(calls.count == count, "\(what)：应该通知过 \(count) 次")
    }
}

@MainActor
private final class Counter {
    var count = 0
}

/// 什么也不做的菜单栏应用：Info.plist 里 LSUIElement 为真，和 Snug 一样
@MainActor
private final class MenuBarStub {
    static let id = "com.fesilent.mouse.test.menubar"
    private let folder = FileManager.default.temporaryDirectory.appendingPathComponent("fesilent-app-watch-\(UUID().uuidString)")
    private var app: URL { folder.appendingPathComponent("MenuBarStub.app") }
    private var launched: NSRunningApplication?

    init() throws {
        let macOS = app.appendingPathComponent("Contents/MacOS")
        try FileManager.default.createDirectory(at: macOS, withIntermediateDirectories: true)
        let built = Bundle(for: MenuBarStub.self).bundleURL.deletingLastPathComponent().appendingPathComponent("MenuBarStub")
        try FileManager.default.copyItem(at: built, to: macOS.appendingPathComponent("MenuBarStub"))
        let info: [String: Any] = ["CFBundleIdentifier": Self.id, "CFBundleExecutable": "MenuBarStub", "CFBundlePackageType": "APPL",
                                   "LSUIElement": true]
        try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0)
            .write(to: app.appendingPathComponent("Contents/Info.plist"))
    }

    func launch() async throws -> NSRunningApplication {
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.activates = false
        configuration.addsToRecentItems = false
        let running = try await NSWorkspace.shared.openApplication(at: app, configuration: configuration)
        launched = running
        return running
    }

    func delete() {
        if let launched, !launched.isTerminated { launched.forceTerminate() }
        try? FileManager.default.removeItem(at: folder)
    }
}
