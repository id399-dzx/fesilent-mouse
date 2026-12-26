// 设备和屏幕列表的显示文案：类别、方向、型号、分辨率、模式怎么写，类别、模式用哪个图标。设置窗口和屏上的界面共用
import SnugCore

extension DeviceChoice {
    /// 名字：机型去掉 Apple，自己填的叫「自定义」（分辨率另外写，见 sizeText）
    var displayName: String { model == nil ? "自定义" : title }
    /// 自己填的分辨率：打开自定义输入时先填上它
    var customScreen: DeviceScreen? { model == nil ? screen : nil }
}

extension DeviceScreen {
    func sizeText(in orientation: Orientation) -> String {
        let size = dimensions(in: orientation)
        return "\(size.width) × \(size.height)"
    }
}

extension DeviceKind {
    var title: String {
        switch self {
        case .phone: "手机"
        case .tablet: "平板"
        case .computer: "电脑"
        }
    }

    /// 类别的图标（设置里的图标块、屏上顶栏的「屏幕设置」）
    func symbol(_ orientation: Orientation) -> String {
        switch (self, orientation) {
        case (.phone, .portrait): "iphone"
        case (.phone, .landscape): "iphone.landscape"
        case (.tablet, .portrait): "ipad"
        case (.tablet, .landscape): "ipad.landscape"
        case (.computer, _): "laptopcomputer"
        }
    }
}

extension ZoomGroup {
    var title: String {
        switch self {
        case .phone: "手机"
        case .tablet: "平板"
        }
    }

    /// 设置里那一行的图标
    var symbol: String {
        switch self {
        case .phone: "iphone"
        case .tablet: "ipad"
        }
    }
}

extension ZoomBook {
    /// 字号名单里是哪几类 App：界面上凡说到字号调整的范围都用它（「手机上默认放大」对应 ZoomSteps 的默认值）。
    /// 名单（zoomableApps）加了别类 App 要一起改
    static let appKinds = "终端与代码编辑器"
}

extension ScreenBehavior {
    var title: String {
        switch self {
        case .touch: "触摸"
        case .desktop: "桌面"
        }
    }

    var symbol: String {
        switch self {
        case .touch: "hand.tap"
        case .desktop: "macwindow.on.rectangle"
        }
    }

    /// 选中这种时怎么用，写在开关旁边
    var summary: String {
        switch self {
        case .touch: "单窗口铺满 · 触控手势 · 字号调节"
        case .desktop: "多窗口排布 · 如同外接显示器"
        }
    }

    /// 没拨过开关时默认用它的设备，如「手机、平板」（按 ScreenPlan.defaultBehavior 算，规则变了跟着变）
    var defaultKinds: String {
        DeviceKind.allCases.filter { ScreenPlan.defaultBehavior(for: $0) == self }.map(\.title).joined(separator: "、")
    }

    /// 「两种模式有什么不同」：先写适合怎么用，再按窗口、操作、字号写差别。手机屏上的对照页一项一行，两种同样几项、对着看
    var comparison: [(aspect: String, text: String)] {
        switch self {
        case .touch: [("适合", "用手指或触控笔直接操作，一次专注一个 App"),
                      ("窗口", "单个窗口铺满整块屏幕"),
                      ("操作", "单指滑动滚动 · 长按选择 · 长按松开右键"),
                      ("字号", "\(ZoomBook.appKinds)可单独调整，手机上默认放大")]
        case .desktop: [("适合", "使用键盘、鼠标或触控板，同时查看多个窗口"),
                        ("窗口", "多个窗口自由排布，保持原有大小"),
                        ("操作", "点按与拖动按鼠标处理，不转换手势"),
                        ("字号", "不调整，可在 App 中按 ⌘+ / ⌘− 缩放")]
        }
    }

    /// 同一件事的一段话版本：Mac 上「有什么不同？」的气泡里一种一段
    var brief: String {
        switch self {
        case .touch: "单个窗口铺满，转换触控手势，\(ZoomBook.appKinds)可调整字号。适合用手指或触控笔操作"
        case .desktop: "多个窗口自由排布，点按与拖动按鼠标处理，不调整字号。适合用键盘、鼠标或触控板操作"
        }
    }

    /// 各类设备默认用哪种：「手机、平板默认触摸，电脑默认桌面。」
    static var defaultsText: String {
        allCases.map { "\($0.defaultKinds)默认\($0.title)" }.joined(separator: "，") + "。"
    }
}

extension Orientation {
    var title: String { self == .portrait ? "竖" : "横" }

    /// 自定义输入的例子和这一方向上实际看到的宽、高一致
    var customHint: String {
        self == .portrait ? "屏幕分辨率或比例，如 1080 × 2400、9 × 20" : "屏幕分辨率或比例，如 2400 × 1080、20 × 9"
    }
}

extension ScreenConfig {
    /// 列表里名字下面那一行：「竖 · iPhone 17 Pro Max」
    var summary: String { "\(orientation.title) · \(device.displayName)" }
    var symbol: String { device.kind.symbol(orientation) }
}

// 比例、分辨率按这块屏适配的远控算，要登记处的远控：读 AppState 里的那份（和建屏同一份）
extension AppState {
    /// 屏上的点数（基准那一档）：「950 × 660 点」
    func sizeText(of screen: ScreenConfig) -> String {
        let fit = ScreenPlan.fit(of: screen, remotes: fitRemotes)
        let size = fit.size(width: fit.baseWidth)
        return "\(Int(size.width)) × \(Int(size.height)) 点"
    }

    /// 分辨率能调的屏（手机、平板）才有
    func resolution(of screen: ScreenConfig) -> ScreenResolution? { ScreenPlan.resolution(of: screen, remotes: fitRemotes) }

    /// 屏幕详情、屏幕设置里分辨率的值：默认写「默认」，调过写点数。存的值夹回范围后落在默认档也算默认
    /// （机型库改了数值、手改了配置），和调整界面一个判法
    func resolutionText(of screen: ScreenConfig) -> String {
        let isDefault = resolution(of: screen).map { $0.width(stored: screen.baseWidth) == $0.range.lowerBound } ?? true
        return isDefault ? "默认" : sizeText(of: screen)
    }
}

extension FitChoice {
    /// 「适配远控」里这一项的名字
    var title: String {
        switch self {
        case .remote(let remote): remote.displayName
        case .fullScreen: "铺满整屏"
        }
    }
}

extension ScreenResolution {
    /// 这一档的点数：「1180 × 820 点」
    func sizeText(_ width: Int) -> String {
        let size = size(width: width)
        return "\(Int(size.width)) × \(Int(size.height)) 点"
    }

    /// 调整界面的读数：默认档后面写明「（默认）」
    func readout(_ width: Int) -> String {
        sizeText(width) + (width == range.lowerBound ? "（默认）" : "")
    }
}

extension ScreenResolution.Clarity {
    /// 调整时预览下面那一行
    var text: String {
        switch self {
        case .soft(let percent): "画面略软 · 像素为屏幕的 \(percent)%"
        case .sharpest: "最清晰 · 像素与屏幕一致"
        case .beyond: "最清晰 · 继续右移仅增加显示空间"
        }
    }

    var isSharp: Bool {
        if case .soft = self { false } else { true }
    }

    /// 读数下面那行的图标：清晰打勾，略软半个圆
    var symbol: String { isSharp ? "checkmark.circle.fill" : "circle.lefthalf.filled" }
}
