// 辅助功能接口的薄封装：搬窗口（WindowService）、按菜单新建窗口（AppService）和远控适配器（UU 读控制端表格）共用。
// 超时：App 卡住时辅助功能的每次调用要等满超时，系统默认约 6 秒；Snug 把本进程的全局超时设成 1 秒（configureTimeout）。
// 两个私有接口（_AXUIElementGetWindow、_AXUIElementCreateWithRemoteToken）只在这个文件里用
import AppKit
import ApplicationServices
import SnugCore

public enum AX {
    static let fullScreen = "AXFullScreen"
    /// 远程令牌最多试到这个元素编号（AltTab 也是试前 1000 个）
    static let remoteScanLimit: UInt64 = 1000
    /// App 卡住时每次调用最多等这么久
    static let timeout: Float = 1
    /// 逐个试编号时每个编号最多等这么久（不存在的编号会立刻回错，等满的只有卡住的 App）
    static let probeTimeout: Float = 0.25

    public static var isTrusted: Bool { AXIsProcessTrusted() }

    /// 把本进程的全局超时设成 timeout。只对单个对象设只管那一个对象（头文件原话），
    /// 从 App 对象取回的窗口对象照样走系统默认的约 6 秒；启动时调一次
    public static func configureTimeout() {
        AXUIElementSetMessagingTimeout(AXUIElementCreateSystemWide(), timeout)
    }

    public static func application(_ pid: pid_t) -> AXUIElement { AXUIElementCreateApplication(pid) }

    public static func attribute(_ element: AXUIElement, _ name: String) -> AnyObject? {
        var value: AnyObject?
        return AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success ? value : nil
    }

    /// 一次读多个属性。返回的数组和 names 一一对应：没有值、出错的位置可能是 CFNull 或 AXValue 的错误；
    /// 整体失败返回 nil，调用方退回逐个读
    public static func attributes(_ element: AXUIElement, _ names: [String]) -> [AnyObject]? {
        var values: CFArray?
        let result = AXUIElementCopyMultipleAttributeValues(element, names as CFArray, [], &values)
        guard result == .success, let values = values as? [AnyObject] else { return nil }
        return values
    }

    public static func string(_ element: AXUIElement, _ name: String) -> String? { attribute(element, name) as? String }

    static func flag(_ element: AXUIElement, _ name: String) -> Bool { (attribute(element, name) as? Bool) == true }

    @discardableResult
    static func set(_ element: AXUIElement, _ name: String, _ value: AnyObject) -> Bool {
        AXUIElementSetAttributeValue(element, name as CFString, value) == .success
    }

    public static func children(_ element: AXUIElement) -> [AXUIElement] {
        (attribute(element, kAXChildrenAttribute) as? [AXUIElement]) ?? []
    }

    /// 标准窗口（不含面板、对话框）
    static func isStandard(_ element: AXUIElement) -> Bool { string(element, kAXSubroleAttribute) == kAXStandardWindowSubrole }

    /// 在问用户的窗口：挂着 sheet 的文档窗口（「要存储吗」），或单独弹出的对话框
    /// （同时有几个未存储的文稿时，退出先问「要先检查吗」，是个子角色为 AXDialog 的模态窗口，实测 11-14）
    static func isAsking(_ window: AXUIElement) -> Bool {
        let subrole = string(window, kAXSubroleAttribute)
        return subrole == kAXDialogSubrole || subrole == kAXSystemDialogSubrole || sheet(of: window) != nil
    }

    /// 子元素。App 一时没响应（等满超时）交回 nil，不跟没有子元素混在一起；别的错（不支持、没有值）都当没有，
    /// 不让个别 App 的窗口因此一直读不到
    static func respondingChildren(_ element: AXUIElement) -> [AXUIElement]? {
        var value: AnyObject?
        switch AXUIElementCopyAttributeValue(element, kAXChildrenAttribute as CFString, &value) {
        case .success: return (value as? [AXUIElement]) ?? []
        case .cannotComplete: return nil
        default: return []
        }
    }

