// UU远程 兼容自检（snug dev remote-check uu → Snug --check-remote uu）：UU 一更新，把 Snug 依赖它的几处逐项核对，出一份报告。
// 这里只做判定，事实由系统部分（RemoteUUSystem 的 UUCheckRun）收集：UU 的安装与进程、抓屏框架还链不链、
// 一段时间内 UU 的推流日志和 Snug 自己的日志。推流框架、推流日志、推流屏、连接检测几项走 ScreenCaptureKit 的远控共用（CaptureCheck），
// 这里拼上 UU 特有的后台进程和控制端。只看日志、不碰 UU，所以要先用手机照常连一次，再回看
import Foundation
import SnugCore

package enum UUCheck {
    /// 最近一次核对过（自检无问题、手机实测无误）的 UU远程 版本，报告里拿它对照。核对完新版本后改这里
    package static let verifiedVersion = "4.48.1"
    /// 推流信号没了还剩哪几路
    static let fallback = "提示窗口与控制端表格"

    /// 系统部分（UUCheckRun）收集到的事实
    package struct Facts: Sendable {
        package var hours: Int
        /// 回看的起点（此刻往前 hours 小时）
        package var since: Date
        /// UU远程 的版本；没装为 nil
        package var version: String?
        package var appRunning: Bool
        /// 此刻的 UURemoteServer 进程；没在运行为 nil
        package var server: CaptureCheck.Process?
        /// 包里叫 UURemoteServer 的程序（包内路径）
        package var serverExecutables: [String]
        /// 链接 ScreenCaptureKit 的程序（包内路径）
        package var captureLinkers: [String]
        /// 回看时间内 UURemoteServer 的推流事件；系统日志读不出来为 nil
        package var capture: [CaptureLogRecord]?
        /// Snug 日志的原文（滚动过的旧日志在前）
        package var snugLog: [String]
        /// 此刻在线的 Snug 的屏：设为主屏的那块常驻，建屏的日志可能早在回看之前
        package var onlineSnugDisplays: Set<DisplayID>
        /// 此刻 UU 被控页的控制端表格；没读（没有辅助功能权限、UU 没在运行）为 nil
        package var controllersNow: ControllerTable?

        package init(hours: Int, since: Date, version: String?, appRunning: Bool, server: CaptureCheck.Process?, serverExecutables: [String],
                    captureLinkers: [String], capture: [CaptureLogRecord]?, snugLog: [String], onlineSnugDisplays: Set<DisplayID>,
                    controllersNow: ControllerTable?) {
            self.hours = hours
            self.since = since
            self.version = version
            self.appRunning = appRunning
            self.server = server
            self.serverExecutables = serverExecutables
            self.captureLinkers = captureLinkers
            self.capture = capture
            self.snugLog = snugLog
            self.onlineSnugDisplays = onlineSnugDisplays
            self.controllersNow = controllersNow
        }
    }

    package static func evaluate(_ facts: Facts) -> [RemoteCheck.Item] {
        guard let version = facts.version else { return [RemoteCheck.notInstalled(UURemote.identity, bundleID: UURemote.bundleID)] }
        let remote = UURemote.identity
        let scope = CaptureCheck.Scope(remote: remote, source: UURemote.capture, process: facts.server, capture: facts.capture,
                                       snugLog: facts.snugLog, since: facts.since, hours: facts.hours, onlineSnugDisplays: facts.onlineSnugDisplays)
        var items = [RemoteCheck.installed(remote, version: version, verified: verifiedVersion, scope: scope.window)]
        items.append(process(facts))
        let role = CaptureCheck.Role.presence(fallback: fallback)
        items.append(CaptureCheck.framework(linkers: facts.captureLinkers, remote: remote, role: role))
        items += CaptureCheck.capture(scope, role: role)
        if let item = CaptureCheck.detection(scope, overlay: "提示窗口", fallback: fallback) {
            items.append(item)
        }
        if let item = controllers(scope.snug, now: facts.controllersNow) { items.append(item) }
        return items
    }

    // MARK: 逐项

    private static func process(_ f: Facts) -> RemoteCheck.Item {
        let name = UURemote.serverProcess
        guard !f.serverExecutables.isEmpty else {
            return RemoteCheck.Item(status: .fail, title: "后台进程", detail: "包里没有叫 \(name) 的程序：连接检测、推流日志、手势都按这个进程名认，改名即全部失效")
        }
        let paths = f.serverExecutables.joined(separator: "、")
        guard f.appRunning else { return RemoteCheck.Item(status: .warn, title: "后台进程", detail: "包里有 \(paths)；UU远程 没在运行，打开后再用手机连一次") }
        guard f.server != nil else { return RemoteCheck.Item(status: .warn, title: "后台进程", detail: "包里有 \(paths)，但没在运行：远程时由它推流、注入操作") }
        return RemoteCheck.Item(status: .ok, title: "后台进程", detail: "\(name) 在运行（\(paths)），手势按它认操作来源")
    }

    /// 控制端名字：这段时间认出过哪些，加上此刻读到的表格
    private static func controllers(_ snug: SnugLogDigest, now table: ControllerTable?) -> RemoteCheck.Item? {
        let now: String = switch table {
        case .shown(let names): "此刻：\(names.joined(separator: "、"))"
        case .unrecognized: "此刻界面上没有控制端（不在远程，或 UU 停在别的页面）"
        case .unreadable: "此刻读不到 UU 的界面"
        case nil: "此刻没读界面（没有辅助功能权限，或 UU 没在运行）"
        }
        let sessions = snug.sessionStarts.count
        if !snug.controllers.isEmpty {
            return RemoteCheck.Item(status: .ok, title: "控制端", detail: "认出 \(snug.controllers.joined(separator: "、"))；\(now)")
        }
        if case .shown = table { return RemoteCheck.Item(status: .ok, title: "控制端", detail: now) }
        guard sessions > 0 else { return nil }
        return RemoteCheck.Item(status: .warn, title: "控制端",
                    detail: "\(sessions) 次远程都没认出控制端：UU 被控页可能改了版（UU 主窗口一直关着时也会这样）；\(now)")
    }
}
