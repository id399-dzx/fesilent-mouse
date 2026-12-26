// 屏幕适配：屏的比例跟着型号、方向和类别走，宽度跟着屏上的窗口走（docs/architecture/how-it-works.md「屏幕适配」）。
// 比例：把型号的屏幕按这块屏的方向摆好，扣掉远控在这台设备上让出的边（RemoteViewport）。让多少各家不同、由适配层声明，
// 每块屏按用户在「适配远控」里选的那一项算（ScreenPlan.fit），也可以选铺满整屏、哪边都不让。建屏早于知道是哪家来连，所以由用户选、不靠识别：
// - 手机、平板：远控把画面等比缩放、居中铺进让完的区域，比例和它一样就铺满（UU 手机竖屏底部盖着工具栏、画面居中，上下各让一条，17 Pro Max 上是 540×950）
// - iPhone Duo 内屏：原生比例就铺满（#72 用户实测，电脑模式 2670×1878 铺满），机型库标了 usesNativeAspectRatio 的手机横竖都不扣
// - 电脑：不分远控。全屏时等比缩小、四周留黑边，不挡东西；有刘海的 MacBook 扣掉顶上那一条（Mac 上的全屏窗口都由系统避开刘海），
//   画面正好一像素对一像素（V6）
// 宽度：平时用基准宽度。2 倍高清的门槛按屏自己的方向算，长边 ≥ 800、短边 ≥ 525 点（V4）；
// 手机竖屏沿用 540 宽（2.8：降到 525 字只大约 3%，老用户升级后无感更要紧），手机横屏取门槛里最窄的一档（字最大），
// 平板按 V10 的体感取逻辑分辨率除以 1.24，电脑取它自己的分辨率（超出像素上限的按上限，字大一点）。
// 手机、平板的基准宽度可以在「分辨率」里调宽，最宽到默认的最宽一档（见 ScreenResolution）：画面更细、字更小、装得更多。
// App 限定了最小尺寸、基准宽度铺不满时，屏换成刚好装得下它的一档，窗口照样铺满，整屏等比缩小（手机上可以双指放大）；
// 窗口挂着屏装不下的 sheet（系统的打开、存储面板）时也换到装得下它的一档，收起后换回来（#89）。
// 档位建屏时一次登记好，宽高比都一样：换档时 UU 不用重新推流、点击位置照样准，画面平滑缩放；
// 换档只是选一档（帮手进程切，约 0.4 秒，屏不掉线、编号不变）。同一块屏上不登记相差太大的档（V4），最宽到基准的 2 倍
import CoreGraphics

public struct ScreenFit: Hashable, Sendable, CustomStringConvertible {
    /// Snug 自己的面板和手势阈值按这个短边设计（17 Pro Max 竖屏的基准宽度）
    public static let designWidth = 540
    /// 2 倍高清的门槛（实测，和像素上限无关）：长边不小于 800、短边不小于 525 点，系统才把 2 倍模式标成桌面可用
    public static let minLongSide = 800
    public static let minShortSide = 525
    /// 手机竖屏的最窄一档：沿用 2.5 以前的 540
    public static let minPhoneWidth = 540
    /// 相邻两档差 10 点：装下窗口后最多多缩 2%
    public static let step = 10
    /// 竖屏高宽比的范围：最方到正方形（折叠屏内屏扣掉远控让出的边后比这还方），最长到 3（机型库里最长的是 MIX FOLD 外屏）
    public static let portraitRatios: ClosedRange<Double> = 1...3
    /// 手机屏比这更长的部分里才有传感器那一条（灵动岛、刘海、挖孔）：16:9、18:9 的直板机没有，不到 2:1 的折叠屏有没有、多高没量过，也按没有算
    static let cutoutFreeRatio: Double = 2
    /// 横屏高宽比的范围：实测 0.46（手机横）到 0.695（iPad）都能用，留出余量
    public static let landscapeRatios: ClosedRange<Double> = 0.3...1
    /// 像素上限：竖屏框住 1080 宽、比例 2 的最宽一档（和 2.5 以前一样，换比例时屏幕身份不变、不多出 ICC 文件），更长的屏最宽一档按高收窄；
    /// 横屏框得住 6K 的 3008×1692 的 2 倍（V5：新身份当场上线）
    public static let portraitPixels = CGSize(width: 2160, height: 4320)
    public static let landscapePixels = CGSize(width: 6144, height: 3840)
    /// 不知道逻辑分辨率时（安卓、自己填的）按这个估短边：安卓手机默认显示大小下常见 360–412dp，平板 800dp 上下
    static let assumedPhonePoints: Double = 400
    static let assumedTabletPoints: Double = 800
    /// 1 个 Mac 点约合 1.24 个平板点：V10 在 iPad 上的体感，字大、看着舒服
    static let tabletScale: Double = 1.24
    /// 基准宽度下底部小横条的高度（点）
    static let baseHomeBarHeight: CGFloat = 28