    /// 挂在窗口上的 sheet：「要存储吗」，App 弹的打开、存储面板
    static func isSheet(_ element: AXUIElement) -> Bool { string(element, kAXRoleAttribute) == kAXSheetRole }

    static func sheet(of window: AXUIElement) -> AXUIElement? { children(window).first(where: isSheet) }

    /// 菜单栏里的菜单项（跳过苹果菜单），标题带「窗口」的子菜单再展开一层（终端的「Shell › New Window ›」），
    /// 交给 NewWindowMenu 挑。不全展开：大 App 的菜单有上千项
    static func menuCommands(pid: pid_t) -> [(command: MenuCommand, element: AXUIElement)] {
        guard let bar = attribute(application(pid), kAXMenuBarAttribute), CFGetTypeID(bar) == AXUIElementGetTypeID() else { return [] }
        var found: [(command: MenuCommand, element: AXUIElement)] = []
        func add(_ item: AXUIElement, parent: String?) {
            let title = string(item, kAXTitleAttribute) ?? ""
            let submenu = children(item).first
            found.append((MenuCommand(title: title, key: string(item, kAXMenuItemCmdCharAttribute),
                                      modifiers: attribute(item, kAXMenuItemCmdModifiersAttribute) as? Int ?? 0,
                                      opensSubmenu: submenu != nil, parent: parent), item))
            if parent == nil, let submenu, NewWindowMenu.worthOpening(title) {
                children(submenu).forEach { add($0, parent: title) }
            }
        }
        for menu in children(bar as! AXUIElement).dropFirst().compactMap({ children($0).first }) {
            children(menu).forEach { add($0, parent: nil) }
        }
        return found
    }

    static func press(_ element: AXUIElement) -> Bool {
        AXUIElementPerformAction(element, kAXPressAction as CFString) == .success
    }

    /// 提到最前并设成 App 的当前窗口：激活、发字号按键都要先做这一步（按键由 App 交给它的当前窗口）
    static func raise(_ element: AXUIElement) {
        AXUIElementPerformAction(element, kAXRaiseAction as CFString)
        set(element, kAXMainAttribute, kCFBooleanTrue)
    }

    /// App 所有的窗口：不管在哪块屏、哪个桌面空间，全屏、最小化的也算。
    /// 系统给的窗口列表只含当前显示着的空间（别的 App 全屏占着时，其余窗口全不在里面），
    /// 其余的由 remote 给出（远程令牌试出来的，见 remoteWindows(pid:until:)）。App 没响应时不去要
    static func allWindows(pid: pid_t, remote: () -> [AXUIElement]) -> [AXUIElement] {
        guard var windows = respondingWindows(pid: pid) else { return [] }
        var seen = Set(windows.compactMap(windowID))
        for element in remote() {
            guard let id = windowID(element), seen.insert(id).inserted else { continue }
            windows.append(element)
        }
        return windows
    }

    static func element(for window: WindowKey) -> AXUIElement? {
        guard let visible = respondingWindows(pid: window.pid) else { return nil }
        if let hit = visible.first(where: { windowID($0) == window.id }) { return hit }
        return remoteWindows(pid: window.pid, until: window.id).windows.first { windowID($0) == window.id }
    }

    /// 当前显示着的桌面空间里的窗口（系统给的窗口列表，含最小化的）；App 没响应（或不支持辅助功能）返回 nil。
    /// 这时不能再用远程令牌逐个去试：每个编号都要等一次超时，一千个编号就是好几分钟
    static func respondingWindows(pid: pid_t) -> [AXUIElement]? {
        var value: AnyObject?
        switch AXUIElementCopyAttributeValue(application(pid), kAXWindowsAttribute as CFString, &value) {
        case .success: return (value as? [AXUIElement]) ?? []
        case .noValue: return []
        default: return nil
        }
    }

