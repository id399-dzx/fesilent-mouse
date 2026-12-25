// 程序坞不移入 Snug 屏幕的系统部分：按 Dock.DockPlan 拦底边（DockFenceTap）、挪屏（DisplayArrangement），
// 程序坞换边时重算（DockEdgeWatch）。不存任何状态、不改系统设置：拦的随时放开，挪屏只对本次登录生效。
// App 只调 keep：屏建撤、换档、重排（含设主屏）、开关时都调，传空就是关
import CoreGraphics
import Dock
import SnugCore

@MainActor
public final class DockKeeper {
    private let arrangement: any DisplayArrangement
    private let fence = DockFenceTap()
    /// 开着时才盯程序坞换边
    private var edges: DockEdgeWatch?
    private var snug: Set<DisplayID> = []
    private var plan: DockPlan?
    /// 正在挪的那一份：挪完重算还是它，说明没挪动（被系统摆回去之类），不再来回挪，等排布再变
    private var tried: [DisplayID: CGPoint]?
    private var moving = false

    public init(arrangement: any DisplayArrangement) {
        self.arrangement = arrangement
    }

    /// 让程序坞不落到这几块 Snug 屏上（Mac 的主屏除外，见 DockPlan）；传空就是不拦
    public func keep(_ screens: [DisplayID]) {
        snug = Set(screens)
        if snug.isEmpty {
            edges = nil
        } else if edges == nil {
            edges = DockEdgeWatch { [weak self] in self?.refresh() }
        }
        refresh()
    }

    private func refresh() {
        let edge = edges?.edge ?? .bottom
        let screens = Dictionary(uniqueKeysWithValues: arrangement.origins().keys.map { ($0, CGDisplayBounds($0)) })
        let next = DockPlan(edge: edge, screens: screens, snug: snug, main: CGMainDisplayID())
        if next != plan {
            let watched = snug.subtracting([CGMainDisplayID()]).intersection(screens.keys)
            Log.info("程序坞不移入 Snug 屏幕：" + (watched.isEmpty ? "没有要拦的屏" : Self.describe(next, edge: edge)))
            plan = next
        }
        fence.set(next.fence)
        move(next.moves)
    }

    private func move(_ moves: [DisplayID: CGPoint]) {
        guard !moves.isEmpty else {
            tried = nil
            return
        }
        guard !moving, moves != tried else { return }
        tried = moves
        moving = true
        Task {
            let placed = await arrangement.place(moves)
            moving = false
            // 挪失败的 place 自己记了日志；tried 留着，排布再变才重试
            guard placed else { return }
            refresh()
            if plan?.moves == moves { Log.error("程序坞不移入 Snug 屏幕：挪了屏但排布没变，先不再挪（\(Self.describe(moves))）") }
        }
    }

    private static func describe(_ plan: DockPlan, edge: DockEdge) -> String {
        guard edge != .bottom else { return "程序坞在底部，拦 \(names(plan.fence.edges.keys)) 的底边" }
        let side = edge == .right ? "右" : "左"
        guard !plan.moves.isEmpty else { return "程序坞在\(side)侧，Snug 屏都不在主屏\(side)边，不用挪" }
        return "程序坞在\(side)侧，\(names(plan.moves.keys)) 在主屏\(side)边会接走它，挪到另一头（\(describe(plan.moves))）"
    }

    private static func describe(_ moves: [DisplayID: CGPoint]) -> String {
        moves.sorted { $0.key < $1.key }.map { "#\($0.key) → (\(Int($0.value.x)), \(Int($0.value.y)))" }.joined(separator: "、")
    }

    private static func names(_ ids: some Sequence<DisplayID>) -> String {
        ids.sorted().map { "#\($0)" }.joined(separator: "、")
    }
}