    /// 高宽比
    public let ratio: Double
    /// 基准宽度：App 资源库、能铺满的窗口都用它
    public let baseWidth: Int
    /// 登记的档位：基准宽度到最宽一档，每 10 点一档
    public let widths: [Int]

    /// 登记给系统时的顺序：最宽的在前。系统按第一档判断这块屏能不能上线，第一档比像素上限小太多时屏建好了却一直不上线
    /// （11-17 实测：上限 6144×3840 时，2 倍高 1050 像素的不上线、1120 的上线）。手机横屏的基准档 957×525 就是这样；
    /// 最宽一档在前当场上线，窄的档照样列出、能切
    public var registrationOrder: [Int] { widths.reversed() }

    /// 设计尺寸：Snug 自己的面板按 540×950 设计（17 Pro Max 竖拿、UU远程 的画面区域）。渲染样例、测试里没有具体型号时用它
    public static let standard = ScreenFit(ratio: 950.0 / Double(designWidth))

    /// 按型号、类别和这块屏的方向算。viewport：比例按哪家远控的画面区域（电脑不看）；
    /// width：用户在「分辨率」里选的基准宽度（nil 用默认），夹在默认档到默认的最宽一档之间（ScreenResolution 的范围就取自这里）；电脑不认
    public init(device: DeviceScreen, kind: DeviceKind, orientation: Orientation, viewport: RemoteViewport, width chosen: Int? = nil) {
        let short = Double(device.width), long = Double(device.height)
        switch (kind, orientation) {
        case (.phone, .portrait):
            self.init(ratio: Self.ratio(device, kind, orientation, viewport), chosen: chosen)
        case (.phone, .landscape):
            self.init(ratio: Self.ratio(device, kind, orientation, viewport), orientation: .landscape, width: nil, chosen: chosen)
        case (.tablet, _):
            // 基准按整块屏的宽定（字号的体感），不按让完的
            let across = Self.held(device, kind, orientation).width
            self.init(ratio: Self.ratio(device, kind, orientation, viewport), orientation: orientation,
                      width: Int((across / Self.tabletScale).rounded()), chosen: chosen)
        case (.computer, .landscape):
            // 电脑的分辨率本来就是点（系统设置「显示器」里的那一档），照搬，和它本机看着一样大
            self.init(ratio: (short - Double(device.notch ?? 0)) / long, orientation: .landscape, width: device.height)
        case (.computer, .portrait):
            self.init(ratio: long / short, orientation: .portrait, width: device.width)
        }
    }

    /// 比例跟不跟适配远控走：手机、平板才跟；电脑不分远控，原生比例的机型（iPhone Duo 内屏）哪边都不扣，选哪家都一样
    public static func followsViewport(_ device: DeviceScreen, _ kind: DeviceKind) -> Bool {
        kind.isTouch && device.usesNativeAspectRatio != true
    }

    /// 手机、平板的短边有多少点。不知道逻辑分辨率时按估值
    private static func points(_ device: DeviceScreen, _ kind: DeviceKind) -> Double {
        device.points.map(Double.init) ?? (kind == .tablet ? assumedTabletPoints : assumedPhonePoints)
    }

    /// 这样拿着时远控让出的边（设备的点）。手机竖拿再加上顶上传感器那一条：只从屏比 2:1 长的部分里扣，
    /// 没有这一条的手机不会多扣，声明的比实际多时也只多留一点边
    private static func insets(_ device: DeviceScreen, _ kind: DeviceKind, _ orientation: Orientation,
                               _ viewport: RemoteViewport) -> RemoteViewport.Insets {
        guard followsViewport(device, kind) else { return .none }
        var insets = viewport.insets(kind, orientation)
        if kind == .phone, orientation == .portrait {
            let held = held(device, kind, orientation)
            insets.vertical += min(viewport.phoneCutout, max(0, held.height - cutoutFreeRatio * held.width))
        }
        return insets
    }

