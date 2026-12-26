// 连连控（AskLink）的身份。Mac App Store 版只有一个可执行文件 AskLink：界面、被远程时抓屏、注入鼠标事件、放浮窗都是它，
// 它的 MCP 桥（AskLink --mcp）也是这个文件。实测记录见 docs/remotes/asklink/README.md
import SnugCore

package enum AskLinkRemote {
    package static let bundleID = "com.asklink.AskLink"
    /// 主程序：抓屏、注入鼠标事件、放浮窗的都是它
    package static let process = "AskLink"
    /// 被远程时浮窗的窗口层级（kCGFloatingWindowLevel）。它平时的窗口都在 0 层，本机当控制端时不出浮窗；
    /// 也有被远程却不出浮窗的时候（2026-11-30 真机那次），所以只作推流之外的补充
    package static let overlayLayer = 3
    /// 一路流同时登记画面和声音输出（2026-11-30）
    package static let capture = CaptureSource(process: process, audio: .noSeparateStream)

    /// 画面区域：铺满整块屏（12-05 安卓模拟器实测，会话中状态栏、导航栏都藏起来，横竖都撑满宽或高）。
    /// 那台模拟器没有挖孔，iOS 未测：竖拿让不让开顶上传感器那一条不知道，先按让开算，猜错也只是上下留一点边、不会左右留边
    package static let viewport = RemoteViewport(phoneCutout: 62)

    /// 连上时先推主屏：设为主屏的那块每次连接即进入，它在控制端的屏幕列表里是 Monitor0。
    /// 每次连接时列一次屏：连上后才建的屏这次选不到，断开重连才有。
    /// 手势直通：触控模式下单指滑它不发（手机本地平移），按住约半秒再拖才发出手指的按下、拖动、抬起，经共用翻译器成跟手滚动；
    /// 按住约 1 秒它自己发右键（主人 11-30 定：按住再拖换成滚动，不再是拖动选择）
    package static let identity = RemoteIdentity(logName: "AskLink", displayName: "连连控", bundleIDs: [bundleID],
                                                injector: InjectedEventSource(executableName: process), viewport: viewport,
                                                screenDiscovery: .perConnection, opensOnMainScreen: true)
}
