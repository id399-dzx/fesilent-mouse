// 策略：配置 + 会话 → 此刻要哪些屏、每块的比例和行为。纯函数，规则只写在这里，换规则不动任何模块（docs/development/README.md「代码结构」）。
// - 远程开始（含断开后等重连的那段）就建出所有开着的屏：UU 每次新连接都从主屏开始，用户要在 UU 里手动选屏，屏得先在
// - 提前准备虚拟屏时所有开着的屏都常驻：每次连接时才列屏的远控（CrossDesk、连连控），连上后才建的屏这次连接选不到。
//   远程结束时屏留着，Snug 放上去的窗口归位、用户在上面开的窗口挪回主屏，没人远程时指针进不去（看不见）
// - 每次连接时才列屏的远控照常在连上时建屏：这次连接选不到，断开重连就有（重连等待期内屏不撤），状态里提示重连。
//   下次连接会重新列屏，常驻的屏退出时照常撤（主人 11-30 定）
// - 设为主屏的那块常驻，不等远程：UU 只在连上那一刻选一次屏，选的是当时的主屏；Snug 察觉连接时 UU 已在推 Mac 屏，
//   连上后再建、再设主屏都晚了。屏连接前就在、已经是主屏，每次连接才直接进去（11-18 实测，issue #28）
// - 换手接管落在重连等待期之内，算同一次远程，屏不撤不建（V12）
// - 程序不识别控制端：每块屏用什么比例、什么模式，只取决于用户的设置，同样的设置每次结果都一样。
//   比例按用户给这块屏选的「适配远控」的画面区域算，没选过按 App 写明的那家（FitRemotes）
// - 类别到模式的映射只在这里：每块屏的模式按它的开关，没拨过手机、平板是触摸，电脑是桌面
import Foundation

public enum ScreenPlan {
    /// 此刻要的屏，按屏幕列表的顺序。remotes：适配远控的候选（比例按各屏适配的那家算）；remote：在不在远程（含断开后等重连的那段）；
    /// trusted：没有辅助功能权限放不了窗口、翻译不了手势，一块都不建；preview：不等远程，建出所有开着的屏（--preview-screens）
    public static func wishes(config: AppConfig, remotes: FitRemotes, remote: Bool, trusted: Bool, preview: Bool = false) -> [ScreenWish] {
        guard trusted else { return [] }
        // 预览时屏不是因为「提前准备」才在的：远程结束不收拾（开发者正看着），和不开提前准备的预览一样
        let prepared = config.keepScreensReady && !preview
        return shown(config).filter { remote || preview || config.keepScreensReady || $0.id == config.mainScreen }.map { screen in
            ScreenWish(id: screen.id, spec: spec(of: screen), fit: fit(of: screen, remotes: remotes), behavior: behavior(of: screen),
                       zoomGroup: screen.device.kind.zoomGroup, main: config.mainScreen == screen.id, prepared: prepared)
        }
    }

    private static func shown(_ config: AppConfig) -> ArraySlice<ScreenConfig> {
        config.screens.filter(\.enabled).prefix(ScreenConfig.limit)
    }

    /// 配置里的一项 → 屏的身份：竖横各一个产品号，像素上限和方向一致（V4、V5）
    public static func spec(of screen: ScreenConfig) -> ScreenSpec {
        let portrait = screen.orientation == .portrait
        return ScreenSpec(name: screen.name, productID: portrait ? ScreenSpec.portraitProductID : ScreenSpec.landscapeProductID,
                          serials: screen.serials, maxPixels: portrait ? ScreenFit.portraitPixels : ScreenFit.landscapePixels)
    }

    /// 配置里的一项 → 比例和档位（带上选的分辨率，按「适配远控」选的那一项）
    public static func fit(of screen: ScreenConfig, remotes: FitRemotes) -> ScreenFit {
        ScreenFit(device: screen.device.screen, kind: screen.device.kind, orientation: screen.orientation,
                  viewport: remotes.choice(for: screen).viewport, width: screen.baseWidth)
    }

    /// 这块屏的分辨率范围（手机、平板才有），和建屏用同一个画面区域
    public static func resolution(of screen: ScreenConfig, remotes: FitRemotes) -> ScreenResolution? {
        ScreenResolution(device: screen.device, orientation: screen.orientation, viewport: remotes.choice(for: screen).viewport)
    }

    /// 比例跟不跟适配远控走（ScreenFit.followsViewport）。界面上只给跟的屏这一项
    public static func adaptsToRemote(_ screen: ScreenConfig) -> Bool {
        ScreenFit.followsViewport(screen.device.screen, screen.device.kind)
    }

    /// 这块屏的模式：拨过开关按开关，没拨过按类别
    public static func behavior(of screen: ScreenConfig) -> ScreenBehavior {
        screen.behavior ?? defaultBehavior(for: screen.device.kind)
    }

    /// 没拨过开关时这一类用哪种：触屏设备触摸，电脑桌面（见 DeviceKind.isTouch）
    public static func defaultBehavior(for kind: DeviceKind) -> ScreenBehavior {
        kind.isTouch ? .touch : .desktop
    }
}
