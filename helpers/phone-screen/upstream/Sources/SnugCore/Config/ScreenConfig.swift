// 屏幕列表里的一项：用户自己增删，每一项是一块虚拟屏（docs/architecture/how-it-works.md「屏幕列表」）。
// 方向添加时定、之后不改；型号随时能改（在线换比例，不撤屏）；名字显示在「显示器」设置和远控的屏幕列表里。
// 分辨率（基准宽度）手机、平板能调，同样在线换；换型号时回到默认（见 ScreenResolution）。
// 模式（触摸、桌面）每块屏一个开关，换型号时不变。
// 适配远控（手机、平板）：比例按哪家远控的画面区域算、还是铺满整屏，换型号时不变（见 FitRemotes）。
// 身份（序列号）添加时分配、写进配置、永不复用：系统按身份记住一块屏的设置、排布和 ICC 文件
import CoreGraphics
import Foundation

public struct ScreenConfig: Codable, Equatable, Sendable, Identifiable {
    public var id: ScreenID
    public var orientation: Orientation
    public var device: DeviceChoice
    public var enabled: Bool
    public var name: String
    /// 主序列号加两个备用的（建了不上线就依次换）
    public var serials: [UInt32]
    /// 分辨率：用户选的基准宽度（点）；nil 用默认。没调过不写进配置，旧版读到的和以前一样
    public var baseWidth: Int?
    /// 模式：nil 按类别（见 ScreenPlan.behavior）。没拨过不写进配置；旧版不认这一项，照类别用（降级后再写盘会丢掉它）；
    /// 不认识的值（更新的版本加的）也按没拨过读，屏照旧留着
    public var behavior: ScreenBehavior?
    /// 适配远控：比例按这一项的画面区域算，存它的 FitChoice.id；nil 按默认那家（FitRemotes）。没选过不写进配置；旧版不认的值照默认那家算
    public var fitRemote: String?

    public init(id: ScreenID, orientation: Orientation, device: DeviceChoice, enabled: Bool = true, name: String, serials: [UInt32],
                baseWidth: Int? = nil, fitRemote: String? = nil) {
        self.id = id
        self.orientation = orientation
        self.device = device
        self.enabled = enabled
        self.name = name
        self.serials = serials
        self.baseWidth = baseWidth
        self.fitRemote = fitRemote
    }

    /// behavior、fitRemote 宽松解：合成的解码遇到不认识的值会抛错，AppConfig 就把这一整块屏丢掉（型号、名字、身份都没了）
    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(ScreenID.self, forKey: .id)
        orientation = try c.decode(Orientation.self, forKey: .orientation)
        device = try c.decode(DeviceChoice.self, forKey: .device)
        enabled = try c.decode(Bool.self, forKey: .enabled)
        name = try c.decode(String.self, forKey: .name)
        serials = try c.decode([UInt32].self, forKey: .serials)
        baseWidth = try c.decodeIfPresent(Int.self, forKey: .baseWidth)
        behavior = try? c.decodeIfPresent(ScreenBehavior.self, forKey: .behavior)
        fitRemote = try? c.decodeIfPresent(String.self, forKey: .fitRemote)
    }

    /// 换型号：分辨率回到默认。范围和最清晰那一格都跟着型号变，原来选的点数放到新型号上不一定合适。
    /// 重选同一型号（点了已打勾的那台、自定义填回原值）不算换，什么都不动
    public mutating func setDevice(_ device: DeviceChoice) {
        guard device != self.device else { return }
        self.device = device
        baseWidth = nil
    }

    /// 2.5 以前那块「Snug 手机屏」：名字、身份都不变，远控里看到的和以前一样
    public static func legacyPhone(_ device: DeviceChoice, enabled: Bool) -> ScreenConfig {
        ScreenConfig(id: .phone, orientation: .portrait, device: device, enabled: enabled, name: legacyPhoneName,
                     serials: [200_000_108, 200_000_118, 200_000_128])
    }

    public static let legacyPhoneName = "Snug 手机屏"
    /// 同时最多这么多块（V8：四块同时在没问题，现实用不到更多）
    public static let limit = 4

    /// 按型号和方向起的名字：「Snug iPad」「Snug MacBook Air」「Snug iPhone 17 Pro Max 横屏」。
    /// 名字只是给人认的，重名也不影响（身份不同）；同一台设备横竖各一块时靠「横屏」「竖屏」分开
    public static func suggestedName(for device: DeviceChoice, orientation: Orientation) -> String {
        let base: String
        if let model = device.model, !model.hasPrefix("通用 ") {
            // 去掉括号里的代际和尺寸，留下一眼认得出的那部分（「iPad（第 10 代）」→「iPad」，「MacBook Air 13 英寸（M4）」→「MacBook Air」）
            let title = device.title
            let cut = title.firstIndex { "（(".contains($0) } ?? title.endIndex
            var words = title[..<cut].split(separator: " ").map(String.init)
            if let inch = words.firstIndex(where: { $0.hasPrefix("英寸") }) {
                words.removeSubrange(max(0, inch - 1)...inch)
            }
            base = "Snug " + words.joined(separator: " ")
        } else {
            base = switch device.kind {
            case .phone: "Snug 手机"
            case .tablet: "Snug 平板"
            case .computer: "Snug 电脑"
            }
        }
        // 这类设备平常的方向不加后缀
        guard orientation != device.kind.usualOrientation else { return base }
        return base + (orientation == .portrait ? " 竖屏" : " 横屏")
    }
}
