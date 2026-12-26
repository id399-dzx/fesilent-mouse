// 远控兼容自检的报告（snug dev remote-check <名字> → Snug --check-remote <名字>）：远控一更新，把 Snug 依赖它的几处逐项核对。
// 各家自己收集事实、逐项判定（UU 见 UUCheck，CrossDesk 见 CrossDeskCheck，RustDesk 见 RustDeskCheck），条目和报告的写法在这里共用
import Foundation

public enum RemoteCheck {
    /// 远程开始前后这么久内 Snug 记到连入，就算认出来了
    static let matchWindow: TimeInterval = 15
    /// 没认出的时刻最多列这么多个
    static let listed = 5
    public enum Status: Equatable, Sendable {
        case ok, warn, fail, info

        public var symbol: String {
            switch self {
            case .ok: "✅"
            case .warn: "⚠️"
            case .fail: "❌"
            case .info: "ℹ️"
            }
        }
    }

    public struct Item: Equatable, Sendable {
        public var status: Status
        public var title: String
        public var detail: String

        public init(status: Status, title: String, detail: String) {
            self.status = status
            self.title = title
            self.detail = detail
        }
    }

    /// 第一项：没装。其余各项无从核对，各家只报这一项
    public static func notInstalled(_ remote: RemoteIdentity, bundleID: String) -> Item {
        Item(status: .fail, title: remote.displayName, detail: "没装（按 \(bundleID) 找不到），其余各项无从核对")
    }

    /// 第一项：装了什么版本、和上次核对过的比，这次核对哪一段（scope：「最近 4 小时」之类）
    public static func installed(_ remote: RemoteIdentity, version: String, verified: String, scope: String) -> Item {
        let note = version == verified ? "即上次核对的版本" : "上次核对的是 \(verified)"
        return Item(status: .ok, title: remote.displayName, detail: "版本 \(version)（\(note)）；核对范围：\(scope)")
    }

    /// 「远程记录」一项：远控日志里每次远程开始（began），Snug 前后 matchWindow 内有没有记到连入（detected）。
    /// event：远控日志里那一句的说法（「开推」「开始共享」）；withoutEvents：Snug 记到连入、远控日志里却一次都没有时怎么解释；retry：没有远程时请人做什么
    public static func sessions(began: [Date], detected: [Date], remote: RemoteIdentity, event: String, withoutEvents: String, retry: String,
                                hours: Int, in timeZone: TimeZone = .current) -> Item {
        let title = "远程记录"
        if began.isEmpty {
            return detected.isEmpty
                ? Item(status: .warn, title: title, detail: "最近 \(hours) 小时没有远程，无从核对：\(retry)再跑")
                : Item(status: .warn, title: title,
                       detail: "Snug 记到 \(detected.count) 次连入，\(remote.displayName) 日志里一次「\(event)」都没有：\(withoutEvents)")
        }
        let missed = began.filter { b in !detected.contains { abs($0.timeIntervalSince(b)) <= matchWindow } }
        let counts = "\(remote.displayName) \(event) \(began.count) 次"
        guard missed.isEmpty else {
            let times = missed.prefix(listed).map { clock($0, in: timeZone) }.joined(separator: "、") + (missed.count > listed ? " 等" : "")
            return Item(status: .warn, title: title,
                        detail: "\(counts)，Snug 认出 \(began.count - missed.count) 次；没认出的在 \(times)：Snug 当时开着的话就是连接检测出了问题（对照取证材料里的 snug.log）")
        }
        return Item(status: .ok, title: title, detail: "\(counts)，Snug 都认出了")
    }

    /// 报告里的时刻（时:分）
    public static func clock(_ date: Date, in timeZone: TimeZone = .current) -> String {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.timeZone = timeZone
        f.dateFormat = "HH:mm"
        return f.string(from: date)
    }

    /// 报告正文：标题（「<远控> 兼容自检」）、结论、逐项
    public static func report(_ items: [Item], remote: RemoteIdentity, hours: Int, at date: Date) -> String {
        let stamp = DateFormatter()
        stamp.locale = Locale(identifier: "en_US_POSIX")
        stamp.dateFormat = "MM-dd HH:mm"
        let fails = items.filter { $0.status == .fail }.count
        let warns = items.filter { $0.status == .warn }.count
        let verdict = fails > 0 ? "发现 \(fails) 项问题" : warns > 0 ? "未发现问题，\(warns) 项需留意" : "未发现兼容问题"
        return (["\(remote.displayName) 兼容自检 · \(stamp.string(from: date)) · 回看 \(hours) 小时", "结论：\(verdict)", ""]
            + items.map { "\($0.status.symbol) \($0.title)：\($0.detail)" }).joined(separator: "\n")
    }

    /// 有一项不通过：命令以 1 退出
    public static func exitCode(_ items: [Item]) -> Int32 {
        items.contains { $0.status == .fail } ? 1 : 0
    }
}
