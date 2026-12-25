// 走 ScreenCaptureKit 的远控共用的兼容自检条目：推流框架、推流日志、推流屏；推流参与判在场的，另有连接检测一项。
// 推流参与判在场：UU远程、连连控。只认推的屏：ToDesk
// 推流日志用正式运行的那套解析和推流表（CaptureLog、CaptureStreams）回放，查的就是发出去的逻辑；按 Scope 给的抓屏进程筛（每次连接单独起抓屏进程的不筛）。
// 各家的自检（UUCheck 等）拼上自己特有的几项（进程、控制端），事实由各家的系统部分收集
import Foundation

public enum CaptureCheck {
    /// 抓屏用的框架：推流日志里的屏描述、登记输出、开推、停止与释放都是它打的（见 CaptureLog）
    public static let frameworkName = "ScreenCaptureKit"
    /// Snug 记到的远程开始，前后这么久内日志里有推流开始，就算对上
    static let matchWindow: TimeInterval = 15

    /// 此刻的抓屏进程
    public struct Process: Equatable, Sendable {
        public var pid: pid_t
        /// 进程启动的时刻；读不到为 nil
        public var start: Date?

        public init(pid: pid_t, start: Date?) {
            self.pid = pid
            self.start = start
        }
    }

    /// 实际拿来核对的那一段：给了此刻的抓屏进程就只认它的。远控一更新就换进程，更新前的远程不能替新版本作证
    /// （正式运行回看时也只认当前进程的推流记录，见 CaptureStreams.resumed）。每次连接单独起抓屏进程的不给，按回看时间认
    public struct Scope: Sendable {
        public let remote: RemoteIdentity
        public let source: CaptureSource
        /// 此刻的进程打的推流记录；日志读不出来为 nil
        public var capture: [CaptureLogRecord]?
        /// 从核对起点之后的 Snug 日志摘出来的，屏编号并上此刻在线的 Snug 屏
        public var snug: SnugLogDigest
        /// 「最近 4 小时」或「UURemoteServer 09:30 启动以来」
        public var window: String

        /// capture：回看时间内的推流记录（没在运行时不筛进程）；onlineSnugDisplays：设为主屏的那块常驻，建屏的日志可能早在回看之前
        public init(remote: RemoteIdentity, source: CaptureSource, process: Process?, capture: [CaptureLogRecord]?,
                    snugLog: [String], since: Date, hours: Int, onlineSnugDisplays: Set<DisplayID>) {
            self.remote = remote
            self.source = source
            let restarted = process?.start.flatMap { $0 > since ? $0 : nil }
            window = restarted.map { "\(source.process) \(RemoteCheck.clock($0)) 启动以来" } ?? "最近 \(hours) 小时"
            self.capture = capture.map { records in process.map { p in records.filter { $0.processID == p.pid } } ?? records }
            snug = SnugLogDigest(lines: snugLog, since: restarted ?? since, remote: remote.logName)
            snug.snugDisplays.formUnion(onlineSnugDisplays)
        }
    }

    /// 推流信号在这家管什么：推流认不出时，报告据此讲丢了什么
    public enum Role: Sendable {
        /// 判在场的一路；fallback：推流没了还剩哪几路（「提示窗口与控制端表格」）
        case presence(fallback: String)
        /// 只认推的屏，判在场另有信号
        case streamedDisplayOnly

        var loss: String {
            switch self {
            case .presence(let fallback): "连接检测只剩\(fallback)，推的屏也认不出"
            case .streamedDisplayOnly: "认不出推的屏，资源库刷新、面板与主屏判断会出错；连接检测不靠推流，不受影响"
            }
        }
    }

    /// 抓屏进程还链不链 ScreenCaptureKit。linkers：链接它的程序（包内路径）
    public static func framework(linkers: [String], remote: RemoteIdentity, role: Role) -> RemoteCheck.Item {
        guard !linkers.isEmpty else {
            return RemoteCheck.Item(status: .fail, title: "推流框架",
                        detail: "没有程序链接 \(frameworkName)：\(remote.logName) 可能换了抓屏方式，推流日志会消失，\(role.loss)")
        }
        return RemoteCheck.Item(status: .ok, title: "推流框架", detail: "\(frameworkName)：\(linkers.joined(separator: "、"))")
    }

    /// 推流日志能不能认出推流的开始，以及推的是哪块屏
    public static func capture(_ scope: Scope, role: Role) -> [RemoteCheck.Item] {
        let remote = scope.remote, audio = scope.source.audio
        guard let records = scope.capture else {
            return [RemoteCheck.Item(status: .warn, title: "推流日志", detail: "读不出系统日志（log show 失败），推流相关各项无从核对")]
        }
        // 照正式运行的方式回放：每次推流开始时，此刻认定在推哪块屏
        var streams = CaptureStreams(audio: audio)
        var starts: [(date: Date, display: DisplayID?)] = []
        var stops = 0, sounds = 0
        for record in records {
            streams.apply(record)
            switch record.event {
            case .captureStarted: starts.append((record.date, streams.streamingDisplay(at: record.date)))
            case .captureStopped: stops += 1
            case .soundAdded: sounds += 1
            default: break
            }
        }
        let sessions = scope.snug.sessionStarts
        guard !starts.isEmpty else {
            return sessions.isEmpty
                ? [RemoteCheck.Item(status: .warn, title: "推流日志", detail: "\(scope.window)没有远程，无从核对：用手机连一次（切到 Snug 的屏）再跑")]
                : [RemoteCheck.Item(status: .fail, title: "推流日志",
                        detail: "Snug 记到 \(sessions.count) 次远程，\(remote.logName) 日志里却没有一次可认的推流开始：写法可能变了，\(role.loss)（原始日志见取证材料）")]
        }
        let matched = sessions.filter { s in starts.contains { abs($0.date.timeIntervalSince(s)) <= matchWindow } }.count
        let counts = "推流开始 \(starts.count) 次、停止 \(stops) 次"
        let log = matched < sessions.count
            ? RemoteCheck.Item(status: .warn, title: "推流日志", detail: "\(counts)；Snug 记到的 \(sessions.count) 次远程里 \(matched) 次对得上推流开始")
            : RemoteCheck.Item(status: .ok, title: "推流日志", detail: sessions.isEmpty ? counts : "\(counts)；Snug 记到的 \(sessions.count) 次远程都对得上")
        return [log, streamedDisplays(starts.compactMap(\.display), snug: scope.snug.snugDisplays, remote: remote,
                                      missingSound: audio == .separateStream && sounds == 0)]
    }