    /// 手机、平板这样拿着时的宽高（设备的点）
    static func held(_ device: DeviceScreen, _ kind: DeviceKind, _ orientation: Orientation) -> CGSize {
        let points = points(device, kind)
        let long = Double(device.height) * points / Double(device.width)
        return orientation == .portrait ? CGSize(width: points, height: long) : CGSize(width: long, height: points)
    }

    /// 远控铺画面的区域（设备的点）：这样拿着的屏扣掉它让出的边
    static func area(_ device: DeviceScreen, _ kind: DeviceKind, _ orientation: Orientation, _ viewport: RemoteViewport) -> CGSize {
        let held = held(device, kind, orientation), insets = insets(device, kind, orientation, viewport)
        return CGSize(width: held.width - insets.horizontal, height: held.height - insets.vertical)
    }

    /// 画面区域的高宽比，和 area 数学上相等，但照 2.5 以来的运算顺序算：档位的高是宽 × 比例四舍五入，差一个 ulp 碰上 .5
    /// 就差 1 点，按 UU 算的老屏（没选过适配远控的）因此逐位不变（UUViewportTests 拿机型库逐款对照；当时夹在 2:1 的三款外屏除外）
    private static func ratio(_ device: DeviceScreen, _ kind: DeviceKind, _ orientation: Orientation, _ viewport: RemoteViewport) -> Double {
        let short = Double(device.width), long = Double(device.height), points = points(device, kind)
        let insets = insets(device, kind, orientation, viewport)
        if insets == .none { return orientation == .portrait ? long / short : short / long }
        return orientation == .portrait
            ? (long / short - insets.vertical / points) / (1 - insets.horizontal / points)
            : (points - insets.vertical) / (long * points / short - insets.horizontal)
    }

    /// 手机竖屏：默认档是 2.5 以前的算法，一点不变；chosen 是用户选的基准宽度，夹在默认档到最宽一档之间
    init(ratio: Double, chosen: Int? = nil) {
        let ratio = ratio.clamped(to: Self.portraitRatios)
        self.ratio = ratio
        // 矮的屏 540 宽时高不到 800，没有 2 倍：基准加宽到够高的最窄一档（比例不小于 1，800 宽一定够）
        let limit = Self.widthLimit(ratio, in: Self.portraitPixels)
        // 落在档位上：选的宽度夹到头时就是最宽一档
        let maxWidth = limit - (limit - Self.minPhoneWidth) % Self.step
        let all = stride(from: Self.minPhoneWidth, through: maxWidth, by: Self.step)
        let standard = all.first { (Double($0) * ratio).rounded() >= Double(Self.minLongSide) } ?? maxWidth
        baseWidth = (chosen ?? standard).clamped(to: standard...maxWidth)
        widths = Self.ladder(from: baseWidth, through: maxWidth)
    }

    /// 别的屏：width 是想要的基准宽度（nil 就取门槛里最窄的一档），不够 2 倍门槛就加宽到够；最宽到基准的 2 倍，不超过像素上限。
    /// chosen 是用户选的基准宽度，夹在默认档到默认的最宽一档之间
    init(ratio: Double, orientation: Orientation, width wanted: Int?, chosen: Int? = nil) {
        let ratio = ratio.clamped(to: orientation == .portrait ? Self.portraitRatios : Self.landscapeRatios)
        self.ratio = ratio
        let pixels = orientation == .portrait ? Self.portraitPixels : Self.landscapePixels
        let limit = Self.widthLimit(ratio, in: pixels)
        // 2 倍门槛：竖屏宽 ≥ 525、高 ≥ 800，横屏宽 ≥ 800、高 ≥ 525（高 = 宽 × 比例，四舍五入）
        let (minWidth, minHeight) = orientation == .portrait ? (Self.minShortSide, Self.minLongSide) : (Self.minLongSide, Self.minShortSide)
        let threshold = max(minWidth, Int(((Double(minHeight) - 0.5) / ratio).rounded(.up)))
        let standard = min(max(wanted ?? threshold, threshold), limit)
        // 最宽能选到默认的最宽一档
        let top = Self.ladder(from: standard, through: min(standard * 2, limit)).last ?? standard
        let base = (chosen ?? standard).clamped(to: standard...top)
        baseWidth = base
        widths = Self.ladder(from: base, through: min(base * 2, limit))
    }

