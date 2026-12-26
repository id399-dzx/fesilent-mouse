import CoreGraphics
import Foundation
import RemoteUU
import SnugCore
import Testing

/// 随 App 发的机型库（唯一的数据源）
private let bundled = URL(fileURLWithPath: #filePath)
    .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    .deletingLastPathComponent().appendingPathComponent("Assets/device-models.json")

/// 2.14 的比例算法（UU 的工具栏写死在核心里的那版），只拿来对照：老用户没选过适配远控（按 UU）时必须逐位一样。
/// 档位的高是 width × ratio 四舍五入，差一个 ulp 碰上 .5 就差 1 点，所以比的是比例本身。
/// 上限用现在的（当时是 2:1，#95 放开），因此变长的几款在 longerThanLegacy 里点名
private func legacyRatio(_ screen: DeviceScreen, _ kind: DeviceKind, _ orientation: Orientation) -> Double {
    let short = Double(screen.width), long = Double(screen.height)
    let native = screen.usesNativeAspectRatio == true
    switch (kind, orientation) {
    case (.phone, .portrait):
        let points = screen.points.map(Double.init) ?? 400
        return (long / short - (native ? 0 : 2 * 91) / points).clamped(to: ScreenFit.portraitRatios)
    case (.phone, .landscape):
        let points = screen.points.map(Double.init) ?? 400
        return (points / (long * points / short - (native ? 0 : 82 + 72))).clamped(to: ScreenFit.landscapeRatios)
    case (.tablet, .portrait): return (long / short).clamped(to: ScreenFit.portraitRatios)
    case (.tablet, .landscape): return (short / long).clamped(to: ScreenFit.landscapeRatios)
    case (.computer, _): return 0
    }
}

private extension Double {
    func clamped(to range: ClosedRange<Double>) -> Double { Swift.min(Swift.max(self, range.lowerBound), range.upperBound) }
}

@Suite("UU远程 的画面区域")
struct UUViewportTests {
    private func fit(_ screen: DeviceScreen, _ kind: DeviceKind, _ orientation: Orientation) -> ScreenFit {
        ScreenFit(device: screen, kind: kind, orientation: orientation, viewport: UURemote.viewport)
    }

    @Test("设计尺寸 540×950 就是 17 Pro Max 竖拿时 UU 的画面区域：面板按它设计，默认适配 UU 时面板不变形")
    func designSize() {
        let phone = fit(DeviceChoice.standard.screen, .phone, .portrait)
        #expect(phone.size(width: ScreenFit.designWidth) == ScreenFit.standard.size(width: ScreenFit.designWidth))
    }

    @Test("老用户的横屏、平板照旧：17 Pro Max 横拿 957×525，iPad（第 10 代）竖 661×951、横 952×662")
    func legacySizes() {
        let landscape = fit(DeviceChoice.standard.screen, .phone, .landscape)
        #expect(landscape.size(width: landscape.baseWidth) == CGSize(width: 957, height: 525))
        let ipad = DeviceScreen(width: 1640, height: 2360, points: 820)
        let portrait = fit(ipad, .tablet, .portrait), wide = fit(ipad, .tablet, .landscape)
        #expect(portrait.size(width: portrait.baseWidth) == CGSize(width: 661, height: 951))
        #expect(wide.size(width: wide.baseWidth) == CGSize(width: 952, height: 662))
    }

    @Test("默认适配 UU 时，机型库每款手机、平板横竖的比例和 2.14 逐位一样（每一档的尺寸因此不变）")
    func catalogUnchanged() throws {
        let catalog = try DeviceCatalog(contentsOf: bundled)
        for model in catalog.models where model.kind.isTouch {
            for orientation in Orientation.allCases {
                #expect(fit(model.screen, model.kind, orientation).ratio == legacyRatio(model.screen, model.kind, orientation),
                        "\(model.id) \(orientation)")
            }
        }
    }

    @Test("放开 2:1 上限（#95）后，默认适配 UU 时比 2.14 长的只有三款窄长的折叠屏外屏")
    func longerThanLegacy() throws {
        let catalog = try DeviceCatalog(contentsOf: bundled)
        let longer = catalog.models.filter { $0.kind.isTouch && fit($0.screen, $0.kind, .portrait).ratio > 2 }
        let ratios = Dictionary(uniqueKeysWithValues: longer.map { ($0.id, (fit($0.screen, $0.kind, .portrait).ratio * 1000).rounded() / 1000) })
        #expect(ratios == ["小米 MIX FOLD 外屏": 2.545, "三星 Galaxy Z Fold5 外屏": 2.107, "三星 Galaxy Z Fold4 外屏": 2.107])
    }

    @Test("「最清晰」一档照旧：竖屏是控制端屏幕的宽，横屏按比例从短边换算。夹成正方形的（折叠屏内屏）除外：画面撑满的是另一边，2.14 多算了")
    func sharpestUnchanged() throws {
        let catalog = try DeviceCatalog(contentsOf: bundled)
        for model in catalog.models where model.kind.isTouch {
            for orientation in Orientation.allCases {
                let legacy = legacyRatio(model.screen, model.kind, orientation)
                if legacy == 1 { continue }
                let resolution = try #require(ScreenResolution(device: DeviceChoice(model), orientation: orientation, viewport: UURemote.viewport))
                let across = orientation == .portrait ? model.screen.width : Int((Double(model.screen.width) / legacy).rounded())
                let half = across / 2
                #expect(resolution.sharpest == (resolution.range ~= half && half > resolution.range.lowerBound ? half : nil), "\(model.id) \(orientation)")
            }
        }
    }

    @Test("自己填的比例也一样：手机、平板横竖，一批宽高（含审查找到的 1200×2336、800×1344、1480×1599）")
    func customUnchanged() {
        let samples = [(1200, 2336), (800, 1344), (1480, 1599)]
            + stride(from: 700, through: 1300, by: 37).flatMap { w in stride(from: 1300, through: 2900, by: 53).map { (w, $0) } }
        for (width, height) in samples {
            let screen = DeviceScreen(width: width, height: height)
            for kind in [DeviceKind.phone, .tablet] {
                for orientation in Orientation.allCases {
                    #expect(fit(screen, kind, orientation).ratio == legacyRatio(screen, kind, orientation), "\(kind) \(width)×\(height) \(orientation)")
                }
            }
        }
    }
}
