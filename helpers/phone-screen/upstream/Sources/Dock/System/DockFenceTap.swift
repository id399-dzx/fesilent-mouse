// 拦底边的系统部分：一个 HID 层的事件监听，指针落在拦着的底边上就挪上一行（拦哪、挪到哪见 Dock.DockFence）。
// 必须在 HID 层：程序坞认指针位置在事件过了 HID 层、进会话层之前（12-02 实测：在会话层改位置，指针跟着挪了，程序坞照样搬）。
// UU远程、连连控、CrossDesk 的鼠标事件都投在 HID 层（三家的 CGEventPost 都传 kCGHIDEventTap，查过可执行文件），这一层都看得到。
// 不分来源，只看位置。跑在独立线程上：这一层的监听一慢，全机的鼠标都跟着卡，而主线程会被建屏、搬窗口卡住
import CoreGraphics
import Dock
import Foundation
import os
import SnugCore

@MainActor
final class DockFenceTap {
    private let listener = Listener()

    /// 拦这几条底边，一条都没有就停用监听。要拦却建不起监听（多半是没有辅助功能权限）时记一笔，下次调用再试
    func set(_ fence: DockFence) {
        listener.fence.withLock { $0 = fence }
        if fence.isEmpty {
            listener.pause()
        } else if !listener.resume() {
            Log.error("程序坞不移入 Snug 屏幕：建事件监听失败，底边拦不住（多半是没有辅助功能权限）")
        }
    }
}

/// 监听线程：第一次要拦时才建，之后一直留着；不用拦时停用监听（停用的监听不经手任何事件），要拦再开
private final class Listener: @unchecked Sendable {
    /// 主线程写、监听线程读
    let fence = OSAllocatedUnfairLock(initialState: DockFence([:]))
    /// 监听：install 等它在监听线程上建好才返回，之后只读
    private var tap: CFMachPort?

    /// 会让指针落脚的事件都要拦：只拦移动的话，按下、松开那一下又会把指针放回最下面一行
    private static let mask = [CGEventType.mouseMoved, .leftMouseDown, .leftMouseUp, .leftMouseDragged,
                               .rightMouseDown, .rightMouseUp, .rightMouseDragged, .otherMouseDown, .otherMouseUp, .otherMouseDragged]
        .reduce(CGEventMask(0)) { $0 | 1 << $1.rawValue }

    func resume() -> Bool {
        guard let tap = tap ?? install() else { return false }
        CGEvent.tapEnable(tap: tap, enable: true)
        return true
    }

    func pause() {
        if let tap { CGEvent.tapEnable(tap: tap, enable: false) }
    }

    /// 起监听线程，等它报告监听建没建成
    private func install() -> CFMachPort? {
        let ready = DispatchSemaphore(value: 0)
        let thread = Thread { [self] in
            tap = CGEvent.tapCreate(tap: .cghidEventTap, place: .headInsertEventTap, options: .defaultTap, eventsOfInterest: Self.mask,
                                    callback: Self.callback, userInfo: Unmanaged.passUnretained(self).toOpaque())
            if let tap { CFRunLoopAddSource(CFRunLoopGetCurrent(), CFMachPortCreateRunLoopSource(nil, tap, 0), .commonModes) }
            ready.signal()
            if tap != nil { CFRunLoopRun() }
        }
        thread.name = "com.zephyr4123.snug.dock"
        thread.qualityOfService = .userInteractive
        thread.start()
        // signal / wait 也保证监听线程对 tap 的写入在这里可见
        ready.wait()
        return tap
    }

    private static let callback: CGEventTapCallBack = { _, type, event, info in
        guard let info else { return Unmanaged.passUnretained(event) }
        return Unmanaged<Listener>.fromOpaque(info).takeUnretainedValue().handle(type, event)
    }

    private func handle(_ type: CGEventType, _ event: CGEvent) -> Unmanaged<CGEvent>? {
        let fence = fence.withLock { $0 }
        if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
            // 自己停用的不重开：那时已经没有要拦的底边
            if let tap, !fence.isEmpty {
                CGEvent.tapEnable(tap: tap, enable: true)
                Log.warn("程序坞不移入 Snug 屏幕的事件监听被系统停用（\(type == .tapDisabledByTimeout ? "回调超时" : "用户输入")），已重新开启")
            }
        } else if let point = fence.nudge(event.location) {
            event.location = point
        }
        return Unmanaged.passUnretained(event)
    }
}
