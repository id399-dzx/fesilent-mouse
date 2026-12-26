// CrossDesk 兼容自检（snug dev remote-check crossdesk → Snug --check-remote crossdesk）：CrossDesk 一更新，把 Snug 依赖它的几处逐项核对。
// 这里只做判定，事实由系统部分（RemoteCrossDeskSystem 的 CrossDeskCheckRun）收集：CrossDesk 的安装与进程、程序里还有没有 Snug 认的那几句、
// 此刻的电源断言、一段时间内 CrossDesk 的日志和 Snug 自己的日志。只看、不碰 CrossDesk，所以要先用手机照常连一次（切到 Snug 的屏），再回看
import Foundation
import SnugCore

package enum CrossDeskCheck {
    /// 系统部分（CrossDeskCheckRun）收集到的事实
    package struct Facts: Sendable {
        package var hours: Int
        /// 回看的起点（此刻往前 hours 小时）
        package var since: Date
        /// CrossDesk 的版本；没装为 nil
        package var version: String?
        /// 运行中的 CrossDesk 进程号
        package var processes: [Int32]
        /// 包里的程序（包内路径）
        package var programs: [String]
        /// 在 CrossDesk 的程序里找得到的句子（断言名、日志里认的几句，原文）
        package var foundInProgram: Set<String>
        /// 此刻持「共享桌面」断言的进程；查不了为 nil
        package var sharingNow: [Int32]?
        /// CrossDesk 日志的原文（旧的在前）；一份都读不到为 nil
        package var log: [String]?
        /// CrossDesk 日志的时间戳是这个时区的本地时间
        package var timeZone: TimeZone
        /// Snug 日志的原文（滚动过的旧日志在前）
        package var snugLog: [String]
        /// 此刻在线的屏：全部（含实体屏），和其中 Snug 的
        package var onlineDisplays: Set<DisplayID>
        package var onlineSnugDisplays: Set<DisplayID>

        package init(hours: Int, since: Date, version: String?, processes: [Int32], programs: [String], foundInProgram: Set<String>, sharingNow: [Int32]?,
                     log: [String]?, timeZone: TimeZone, snugLog: [String], onlineDisplays: Set<DisplayID>, onlineSnugDisplays: Set<DisplayID>) {
            self.hours = hours
            self.since = since
            self.version = version
            self.processes = processes
            self.programs = programs
            self.foundInProgram = foundInProgram
            self.sharingNow = sharingNow
            self.log = log
            self.timeZone = timeZone
            self.snugLog = snugLog
            self.onlineDisplays = onlineDisplays
            self.onlineSnugDisplays = onlineSnugDisplays
        }
    }

    package static func evaluate(_ f: Facts) -> [RemoteCheck.Item] {
        guard let version = f.version else { return [RemoteCheck.notInstalled(CrossDeskRemote.identity, bundleID: CrossDeskRemote.bundleID)] }
        var items = [RemoteCheck.installed(CrossDeskRemote.identity, version: version, verified: CrossDeskRemote.verifiedVersion, scope: "最近 \(f.hours) 小时")]
        if let item = minimum(version) { items.append(item) }
        items.append(process(f))
        items.append(injector(f))
        items.append(sharing(f))
        items.append(phrases(f))
        let lines = f.log.map { $0.compactMap { CrossDeskLogLine($0[...]) } }
        items.append(sessions(lines, f))
        if let lines, let item = displays(CrossDeskLogLine.lastListing(lines), f) { items.append(item) }
        return items
    }

    /// 回看起点之后的原文（取证材料里只放这一段）；不以时间戳开头的行跟着上一行走
    package static func recent(_ lines: [String], since: Date, in timeZone: TimeZone) -> [String] {
        var keep = false
        return lines.filter { line in
            if let date = CrossDeskLogLine.date(ofLine: line[...], in: timeZone) { keep = date.timeIntervalSince(since) >= 0 }
            return keep
        }
    }

    // MARK: 逐项

    /// 1.7.8 起没人连着时重新登记屏，Snug 按每次连接时认屏对待它；更早的只在启动时登记（达标的不单列）
    private static func minimum(_ version: String) -> RemoteCheck.Item? {
        switch CrossDeskRemote.relistsWhenIdle(version: version) {
        case true?:
            return nil
        case false?:
            return RemoteCheck.Item(status: .fail, title: "认屏能力",
                                    detail: "\(version) 只在启动时登记屏：远程中新建的 Snug 屏要重启 CrossDesk 才选得到，Snug 的重连提示对它没用；请升级到 1.7.8 及以上")
        case nil:
            return RemoteCheck.Item(status: .warn, title: "认屏能力", detail: "版本号 \(version) 认不出，看不出是不是 1.7.8 及以上（1.7.8 起没人连着时重新登记屏）")
        }
    }

    private static func process(_ f: Facts) -> RemoteCheck.Item {
        guard !f.processes.isEmpty else {
            return RemoteCheck.Item(status: .warn, title: "进程", detail: "CrossDesk 没在运行：打开后再用手机连一次")
        }
        return RemoteCheck.Item(status: .ok, title: "进程", detail: "在运行（进程 \(f.processes.map(String.init).joined(separator: "、"))）")
    }

    /// 手势只接管这个进程注入的事件（和运行时用同一个匹配）：主程序改名、注入挪进辅助进程后手势全部退成原样放行，
    /// 在场检测、日志照样正常，别处看不出来
    private static func injector(_ f: Facts) -> RemoteCheck.Item {
        let source = CrossDeskRemote.identity.injector
        let found = f.programs.filter { source.matches(executablePath: $0) }
        guard !found.isEmpty else {
            return RemoteCheck.Item(status: .fail, title: "注入进程",
                                    detail: "包里没有叫 \(source.executableName) 的程序：手势只接管它发来的事件，改名后手势全部退成原样放行")
        }
        return RemoteCheck.Item(status: .ok, title: "注入进程", detail: "\(found.joined(separator: "、"))：手势按它认操作来源")
    }

    /// 判在场全靠这条断言：程序里没了它、或者查不了，连接检测就失效
    private static func sharing(_ f: Facts) -> RemoteCheck.Item {
        let name = "「\(CrossDeskRemote.sharingAssertion)」"
        guard f.foundInProgram.contains(CrossDeskRemote.sharingAssertion) else {
            return RemoteCheck.Item(status: .fail, title: "会话信号",
                                    detail: "程序里找不到电源断言\(name)：CrossDesk 改了名或不再建它，Snug 认不出远程（连接检测全部失效）")
        }
        guard let owners = f.sharingNow else {
            return RemoteCheck.Item(status: .fail, title: "会话信号", detail: "查不了电源断言（IOPMCopyAssertionsByProcess 失败），Snug 认不出远程")
        }
        let now = owners.isEmpty ? "此刻没人远程" : "此刻有人远程（进程 \(owners.map(String.init).joined(separator: "、"))）"
        return RemoteCheck.Item(status: .ok, title: "会话信号", detail: "程序里有电源断言\(name)，Snug 按它判在场；\(now)")
    }

    /// 日志里认的那几句：只用来自检和认屏，判在场不靠它们，所以缺了只需留意
    private static func phrases(_ f: Facts) -> RemoteCheck.Item {
        let missing = CrossDeskLogLine.phrases.filter { !f.foundInProgram.contains($0) }
        guard missing.isEmpty else {
            return RemoteCheck.Item(status: .warn, title: "日志写法",
                                    detail: "程序里找不到 \(missing.map { "「\($0)」" }.joined(separator: "、"))：日志改了写法，自检和认屏跟着失灵（判在场不受影响）")
        }
        return RemoteCheck.Item(status: .ok, title: "日志写法", detail: "自检和认屏要认的 \(CrossDeskLogLine.phrases.count) 句程序里都有")
    }

    /// CrossDesk 每次开始共享，Snug 有没有记到连入
    private static func sessions(_ lines: [CrossDeskLogLine]?, _ f: Facts) -> RemoteCheck.Item {
        guard let lines else {
            return RemoteCheck.Item(status: .warn, title: "远程记录", detail: "读不到 CrossDesk 的日志（~/Library/Logs/CrossDesk），远程记录与认屏无从核对")
        }
        let dated = lines.compactMap { line in line.date(in: f.timeZone).map { (date: $0, event: line.event) } }.filter { $0.date.timeIntervalSince(f.since) >= 0 }
        let began = dated.filter { $0.event == .sharingBegan }.map(\.date)
        let detected = SnugLogDigest(lines: f.snugLog, since: f.since, remote: CrossDeskRemote.identity.logName).detections.map(\.date)
        var item = RemoteCheck.sessions(began: began, detected: detected, remote: CrossDeskRemote.identity, event: "开始共享", withoutEvents: "日志写法可能改了（判在场不受影响，认屏会受影响）",
                                        retry: "用手机连一次（切到 Snug 的屏）", hours: f.hours, in: f.timeZone)
        if item.status == .ok { item.detail += releaseDelay(dated) }
        return item
    }

    /// 最后一台断开到放断言隔了多久：Snug 收尾就晚这么久
    private static func releaseDelay(_ dated: [(date: Date, event: CrossDeskLogLine.Event)]) -> String {
        var left: Date?
        var delays: [TimeInterval] = []
        for (date, event) in dated {
            switch event {
            case .lastControllerLeft: left = date
            case .sharingEnded:
                if let l = left { delays.append(date.timeIntervalSince(l)) }
                left = nil
            case .sharingBegan, .started: left = nil
            case .displayFound, .displayRemapped: break
            }
        }
        guard let longest = delays.max() else { return "" }
        return String(format: "；断开到放断言最长 %.1f 秒（Snug 收尾晚这么久）", longest)
    }

    /// CrossDesk 每次连接时认屏：此刻在线的 Snug 屏没有格子推、也落不到推着已下线屏的格上，就选不到（规则见 CrossDeskSlots）
    private static func displays(_ listing: ArraySlice<CrossDeskLogLine>, _ f: Facts) -> RemoteCheck.Item? {
        guard let start = listing.first, start.startsListing else {
            return RemoteCheck.Item(status: .info, title: "认屏", detail: "CrossDesk 最近一遍登记屏的日志已滚动掉，看不出它认到了哪几块屏")
        }
        var slots = CrossDeskSlots()
        listing.forEach { slots.take($0) }
        let when = "CrossDesk \(start.date(in: f.timeZone).map { RemoteCheck.clock($0, in: f.timeZone) } ?? String(start.stamp)) "
        guard let current = slots.displays, let unreachable = slots.unreachable(online: f.onlineDisplays) else {
            return RemoteCheck.Item(status: .warn, title: "认屏", detail: "\(when)启动后没记下登记的屏：日志写法可能改了，认不出它看没看到 Snug 的屏")
        }
        let found = listing.compactMap { if case .displayFound(let index, let display, _) = $0.event { (index, display) } else { nil } }
        let moved = current.filter { slot in found.first { $0.0 == slot.key }?.1 != slot.value }.sorted { $0.key < $1.key }
        let list = found.map { "#\($0.1)" }.joined(separator: "、") + moved.map { "，第 \($0.key) 格后来改推 #\($0.value)" }.joined()
        let snug = f.onlineSnugDisplays.sorted()
        guard !snug.isEmpty else {
            return RemoteCheck.Item(status: .info, title: "认屏", detail: "\(when)登记了 \(list)；此刻没有 Snug 的屏，待下次核对")
        }
        let unseen = snug.filter(unreachable.contains)
        guard unseen.isEmpty else {
            let missing = "\(when)登记了 \(list)，此刻在线的 Snug 屏 \(unseen.map { "#\($0)" }.joined(separator: "、")) 不在里面"
            guard f.version.flatMap(CrossDeskRemote.relistsWhenIdle) != false else {
                return RemoteCheck.Item(status: .warn, title: "认屏", detail: "\(missing)：这一版只在启动时登记，见「认屏能力」")
            }
            guard !f.processes.isEmpty else {
                return RemoteCheck.Item(status: .info, title: "认屏", detail: "\(missing)；CrossDesk 没在运行，启动时会重新登记，待下次核对")
            }
            guard let sharing = f.sharingNow else {
                return RemoteCheck.Item(status: .info, title: "认屏", detail: "\(missing)；此刻查不了有没有人连着（见「会话信号」），看不出它该不该已经登记")
            }
            // 远程中不重新登记，选不到是常态；没人连着还没登记上，说明 CrossDesk 空闲时没重新登记
            guard !sharing.isEmpty else {
                return RemoteCheck.Item(status: .warn, title: "认屏", detail: "\(missing)：没人连着时 CrossDesk 本该在屏幕变了 2 秒后重新登记，却没登记上")
            }
            return RemoteCheck.Item(status: .info, title: "认屏", detail: "\(missing)：是这次远程中建的，这次连接选不到；断开后 CrossDesk 会重新登记，重新连接即可")
        }
        let renumbered = snug.filter { !current.values.contains($0) }
        guard renumbered.isEmpty else {
            return RemoteCheck.Item(status: .ok, title: "认屏",
                                    detail: "\(when)登记了 \(list)；Snug 屏 \(renumbered.map { "#\($0)" }.joined(separator: "、")) 是重建后换的编号，按序号落在空出来的格上，选得到")
        }
        return RemoteCheck.Item(status: .ok, title: "认屏", detail: "\(when)登记了 \(list)，此刻在线的 Snug 屏都有格子推")
    }

}
