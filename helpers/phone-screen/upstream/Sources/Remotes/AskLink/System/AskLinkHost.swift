// 连连控在本机的直接观测：主程序的进程、被远程时的浮窗
import AppKit
import CoreGraphics
import RemoteAskLink

enum AskLinkHost {
    /// 连连控主程序的进程号；没在运行为 nil。按 bundle ID 认：MCP 桥（AskLink --mcp）同名，但不是 App，不在这份列表里
    static func pid() -> pid_t? {
        NSRunningApplication.runningApplications(withBundleIdentifier: AskLinkRemote.bundleID).first { !$0.isTerminated }?.processIdentifier
    }

    /// 被远程时的浮窗在屏：主程序在浮窗那一层有在屏的窗口。按层级认，不看标题（读别的 App 的窗口标题要录屏权限）
    static func overlayVisible() -> Bool {
        guard let pid = pid() else { return false }
        return windows(of: pid).contains { $0.layer == AskLinkRemote.overlayLayer }
    }

    /// 这个进程此刻在屏的窗口：层级、位置大小
    static func windows(of pid: pid_t) -> [(layer: Int, bounds: CGRect)] {
        let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
        return list.compactMap { info in
            guard (info[kCGWindowOwnerPID as String] as? pid_t) == pid, let layer = info[kCGWindowLayer as String] as? Int else { return nil }
            let bounds = (info[kCGWindowBounds as String] as? NSDictionary).flatMap { CGRect(dictionaryRepresentation: $0 as CFDictionary) } ?? .zero
            return (layer, bounds)
        }
    }
}
