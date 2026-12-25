// 屏幕模式：一块屏怎么用。每块屏一个开关，和设备、方向无关；没拨过按类别（见 ScreenPlan.behavior）
import Foundation

public enum ScreenBehavior: String, Codable, CaseIterable, Identifiable, Sendable {
    /// 触摸：屏上盖着 App 资源库、底部小横条，翻译手势（设置里开着时），放上来的窗口铺满整块屏、按窗口换档、放大字号
    case touch
    /// 桌面：和一块普通的显示器一样，左边缘一根打开资源库的小竖条，窗口挪过来居中、可以好几个，大小、字号、档位不动
    case desktop

    public var id: Self { self }
}
