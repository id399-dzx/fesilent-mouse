// RustDesk 的身份与观测（源码依据 1.5.5，tag 1.5.5；只支持自建 ID / 中继服务器，见 docs/remotes/rustdesk）。
// 判在场、推流屏都看被控端日志里开推、停推、每路推哪块屏的几行（RustDeskStreams）。
// 不问本机 IPC：1.5.4 起装在「应用程序」里的 RustDesk 只让 root 和它自己的程序连主 IPC（src/ipc/auth.rs），别的进程一律拒掉。
// 控制端：日志只记对方地址（connection.rs），设备名只发给连接管理进程（--cm），读不到
import SnugCore

package enum RustDeskRemote {
    package static let bundleID = "com.carriez.rustdesk"
    package static let verifiedVersion = "1.5.5"
    /// RustDesk 的可执行文件名：没装服务时是界面进程兼任被控端，装了服务是 `RustDesk --server`，同一个可执行文件。
    /// 注入鼠标事件的是它：只从 enigo 发（libs/enigo/src/macos/macos_impl.rs 的 post_event），界面自己不发，按进程名认就够；
    /// 看 RustDesk 在不在运行也按它
    package static let executable = "RustDesk"
    /// 画面区域（源码 flutter/lib/models/model.dart 的 CanvasModel.getSize，docs/remotes/rustdesk「画面区域」）：
    /// 整块屏扣掉左右安全区，竖拿再扣顶上的，都约 62 点（带灵动岛的 iPhone）；
    /// iPad 藏起状态栏后顶上不让。底部工具栏盖在画面上、不参与计算
    package static let viewport = RemoteViewport(phoneLandscape: .init(horizontal: 2 * 62), phoneCutout: 62)
    /// 随时认屏：被控端轮询显示器变化（display_service.rs）。连上先推主屏：登录时取主屏的序号（connection.rs）
    package static let identity = RemoteIdentity(logName: "RustDesk", displayName: "RustDesk", bundleIDs: [bundleID],
                                                injector: InjectedEventSource(executableName: executable), viewport: viewport,
                                                normalizer: RustDeskTouch.self, screenDiscovery: .anytime, opensOnMainScreen: true)

    /// 日志目录写不进时怎么说（适配器记日志、自检报告共用）。RustDesk 只在启动时开日志，挪开目录后要重开它
    package static func unwritableLogs(_ directories: [String]) -> String {
        "\(directories.joined(separator: "、")) 写不进（多半被 sudo 建成了 root 的）：RustDesk 记不了日志，Snug 认不出它的远程，挪开这个目录再重开 RustDesk 即可"
    }

    /// streams：被控端日志跟到此刻的推流。有一路在推就算在场：只有远程桌面开推，文件传输、还没输密码的都不开，看摄像头那路开推但不认。
    /// readable：日志读得到、写得进；不然记着的推流说明不了现在，不算在场
    package static func observation(_ streams: RustDeskStreams, readable: Bool) -> RemoteObservation {
        guard readable else { return RemoteObservation(present: false, controllers: [], streamedDisplay: nil, evidence: "日志读不到") }
        return RemoteObservation(present: !streams.active.isEmpty, controllers: [], streamedDisplay: streams.streamed,
                                 evidence: "推流=\(streams.active.count)路" + (streams.streamed.map { " #\($0)" } ?? ""))
    }
}