    static func windowID(_ element: AXUIElement) -> UInt32? {
        var id: CGWindowID = 0
        return _AXUIElementGetWindow(element, &id) == .success && id != 0 ? id : nil
    }

    static func frame(_ element: AXUIElement) -> CGRect? {
        if let values = attributes(element, [kAXPositionAttribute, kAXSizeAttribute]), values.count >= 2 {
            return frame(values[0], values[1])
        }
        // 批量接口整体失败：退回逐个读
        guard let p = attribute(element, kAXPositionAttribute), let s = attribute(element, kAXSizeAttribute),
              let frame = frame(p, s) else { return nil }
        return frame
    }

    private static func frame(_ position: AnyObject, _ size: AnyObject) -> CGRect? {
        guard CFGetTypeID(position) == AXValueGetTypeID(), CFGetTypeID(size) == AXValueGetTypeID() else { return nil }
        var origin = CGPoint.zero, extent = CGSize.zero
        guard AXValueGetValue(position as! AXValue, .cgPoint, &origin),
              AXValueGetValue(size as! AXValue, .cgSize, &extent) else { return nil }
        return CGRect(origin: origin, size: extent)
    }

    static func setPosition(_ element: AXUIElement, _ point: CGPoint) {
        var p = point
        if let value = AXValueCreate(.cgPoint, &p) { set(element, kAXPositionAttribute, value) }
    }

    static func setSize(_ element: AXUIElement, _ size: CGSize) {
        var s = size
        if let value = AXValueCreate(.cgSize, &s) { set(element, kAXSizeAttribute, value) }
    }

    /// 用远程令牌按元素编号逐个构造辅助功能对象，找出 App 的窗口（AltTab 公开的做法，令牌 = pid + 0 + "coco" + 元素编号）。
    /// 含当前空间里的，调用方按窗口编号去重；给了 until 就找到那个窗口为止。
    /// complete 为 false：试到一半 App 卡住了，结果不全（不该拿去当缓存）
    static func remoteWindows(pid: pid_t, until wanted: UInt32? = nil) -> (windows: [AXUIElement], complete: Bool) {
        var token = Data(count: 20)
        token.replaceSubrange(0..<4, with: withUnsafeBytes(of: pid) { Data($0) })
        token.replaceSubrange(8..<12, with: withUnsafeBytes(of: Int32(0x636F_636F)) { Data($0) })
        var found: [AXUIElement] = []
        for elementID in UInt64(0)..<remoteScanLimit {
            token.replaceSubrange(12..<20, with: withUnsafeBytes(of: elementID) { Data($0) })
            guard let element = _AXUIElementCreateWithRemoteToken(token as CFData)?.takeRetainedValue() else { continue }
            AXUIElementSetMessagingTimeout(element, probeTimeout)
            var role: AnyObject?
            let result = AXUIElementCopyAttributeValue(element, kAXRoleAttribute as CFString, &role)
            // 不存在的编号回 invalidUIElement（实测）；回 cannotComplete 是 App 中途卡住了，不再往下试
            if result == .cannotComplete { return (found, false) }
            guard result == .success, role as? String == kAXWindowRole else { continue }
            // 找到了就改回全局超时：拿去挪窗口、切全屏时，App 慢一点也不至于当成没响应
            AXUIElementSetMessagingTimeout(element, 0)
            found.append(element)
            if let wanted, windowID(element) == wanted { break }
        }
        return (found, true)
    }
}

/// 辅助功能窗口对象 → 系统窗口编号（私有接口，yabai、Rectangle、AltTab 都在用）
@_silgen_name("_AXUIElementGetWindow")
private func _AXUIElementGetWindow(_ element: AXUIElement, _ id: UnsafeMutablePointer<CGWindowID>) -> AXError

/// 按令牌构造另一个进程里的辅助功能对象（私有接口，AltTab 用它找别的桌面空间里的窗口）
@_silgen_name("_AXUIElementCreateWithRemoteToken")
private func _AXUIElementCreateWithRemoteToken(_ token: CFData) -> Unmanaged<AXUIElement>?
