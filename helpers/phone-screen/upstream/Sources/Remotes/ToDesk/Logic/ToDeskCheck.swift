// ToDesk 兼容自检（snug dev remote-check todesk → Snug --check-remote todesk）：ToDesk 一更新，把 Snug 依赖它的几处逐项核对，出一份报告。
// 这里只做判定，事实由系统部分（RemoteToDeskSystem 的 ToDeskCheckRun）收集。推流框架、推流日志、推流屏几项
// 走 ScreenCaptureKit 的远控共用（CaptureCheck），这里拼上会话进程一项。推流只认推的屏（连接检测靠会话进程），共用的「连接检测」一项不适用。
// 只看日志、不碰 ToDesk，所以要先用手机照常连一次，再回看
import Foundation
import SnugCore

package enum ToDeskCheck {
    /// 最近一次核对过（自检无问题、手机实测无误）的 ToDesk 版本，报告里拿它对照。核对完新版本后改这里
    package static let verifiedVersion = "5.5.0.0"

    /// 系统部分（ToDeskCheckRun）收集到的事实
    package struct Facts: Sendable {
        package var hours: Int
        /// 回看的起点（此刻往前 hours 小时）
        package var since: Date
        /// ToDesk 的版本；没装为 nil
        package var version: String?
        /// 包里叫 ToDesk_Session 的程序（包内路径）
        package var sessionPrograms: [String]
        /// 链接 ScreenCaptureKit 的程序（包内路径）
        package var captureLinkers: [String]
        /// 回看时间内的推流事件；系统日志读不出来为 nil
        package var capture: [CaptureLogRecord]?
        /// Snug 日志的原文（滚动过的旧日志在前）
        package var snugLog: [String]
        /// 此刻在线的 Snug 的屏
        package var onlineSnugDisplays: Set<DisplayID>

        package init(hours: Int, since: Date, version: String?, sessionPrograms: [String], captureLinkers: [String],
                    capture: [CaptureLogRecord]?, snugLog: [String], onlineSnugDisplays: Set<DisplayID>) {
            self.hours = hours
            self.since = since
            self.version = version
            self.sessionPrograms = sessionPrograms
            self.captureLinkers = captureLinkers
            self.capture = capture
            self.snugLog = snugLog
            self.onlineSnugDisplays = onlineSnugDisplays
        }
    }

    package static func evaluate(_ facts: Facts) -> [RemoteCheck.Item] {
        let remote = ToDeskRemote.identity
        guard let version = facts.version else { return [RemoteCheck.notInstalled(remote, bundleID: ToDeskRemote.bundleID)] }
        // 会话进程每次连接都换一个：回看时间内各次连接的推流记录都认，不按此刻的进程筛。
        // 核对范围因此不随 ToDesk 更新重置，更新前的远程也算在内：更新后先连一次再跑（版本一项写着上次核对的版本）
        let scope = CaptureCheck.Scope(remote: remote, source: ToDeskRemote.capture, process: nil, capture: facts.capture,
                                       snugLog: facts.snugLog, since: facts.since, hours: facts.hours, onlineSnugDisplays: facts.onlineSnugDisplays)
        var items = [RemoteCheck.installed(remote, version: version, verified: verifiedVersion, scope: scope.window)]
        items.append(sessionProcess(facts))
        items.append(CaptureCheck.framework(linkers: facts.captureLinkers, remote: remote, role: .streamedDisplayOnly))
        items += CaptureCheck.capture(scope, role: .streamedDisplayOnly)
        return items
    }

    private static func sessionProcess(_ f: Facts) -> RemoteCheck.Item {
        let name = ToDeskRemote.sessionProcess
        guard !f.sessionPrograms.isEmpty else {
            return RemoteCheck.Item(status: .fail, title: "会话进程", detail: "包里没有叫 \(name) 的程序：连接检测、推流日志、手势都按这个进程名认，改名即全部失效")
        }
        return RemoteCheck.Item(status: .ok, title: "会话进程",
                                detail: "\(f.sessionPrograms.joined(separator: "、"))：每次连接起一个，连接检测、推流日志、手势都按它认")
    }
}
