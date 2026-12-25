// 此刻在推的几路，按被控端日志一行行跟（RustDeskLogLine）：有一路在推就是有人在远程桌面，只有一路时它推的就是用户在看的屏。
// 每块屏一路推流，几个控制端看同一块屏共用一路（video_service.rs）：记下哪几路在推，每路推的屏取它这次开推后打的屏号。
// 几份日志按时刻合起来跟（RustDeskLogLine.merged）：主 IPC 每个用户只有一个持有者（src/ipc.rs 的 new_listener），推流的只有它。
// 被控端进程起来时全部作废，不管之前的推流记在哪份日志：上一个进程退出、崩溃时来不及打停推；界面进程和 --server 换手（装、卸服务）时，
// 旧的那个收到关闭就直接退出（src/ipc.rs 的 Data::Close），也不打停推。
// 实测 2026-12-03：换屏是先开新的一路、再停旧的；显示器变了，在推的那路停了重开、再打一遍屏号；断开停推
import SnugCore

package struct RustDeskStreams: Equatable, Sendable {
    /// 在推的几路（屏的序号）
    package private(set) var active: Set<Int> = []
    /// 在推的每路打的屏号。停推就作废：显示器变了重开的那路，序号还是那个、屏可能已经换了
    private var displays: [Int: DisplayID] = [:]

    package init() {}

    package mutating func take(_ event: RustDeskLogLine.Event) {
        switch event {
        case .serverStarted: self = RustDeskStreams()
        case .streamStarted(let monitor): active.insert(monitor)
        case .streamStopped(let monitor):
            active.remove(monitor)
            displays[monitor] = nil
        case .streamDisplay(let monitor, let display): displays[monitor] = display
        }
    }

    /// 此刻在推的屏；不止一路、还没打屏号为 nil
    package var streamed: DisplayID? {
        guard active.count == 1, let monitor = active.first else { return nil }
        return displays[monitor]
    }
}