    /// missingSound：声音另走一路的远控，没认出登记声音输出的那句。认不出声音流，它挂的主屏会被当成在看的屏
    private static func streamedDisplays(_ displays: [DisplayID], snug: Set<DisplayID>, remote: RemoteIdentity, missingSound: Bool) -> RemoteCheck.Item {
        guard !displays.isEmpty else {
            return RemoteCheck.Item(status: .fail, title: "推流屏",
                        detail: "推流开始前都没有可认的屏描述：认不出 \(remote.logName) 在推哪块屏，资源库刷新、面板与主屏判断都会出错")
        }
        var seen: [DisplayID] = []
        for d in displays where !seen.contains(d) { seen.append(d) }
        let list = seen.map { "#\($0)" }.joined(separator: "、")
        guard !missingSound else {
            return RemoteCheck.Item(status: .warn, title: "推流屏",
                        detail: "推过 \(list)；没认出 \(remote.logName) 的声音流（登记声音输出的那句日志）：远程开头会把它挂的主屏当成在看的屏（\(remote.logName) 关了声音时也会这样）")
        }
        let mine = seen.filter(snug.contains)
        guard !mine.isEmpty else {
            return RemoteCheck.Item(status: .info, title: "推流屏", detail: "推过 \(list)；这段时间没推过 Snug 的屏，切屏能否认出待下次核对")
        }
        return RemoteCheck.Item(status: .ok, title: "推流屏", detail: "推过 \(list)，其中 Snug 的屏 \(mine.map { "#\($0)" }.joined(separator: "、"))：切到 Snug 的屏认得出")
    }

    /// 从信号快照读回的两路：覆盖窗口在不在屏、在不在推流（nil = 日志监听没就绪）
    public typealias Signals = (overlay: Bool, capture: Bool?)

    /// 读回信号快照里的「overlay=是/否」「capture=是/否/未知」两项。推流参与判在场的远控的信号快照都这么写这两项
    /// （UUSignals、AskLinkSignals 的 description，各有往返测试守着）；写法对不上为 nil
    public static func signals(in evidence: String) -> Signals? {
        guard let overlay = field("overlay=", in: evidence), let capture = field("capture=", in: evidence),
              ["是", "否"].contains(overlay), ["是", "否", "未知"].contains(capture) else { return nil }
        return (overlay == "是", capture == "未知" ? nil : capture == "是")
    }

    /// 「key=值」里的值，到空格为止
    private static func field(_ key: String, in text: String) -> String? {
        guard let start = text.range(of: key)?.upperBound else { return nil }
        return String(text[start...].prefix { $0 != " " })
    }

    /// Snug 连入时覆盖窗口和推流两路亮了哪几路。推流信号「未知」是 Snug 刚启动、日志监听还没回看完，不算远控的事。
    /// 远程过、日志里却一次连入都认不出，多半是 Snug 自己的日志写法改了：报出来，不悄悄略过这一项。
    /// overlay：覆盖窗口在报告里的叫法（「提示窗口」）。信号快照按 signals(in:) 读回
    public static func detection(_ scope: Scope, overlay: String, fallback: String) -> RemoteCheck.Item? {
        let snug = scope.snug, remote = scope.remote
        let all = snug.detections
        let logged = all.compactMap { signals(in: $0.evidence) }
        let sessions = snug.sessionStarts.count
        if all.isEmpty {
            guard sessions > 0 else { return nil }
            return RemoteCheck.Item(status: .warn, title: "连接检测",
                        detail: "\(sessions) 次远程，Snug 日志里却没有一次「检测到 \(remote.logName) 连入」：日志写法可能改了，无从核对")
        }
        let unreadable = all.count - logged.count
        let known = logged.filter { $0.capture != nil }
        let lit = known.filter { $0.capture == true }.count
        let shown = logged.filter(\.overlay).count
        let unknown = logged.count - known.count
        let extra = "\(overlay) \(shown) 次" + (unknown > 0 ? "；另有 \(unknown) 次连入时日志监听尚未就绪，不计" : "")
            + (unreadable > 0 ? "；\(unreadable) 次连入的信号快照读不出" : "")
        if known.isEmpty {
            guard unreadable > 0 else { return nil }
            return RemoteCheck.Item(status: .warn, title: "连接检测", detail: "\(all.count) 次连入都看不出推流信号（\(extra)）")
        }
        if lit == 0 {
            return RemoteCheck.Item(status: .fail, title: "连接检测",
                        detail: "\(known.count) 次连入推流信号一次都没亮：只靠\(fallback)，容易漏判、误判断开（\(extra)）")
        }
        if lit < known.count || unreadable > 0 {
            return RemoteCheck.Item(status: .warn, title: "连接检测", detail: "\(known.count) 次连入里推流信号亮了 \(lit) 次（\(extra)）")
        }
        return RemoteCheck.Item(status: .ok, title: "连接检测", detail: "\(known.count) 次连入推流信号都亮了（\(extra)）")
    }
}
