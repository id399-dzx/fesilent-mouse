// 连连控兼容自检（snug dev remote-check asklink → Snug --check-remote asklink）：连连控一更新，把 Snug 依赖它的几处逐项核对，出一份报告。
// 这里只做判定，事实由系统部分（RemoteAskLinkSystem 的 AskLinkCheckRun）收集。推流框架、推流日志、推流屏、连接检测几项
// 走 ScreenCaptureKit 的远控共用（CaptureCheck），这里拼上主程序一项。只看日志、不碰连连控，所以要先用手机照常连一次，再回看
import Foundation
import SnugCore

package enum AskLinkCheck {
    /// 最近一次核对过（自检无问题、手机实测无误）的连连控版本，报告里拿它对照。核对完新版本后改这里
    package static let verifiedVersion = "4.4.0"
    /// 推流信号没了还剩哪一路
    static let fallback = "浮窗（有时不出）"

    /// 系统部分（AskLinkCheckRun）收集到的事实
    package struct Facts: Sendable {
        package var hours: Int
        /// 回看的起点（此刻往前 hours 小时）
        package var since: Date
        /// 连连控的版本；没装为 nil
        package var version: String?
        /// 此刻的连连控主程序；没在运行为 nil
        package var process: CaptureCheck.Process?
        /// 包里叫 AskLink 的程序（包内路径）
        package var executables: [String]
        /// 链接 ScreenCaptureKit 的程序（包内路径）
        package var captureLinkers: [String]
        /// 回看时间内的推流事件；系统日志读不出来为 nil
        package var capture: [CaptureLogRecord]?
        /// Snug 日志的原文（滚动过的旧日志在前）
        package var snugLog: [String]
        /// 此刻在线的 Snug 的屏
        package var onlineSnugDisplays: Set<DisplayID>

        package init(hours: Int, since: Date, version: String?, process: CaptureCheck.Process?, executables: [String],
                    captureLinkers: [String], capture: [CaptureLogRecord]?, snugLog: [String], onlineSnugDisplays: Set<DisplayID>) {
            self.hours = hours
            self.since = since
            self.version = version
            self.process = process
            self.executables = executables
            self.captureLinkers = captureLinkers
            self.capture = capture
            self.snugLog = snugLog
            self.onlineSnugDisplays = onlineSnugDisplays
        }
    }

    package static func evaluate(_ facts: Facts) -> [RemoteCheck.Item] {
        let remote = AskLinkRemote.identity
        guard let version = facts.version else { return [RemoteCheck.notInstalled(remote, bundleID: AskLinkRemote.bundleID)] }
        let scope = CaptureCheck.Scope(remote: remote, source: AskLinkRemote.capture, process: facts.process, capture: facts.capture,
                                       snugLog: facts.snugLog, since: facts.since, hours: facts.hours, onlineSnugDisplays: facts.onlineSnugDisplays)
        var items = [RemoteCheck.installed(remote, version: version, verified: verifiedVersion, scope: scope.window)]
        items.append(process(facts))
        let role = CaptureCheck.Role.presence(fallback: fallback)
        items.append(CaptureCheck.framework(linkers: facts.captureLinkers, remote: remote, role: role))
        items += CaptureCheck.capture(scope, role: role)
        if let item = CaptureCheck.detection(scope, overlay: "浮窗", fallback: fallback) { items.append(item) }
        return items
    }

    private static func process(_ f: Facts) -> RemoteCheck.Item {
        let name = AskLinkRemote.process
        guard !f.executables.isEmpty else {
            return RemoteCheck.Item(status: .fail, title: "主程序", detail: "包里没有叫 \(name) 的程序：推流日志、浮窗、手势都按这个进程名认，改名即全部失效")
        }
        let paths = f.executables.joined(separator: "、")
        guard f.process != nil else { return RemoteCheck.Item(status: .warn, title: "主程序", detail: "包里有 \(paths)；连连控没在运行，打开后再用手机连一次") }
        return RemoteCheck.Item(status: .ok, title: "主程序", detail: "\(name) 在运行（\(paths)），推流日志、浮窗、手势都按它认")
    }
}
