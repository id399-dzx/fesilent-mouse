// CrossDesk 的身份与观测。判在场看电源断言：有人远程时 CrossDesk 持一条「共享桌面」断言，
// 有一台控制端被接纳就建，最后一台断开后的下一拍就放（1.7.8 每拍按「有没有已连接的控制端」重设，
// screen_sharing_power.cpp、session_device_manager.cpp；12-05 实测断开后 3 毫秒放）。
// 不受日志滚动、时区、删日志、改措辞影响，查一次约 0.1ms。
// 不看进程：开机自启、看门狗拉起的 CrossDesk 没有 launchDate，断言照样认得出
import SnugCore

package enum CrossDeskRemote {
    package static let bundleID = "cn.crossdesk.app"
    package static let verifiedVersion = "v1.7.8-1-20261201"
    /// 空闲时重新登记屏的最低版本：更早的只在启动时登记，「重新连接」对它没用
    package static let minimumVersion = [1, 7, 8]
    /// 被远程时注入鼠标事件的进程：主程序自己（CGEventPost，事件带 CROSSDES 记号）
    package static let injectorProcess = "CrossDesk"
    /// 有人远程时 CrossDesk 持有的电源断言名
    package static let sharingAssertion = "CrossDesk is sharing the desktop"
    /// 画面区域（1.7.8 源码，docs/remotes/crossdesk「画面区域」）：iPhone 画面延伸到底、只让开安全区的上、左、右。
    /// 竖拿只让开顶上灵动岛那一条，横拿让开左右，都约 62 点（带灵动岛的机型）。
    /// iPad 不进全屏，上让状态栏 24、下让小横条 20，横竖一样。安卓、带 Home 键的 iPad、有竖向系统栏的设备让得比这少，略有黑边
    package static let viewport = RemoteViewport(phoneLandscape: .init(horizontal: 2 * 62),
                                                 tabletPortrait: .init(vertical: 24 + 20), tabletLandscape: .init(vertical: 24 + 20),
                                                 phoneCutout: 62)
    /// 每次连接时认屏：1.7.8 起空闲时屏幕变了，2 秒后重新登记（CrossDesk 应 crossdesk#200 做的），远程中建的屏这次连接选不到。
    /// 1.7.6、1.7.7 只在启动时登记，不再单独处理（见 docs/remotes/crossdesk）
    package static let identity = RemoteIdentity(logName: "CrossDesk", displayName: "CrossDesk", bundleIDs: [bundleID],
                                                injector: InjectedEventSource(executableName: injectorProcess), viewport: viewport,
                                                normalizer: CrossDeskTouch.self, screenDiscovery: .perConnection)

    /// 这一版空闲时会不会重新登记屏（按 CFBundleShortVersionString，「v1.7.8-1-20261201」这种写法）；认不出为 nil
    package static func relistsWhenIdle(version: String) -> Bool? {
        let numbers = version.drop { !$0.isNumber }.prefix { $0.isNumber || $0 == "." }.split(separator: ".").compactMap { Int($0) }
        guard numbers.count >= minimumVersion.count else { return nil }
        return !numbers.lexicographicallyPrecedes(minimumVersion)
    }

    /// 电源断言（进程号 → 断言名）里持「共享桌面」断言的进程，按进程号排
    package static func sharingOwners(in assertions: [Int32: [String]]) -> [Int32] {
        assertions.filter { $0.value.contains(sharingAssertion) }.keys.sorted()
    }

    /// owners：持「共享桌面」断言的进程；查不了电源断言为 nil（不算在场）。
    /// unreachable：此刻在线、CrossDesk 却选不到的屏（见 CrossDeskSlots）；不知道为 nil。
    /// 只在有人连着时交出去：没人连着时下次连上会重新登记，报了反而在没人远程时提示重连
    package static func observation(sharing owners: [Int32]?, unreachable: Set<DisplayID>? = nil) -> RemoteObservation {
        let evidence = owners.map { $0.isEmpty ? "共享断言=无" : "共享断言=有（进程 \($0.map(String.init).joined(separator: "、"))）" } ?? "共享断言=查不了"
        let present = owners?.isEmpty == false
        return RemoteObservation(present: present, controllers: [], streamedDisplay: nil, evidence: evidence, unreachableDisplays: present ? unreachable : nil)
    }
}