    /// 像素上限给的最宽一档：宽、高的 2 倍都要框得住
    private static func widthLimit(_ ratio: Double, in pixels: CGSize) -> Int {
        Int(min(pixels.width / 2, (pixels.height / 2 / ratio).rounded(.down)))
    }

    /// 登记的档位：从 from 起每 10 点一档，到 through 为止。恰好是另一档 2 倍少 1 点的那档不登记：
    /// 有它时系统照样列出那一档的 2 倍模式，却标成不能当桌面用，切过去报 CGError 1001，屏停在 1 倍的最宽一档、字小得没法看
    /// （12-01 实测 iPad 第 9 代横屏：基准 871 配 1741 切不过去；配 1740、1742、1736、1731 都正常，配 1741×1305 也不行）
    static func ladder(from: Int, through: Int) -> [Int] {
        let widths = Array(stride(from: from, through: through, by: step))
        let all = Set(widths)
        return widths.filter { $0.isMultiple(of: 2) || !all.contains(($0 + 1) / 2) }
    }

    /// 这一档的逻辑尺寸（点）
    public func size(width: Int) -> CGSize {
        CGSize(width: CGFloat(width), height: (Double(width) * ratio).rounded())
    }

    /// 日志里的样子：基准尺寸
    public var description: String {
        "\(baseWidth)×\(Int(size(width: baseWidth).height))"
    }

    /// 窗口该用哪一档。window 是按 area（current 这一档的可放区域）铺过之后读回的实际大小：
    /// 装得下就还是 current；App 不让缩到那么小，就按超出的比例往上找装得下的最窄一档，超过最宽一档就用最宽一档。
    /// 按比例放大是够的：可放区域里只有菜单栏不跟着缩放，屏越宽它占的比例越小。
    /// 先乘后除：540 × (580 / 540) 在浮点下是 580.0000000000001，向上取整会多进一档
    public func width(toFit window: CGSize, in area: CGSize, at current: Int) -> Int {
        let tolerance: CGFloat = 2
        guard window.width > area.width + tolerance || window.height > area.height + tolerance else { return current }
        let base = CGFloat(current)
        let needed = max(base * window.width / area.width, base * window.height / area.height)
        return widths.first { CGFloat($0) >= needed.rounded(.up) } ?? widths.last ?? current
    }

    /// 装得下 content（窗口挂着的 sheet）的最窄一档，最宽一档也装不下就用最宽一档。area 是 current 这一档读到的可放区域（让出了小横条），
    /// 换算到各档再比：屏的宽高跟着档位变，菜单栏不变，小横条按那一档的大小让。只看 content 多大、不看屏停在哪一档，
    /// 所以停在哪一档算出来都一样：sheet 变小、收起都换得回来，也不会在两档之间来回换
    public func width(holding content: CGSize, area: CGSize, at current: Int) -> Int {
        let from = size(width: current)
        // 可放区域比整屏少的那部分里，菜单栏（和挡着的程序坞）不跟着档位变
        let fixed = CGSize(width: from.width - area.width, height: from.height - Self.homeBarHeight(screen: from) - area.height)
        return widths.first { width in
            let screen = size(width: width)
            return content.width <= screen.width - fixed.width
                && content.height <= screen.height - Self.homeBarHeight(screen: screen) - fixed.height
        } ?? widths.last ?? current
    }

    /// 屏上的点比设计尺寸大了几倍：Snug 自己的面板和手势阈值按它放大，在手机上看着、划着一样大。
    /// 按短边算：手机竖屏是宽，横屏是高，横竖拿着一个点在手机上一样大；平板按 V10 的体感，660 宽时是 1.22 倍
    public static func scale(screen: CGSize) -> CGFloat {
        min(screen.width, screen.height) / CGFloat(designWidth)
    }

    /// 底部小横条的高度（这一档的点）：跟着缩放，手指点着一样大。放上来的窗口让出这一条
    public static func homeBarHeight(screen: CGSize) -> CGFloat {
        (baseHomeBarHeight * scale(screen: screen)).rounded()
    }
}

extension TouchRegion {
    /// 手势翻译管整块屏，阈值按这一档比设计尺寸大几倍放大（和小横条一样，在手机上划着手感不变）。
    /// closeButton：屏上那个窗口的关闭按钮，点它时交给 Snug 先放回原位再关
    public init(screen bounds: CGRect, closeButton: CloseButton? = nil) {
        self.init(frame: bounds, scale: ScreenFit.scale(screen: bounds.size), closeButton: closeButton)
    }
}
