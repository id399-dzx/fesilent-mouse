// 一块屏对外的状态：界面只读它（DeskSet.State 按屏收着）。两种模式共用的在外层，各自的在 mode 里
import CoreGraphics
import Foundation

public struct DeskState: Equatable, Sendable {
    public var screen = ScreenSet.State.off
    /// 正在做的事，做完回到 nil
    public var work: DeskWork?
    /// 要让用户知道的事，下一个动作开始时、或这次远程结束时清掉
    public var notice: DeskNotice?
    /// 这块屏的模式和它自己的那部分状态：界面按它决定盖触摸的面板还是挂桌面的小竖条、手势翻不翻译
    public var mode: Mode

    public init(mode: Mode = .touch(Touch())) {
        self.mode = mode
    }

    public var display: DisplayID? { screen.display }
    public var behavior: ScreenBehavior { touch != nil ? .touch : .desktop }
    public var touch: Touch? { if case .touch(let touch) = mode { touch } else { nil } }
    public var desktop: Desktop? { if case .desktop(let desktop) = mode { desktop } else { nil } }

    public enum Mode: Equatable, Sendable {
        case touch(Touch)
        case desktop(Desktop)
    }

    /// 触摸模式（见 TouchDesk）
    public struct Touch: Equatable, Sendable {
        /// 屏上的窗口
        public var placed: Placed?
        /// 屏上露着 App 资源库。没放窗口时总是露着
        public var listVisible = true
        /// 屏上那个窗口的关闭按钮（铺好后读的）。在手机上点它不直接关，先放回原位再关（见 DeskSet.closePlaced）。
        /// 在问用户的窗口（挂着「要存储吗」）不给：那时按钮是灰的，点它是想答对话框
        public var closeButton: CloseButton?

        public init(placed: Placed? = nil, listVisible: Bool = true, closeButton: CloseButton? = nil) {
            self.placed = placed
            self.listVisible = listVisible
            self.closeButton = closeButton
        }
    }

    /// 桌面模式（见 DesktopDesk）
    public struct Desktop: Equatable, Sendable {
        /// Snug 挪过来、还记着原处的窗口：资源库里可以一键还原
        public var brought: Set<WindowKey> = []

        public init(brought: Set<WindowKey> = []) {
            self.brought = brought
        }
    }

    /// 触摸模式下放在屏上的窗口
    public struct Placed: Equatable, Sendable {
        public let window: WindowInfo
        /// 比原来放大了几级
        public var zoom: Int
        public var zoomable: Bool { ZoomBook.isZoomable(window.bundleID) }

        public init(window: WindowInfo, zoom: Int) {
            self.window = window
            self.zoom = zoom
        }
    }
}

/// 要让用户知道的事，带上是哪个 App 的窗口。措辞归界面层
public enum DeskNotice: Equatable, Sendable {
    /// 要放的窗口已经关了
    case windowGone(app: String)
    /// 窗口还在，但读不到、挪不动、关不掉（App 没响应，或没有辅助功能权限）；或者请它退出、强制退出的请求没送到
    case windowUnresponsive(app: String)
    /// 还原记录写不进去，不敢动窗口
    case recordUnwritable
    /// 屏还没好（屏幕组合还在变）
    case screenNotReady
    /// App 打不开（启动失败）
    case openFailed(app: String)
    /// App 菜单里没有「新建窗口」，或 App 没响应
    case noNewWindow(app: String)
    /// 打开了，但等满了也没有可显示的窗口（收进菜单栏的 App 常这样）
    case noWindow(app: String)
    /// 请它退出了，等满了还没退，也没有对话框：可以强制退出
    case quitStalled(app: String, pid: Int32)
    /// 换成了新型号的比例。UU 只在选屏时按屏幕尺寸开推流，比例变了要在 UU 里切走再切回来，点的位置才对（实测）。
    /// 只改分辨率时比例不变，和换档一样不用，不提示
    case reshaped
    /// 换了型号或分辨率，但这块屏没能换成（还是原来的）；下次加屏时按新的建
    case reshapeFailed
    /// 放大过字号的窗口在 Snug 之外关掉了，放大的那几级会被 App 记住（VS Code 按工作区记），再打开时可能还大
    case zoomLeftBehind(app: String, steps: Int)
}

public enum DeskWork: Equatable, Sendable {
    /// 正在打开这个 App（启动、唤回或新建窗口），等新窗口出来；出来了转成 placing
    case opening(AppInfo)
    /// 正在把这个窗口放上来（换窗口时含放回原来那个），窗口挪好就转成 zooming
    case placing(WindowInfo)
    case puttingBack
    case zooming
    /// 正在把屏换成新型号的比例
    case reshaping
    /// 正在换成另一种模式：先放回窗口
    case switching(to: ScreenBehavior)
    /// 在手机上退出了这块屏，正在放回窗口、撤屏
    case dismissing
}
