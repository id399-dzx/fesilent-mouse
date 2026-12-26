// 字号按屏的大小分两档：手机屏窄、字小，默认放大两级；平板（和用触摸模式的电脑屏）本来就够大，默认不放大。
// 设置里的默认级数、每个 App 调过的级数（ZoomBook）都按档各记一份：在手机上调大的不连带 iPad
import Foundation

/// 字号按哪一档记（ScreenPlan 按类别给，见 DeviceKind.zoomGroup）
public enum ZoomGroup: String, CaseIterable, Sendable {
    case phone, tablet
}

/// 窗口铺满触摸模式的屏时默认放大几级，每档一个
public struct ZoomSteps: Equatable, Sendable {
    public static let range = 0...4

    public private(set) var phone = 2
    public private(set) var tablet = 0

    public init() {}

    public subscript(group: ZoomGroup) -> Int {
        get {
            switch group {
            case .phone: phone
            case .tablet: tablet
            }
        }
        set {
            let steps = newValue.clamped(to: Self.range)
            switch group {
            case .phone: phone = steps
            case .tablet: tablet = steps
            }
        }
    }
}
