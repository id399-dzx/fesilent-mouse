import CoreGraphics
import Foundation
import SnugCore
import SnugSystem
import Testing

/// 本机集成测试。开启台前调度、侧栏里留一个应用窗口，授权运行测试的终端辅助功能后设置环境变量。
@Suite("台前调度下的撤屏清场", .enabled(if: ProcessInfo.processInfo.environment["SNUG_TEST_STAGE_MANAGER"] == "1"))
struct StageManagerTests {
    @Test("缩略图所在区域不清场；窗口实际所在区域读回应用窗口大小")
    func thumbnailAndActualWindow() async throws {
        try #require(AX.isTrusted)
        let service = WindowService()
        let snapshot = await service.snapshot()
        // 取同一窗口的两套实测坐标；只测互不相交且明显缩小的缩略图，不把动画中的轻微偏移当样本。
        for (key, actual) in snapshot {
            guard let thumb = await service.frames(of: key.pid)[key],
                  thumb.width < actual.width / 2, !thumb.intersects(actual) else { continue }
            let inThumbnail = await service.windows(in: thumb)
            let inActual = await service.windows(in: actual)
            #expect(inThumbnail[key] == nil)
            #expect(inActual[key] == actual)
            return
        }
        Issue.record("当前桌面没有可验证的台前调度缩略图")
    }
}
