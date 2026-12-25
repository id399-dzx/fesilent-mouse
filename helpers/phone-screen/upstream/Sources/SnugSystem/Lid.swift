// 笔记本的盖子，和合着盖时的屏：哪些是真的显示器、把 macOS 关掉的内建屏开回来（什么时候关、什么时候开见 ScreenSet.recoverBuiltin）。
// 后两件没有公开接口，用系统私有的：按名字现找，系统更新后找不到就记一条错误、照没有这个本事处理（开盖照样回来）
import CoreGraphics
import Foundation
import IOKit
import SnugCore

public enum Lid {
    /// 读电源管理根节点（IOPMrootDomain）的 AppleClamshellState，和 `ioreg -r -k AppleClamshellState` 看到的是同一个值；没有盖子的 Mac 上没有这一项
    static var closed: Bool {
        let root = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching("IOPMrootDomain"))
        guard root != IO_OBJECT_NULL else {
            Log.error("读不到电源管理根节点（IOPMrootDomain），按开着盖处理")
            return false
        }
        defer { IOObjectRelease(root) }
        let state = IORegistryEntryCreateCFProperty(root, "AppleClamshellState" as CFString, kCFAllocatorDefault, 0)?.takeRetainedValue()
        return (state as? Bool) == true
    }

    /// 接着线的显示器：系统给它记着硬件位置；虚拟屏没有，一块屏都没有时系统自己补的那块也没有（合盖实测）。读不到时当它是显示器：宁可不开内建屏，也不打扰正常的合盖模式
    static func isMonitor(_ id: DisplayID) -> Bool {
        guard let displayInfo, let info = displayInfo(id)?.takeRetainedValue() as? [String: Any] else { return true }
        return info["IODisplayLocation"] != nil
    }

    /// 帮手进程里调用：把关掉的屏开回来，只对本次登录生效
    public static func turnOn(_ id: DisplayID) -> CGError {
        guard let configureEnabled else { return .notImplemented }
        return Screens.configure(.forSession) { configureEnabled($0, id, true) }
    }

    private static let displayInfo = symbol("CoreDisplay_DisplayCreateInfoDictionary", in: "/System/Library/Frameworks/CoreDisplay.framework/CoreDisplay",
                                            as: (@convention(c) (DisplayID) -> Unmanaged<CFDictionary>?).self)
    private static let configureEnabled = symbol("SLSConfigureDisplayEnabled", in: "/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight",
                                                 as: (@convention(c) (CGDisplayConfigRef?, DisplayID, Bool) -> CGError).self)

    private static func symbol<F>(_ name: String, in library: String, as type: F.Type) -> F? {
        guard let handle = dlopen(library, RTLD_NOW), let address = dlsym(handle, name) else {
            Log.error("系统里找不到 \(name)（\(library)）：合着盖时内建屏被关掉的话，开盖才回来")
            return nil
        }
        return unsafeBitCast(address, to: type)
    }
}
