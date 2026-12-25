// 画面区域：远控的控制端把画面铺在哪。各家在身份里声明（RemoteIdentity.viewport），依据写在各家适配说明的「画面区域」；
// 每块手机、平板屏按「适配远控」选的那家算比例（ScreenPlan.fit），和这块区域一样时画面铺满、不留黑边（#75）。
// 远控都把画面等比缩放、居中铺进这块区域，位置不影响比例，所以只记每个方向一共让出多少。
// 电脑屏不按家分：Mac 上的全屏窗口都由系统避开刘海（ScreenFit）
public struct RemoteViewport: Hashable, Sendable {
    /// 设备按这个方向拿着时，左右、上下各一共让出多少（设备的点）
    public struct Insets: Hashable, Sendable {
        public var horizontal: Double
        public var vertical: Double

        public init(horizontal: Double = 0, vertical: Double = 0) {
            self.horizontal = horizontal
            self.vertical = vertical
        }

        public static let none = Insets()
    }

    public var phonePortrait: Insets
    public var phoneLandscape: Insets
    public var tabletPortrait: Insets
    public var tabletLandscape: Insets
    /// 手机竖拿时顶上让开的传感器那一条（灵动岛、刘海、挖孔；设备的点），和 phonePortrait 分开记：工具栏哪台手机上都有，
    /// 这一条只有全面屏才有，所以只从比 2:1 长的部分里扣（ScreenFit）
    public var phoneCutout: Double

    public init(phonePortrait: Insets = .none, phoneLandscape: Insets = .none, tabletPortrait: Insets = .none, tabletLandscape: Insets = .none,
                phoneCutout: Double = 0) {
        self.phonePortrait = phonePortrait
        self.phoneLandscape = phoneLandscape
        self.tabletPortrait = tabletPortrait
        self.tabletLandscape = tabletLandscape
        self.phoneCutout = phoneCutout
    }

    /// 铺满整块屏，哪边都不让
    public static let fullScreen = RemoteViewport()

    /// 这一类设备这样拿着时让出的。电脑不看画面区域（见文件头），那一支只为凑齐 switch
    public func insets(_ kind: DeviceKind, _ orientation: Orientation) -> Insets {
        switch (kind, orientation) {
        case (.phone, .portrait): phonePortrait
        case (.phone, .landscape): phoneLandscape
        case (.tablet, .portrait): tabletPortrait
        case (.tablet, .landscape): tabletLandscape
        case (.computer, _): .none
        }
    }
}
