// 主程序「手机屏」页上的那几项设置：从配置里算出来，报给主程序
import SnugCore

public struct PhoneSettings: Codable, Equatable, Sendable {
    public struct Resolution: Codable, Equatable, Sendable {
        /// 现在用的宽度（点）
        public var width: Int
        /// 能选的各档 [宽, 高]，从默认的排到装得最多的
        public var stops: [[Int]]
        /// 像素和手机屏幕一样多的那一档；默认就够清晰、或者够不着时没有
        public var sharpest: Int?

        public init(width: Int, stops: [[Int]], sharpest: Int?) {
            self.width = width
            self.stops = stops
            self.sharpest = sharpest
        }

        init(_ resolution: ScreenResolution, stored: Int?) {
            // 每一格都按上游的规矩吸一遍：滑块停在哪一档，存下、再报的就是哪一档
            let raw = Array(stride(from: resolution.range.lowerBound, to: resolution.range.upperBound, by: ScreenFit.step)) + [resolution.range.upperBound]
            var widths: [Int] = []
            for width in raw.map({ resolution.snapped(Double($0)) }) where widths.last != width { widths.append(width) }
            self.init(width: resolution.width(stored: stored),
                      stops: widths.map { [$0, Int(resolution.size(width: $0).height)] },
                      sharpest: resolution.sharpest)
        }
    }

    /// 型号，如「iPhone 17 Pro Max」
    public var device: String
    /// 字号默认放大几级
    public var zoom: Int
    /// 电脑屏没有
    public var resolution: Resolution?
    /// 把手机上的滑动、长按翻译成顺手的操作
    public var gestures: Bool
    /// 小横条左边放相机键
    public var screenshot: Bool
    /// 截图要的录屏权限给了没有（开着截图键时才准）
    public var recordingAllowed: Bool
    /// 画面给远控的工具栏留出位置；关掉就铺满整屏。原生比例的机型、工具栏浮在画面上的远控本来就不用留，没有这一项
    public var toolbarRoom: Bool?
    /// 程序坞不移到手机屏上
    public var dockOff: Bool

    public init(device: String, zoom: Int, resolution: Resolution?, gestures: Bool, screenshot: Bool, recordingAllowed: Bool,
                toolbarRoom: Bool?, dockOff: Bool) {
        self.device = device
        self.zoom = zoom
        self.resolution = resolution
        self.gestures = gestures
        self.screenshot = screenshot
        self.recordingAllowed = recordingAllowed
        self.toolbarRoom = toolbarRoom
        self.dockOff = dockOff
    }

    /// config 是整理过的（PhoneScreenConfig.normalized），一定有一块屏
    public init(_ config: AppConfig, remotes: FitRemotes, recordingAllowed: Bool) {
        let screen = config.screens.first ?? PhoneScreenConfig.normalized(config).screens[0]
        self.init(device: screen.device.title, zoom: config.zoomSteps[screen.device.kind.zoomGroup],
                  resolution: ScreenPlan.resolution(of: screen, remotes: remotes).map { Resolution($0, stored: screen.baseWidth) },
                  gestures: config.gestures, screenshot: config.screenshot, recordingAllowed: recordingAllowed,
                  toolbarRoom: ScreenPlan.adaptsToRemote(screen) && remotes.choices.contains(.fullScreen)
                      ? remotes.choice(for: screen) != .fullScreen : nil, dockOff: config.keepDockOff)
    }

    /// 主程序选的宽度该往配置里存什么：默认那一档存 nil，超出范围的夹回来
    public static func stored(width: Int, _ screen: ScreenConfig, remotes: FitRemotes) -> Int? {
        guard let resolution = ScreenPlan.resolution(of: screen, remotes: remotes) else { return nil }
        return resolution.stored(resolution.snapped(Double(width)))
    }
}

extension Command {
    /// 组件没在运行时，照这条命令改配置。运行时由 HelperDelegate 交给上游去改，两处改出来的要一样。
    /// 不是改设置的命令什么都不动
    public func change(_ config: inout AppConfig, devices: DeviceCatalog, remotes: FitRemotes) {
        guard let screen = config.screens.first else { return }
        switch self {
        case .setZoom(let steps):
            config.zoomSteps[screen.device.kind.zoomGroup] = steps
        case .setDevice(let name):
            guard let model = devices.model(id: name) else {
                Log.warn("型号库里没有「\(name)」，型号没改")
                return
            }
            config.screens[0].setDevice(DeviceChoice(model))
        case .setResolution(let width):
            config.screens[0].baseWidth = PhoneSettings.stored(width: width, screen, remotes: remotes)
        case .setOption(.gestures, let on):
            config.gestures = on
        case .setOption(.screenshot, let on):
            config.screenshot = on
        case .setOption(.dockOff, let on):
            config.keepDockOff = on
        case .setOption(.toolbarRoom, let on):
            let choice: FitChoice = on ? .remote(remotes.fallback) : .fullScreen
            if remotes.choice(for: screen) != choice { config.screens[0].fitRemote = choice.id }
        case .quit, .forceQuitConflict, .openHost, .allowRecording:
            break
        }
    }
}
