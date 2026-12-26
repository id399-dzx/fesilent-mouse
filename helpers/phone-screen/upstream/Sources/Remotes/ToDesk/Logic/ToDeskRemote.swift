// ToDesk 的身份。每次进入桌面，常驻的 ToDesk_Session_Proxy 单独起一个会话进程 ToDesk_Session（包里 Helpers/ToDesk_Session.app）：
// 抓屏、注入鼠标事件都是它，断开后约 1 秒退出。实测记录见 docs/remotes/todesk/README.md
import SnugCore

package enum ToDeskRemote {
    package static let bundleID = "com.youqu.todesk.mac"
    /// 会话进程：在场、推流、注入的鼠标事件都按它认（可执行文件名）
    package static let sessionProcess = "ToDesk_Session"
    /// 每路流只登记画面输出：声音走 ToDesk 自己的音频驱动，不走 ScreenCaptureKit（2026-12-09）
    package static let capture = CaptureSource(process: sessionProcess, audio: .noSeparateStream)

    /// 画面区域：只让开灵动岛、状态栏那一侧 62 点：横拿让左侧（12-09 iPhone 17 Pro Max 校准屏实测 186 像素；安卓模拟器约 52 点，
    /// 按 iPhone 定，安卓上多出一道窄边），竖拿让顶上同样一条
    package static let viewport = RemoteViewport(phoneLandscape: .init(horizontal: 62), phoneCutout: 62)

    /// 随时认屏：会话中新建的屏手机端菜单里马上就有，选它即改推。连上先推主屏（设为主屏后连接直接进 Snug 的屏，12-09 真机实测）。
    /// 手势直通：触摸模式下单指滑它不发（手机本地平移），按住约半秒再拖才发出按下、拖动、抬起，经共用翻译器成跟手滚动；
    /// 长按松手安卓端发左键单击，iPhone 端什么都不发；右键靠双指点（它自己发）
    package static let identity = RemoteIdentity(logName: "ToDesk", displayName: "ToDesk", bundleIDs: [bundleID],
                                                injector: InjectedEventSource(executableName: sessionProcess), viewport: viewport,
                                                screenDiscovery: .anytime, opensOnMainScreen: true)
}
