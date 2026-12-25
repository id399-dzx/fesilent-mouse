// 程序坞放在左右两侧时：不随指针动，由排布决定。它落在紧贴主屏那条侧边的屏上，那块屏外侧再紧贴着的接着往外（12-03 实测：
// 放右侧，紧贴主屏右边的屏接走程序坞，上下错开一部分也算；主屏上方、下方的屏再往右伸也接不走；离主屏右边隔着空的接不走）。
// 所以 Snug 屏只要不在主屏那条侧边外面，就接不走程序坞。挪法：整块在那条边外面的 Snug 屏，挪到主屏这一行的另一头。
// 隔着空当的、在别的行的也一并挪：说不准会不会经别的屏接过去，挪了也只是换到另一头，不挑
import CoreGraphics
import SnugCore

enum DockPlacement {
    static func moves(edge: DockEdge, screens: [DisplayID: CGRect], guests: Set<DisplayID>, main: DisplayID) -> [DisplayID: CGPoint] {
        guard edge != .bottom, let home = screens[main] else { return [:] }
        let right = edge == .right
        let beyond = guests.filter { id in
            screens[id].map { right ? $0.minX >= home.maxX : $0.maxX <= home.minX } ?? false
        }
        var layout = screens
        var moves: [DisplayID: CGPoint] = [:]
        // 按编号依次挪，挪好的算进排布，后挪的接在它外面
        for id in beyond.sorted() {
            guard let screen = layout.removeValue(forKey: id) else { continue }
            // 顶边对齐主屏；横向接在这一高度上所有屏的另一头外面，不和谁叠（macOS 只在叠上时才挪屏，留空当照样接受，实测）
            let row = layout.values.filter { $0.minY < home.minY + screen.height && $0.maxY > home.minY }
            let x = right ? (row.map(\.minX).min() ?? home.minX) - screen.width : row.map(\.maxX).max() ?? home.maxX
            let origin = CGPoint(x: x, y: home.minY)
            moves[id] = origin
            layout[id] = CGRect(origin: origin, size: screen.size)
        }
        return moves
    }
}
