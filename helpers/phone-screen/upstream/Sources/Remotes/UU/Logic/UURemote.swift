// UU远程 的身份。各处认 UU（感知、手势只接管它发来的操作、App 资源库里排除它）都认这里
import Foundation
import SnugCore

package enum UURemote {
    /// UU远程 主程序
    package static let bundleID = "com.netease.uuremote"
    /// 被远程时在本机注入鼠标键盘、推流、放覆盖窗口的进程
    package static let serverProcess = "UURemoteServer"
    /// 抓屏的也是 UURemoteServer；声音另起一路，挂在主屏上（2026-11-23 实测）
    package static let capture = CaptureSource(process: serverProcess, audio: .separateStream)

    /// 画面区域（docs/remotes/uu「身份」）：竖拿时画面居中铺在整块手机屏上，工具栏盖住底部（17 Pro Max 实测 88 点），
    /// 所以上面也得让出同样一条，上下各 91（正好是真机调好的 540×950）。工具栏在 UU 里能设成隐藏，隐藏后用「铺满整屏」；
    /// 横拿右边工具栏约 82、左边灵动岛那侧暗带约 72（V6 实测粗估）；平板不压（iPad 第 10 代实测）
    package static let viewport = RemoteViewport(phonePortrait: .init(vertical: 2 * 91), phoneLandscape: .init(horizontal: 82 + 72))

    /// 交给核心的身份：日志名「UU」让日志和抽出适配层之前逐字一样
    /// 连上时先推主屏：UU 只在连上那一刻选一次屏，选的是当时的主屏（11-18 实测，issue #28）
    package static let identity = RemoteIdentity(logName: "UU", displayName: "UU远程", bundleIDs: [bundleID],
                                                injector: InjectedEventSource(executableName: serverProcess), viewport: viewport,
                                                opensOnMainScreen: true)
}
