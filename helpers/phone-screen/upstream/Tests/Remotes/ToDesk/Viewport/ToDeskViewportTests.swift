import RemoteToDesk
import SnugCore
import Testing

@Suite("ToDesk 的画面区域")
struct ToDeskViewportTests {
    @Test("竖拿让开顶上 62 点：iPhone 17 Pro Max（440×956 点）竖拿适配 ToDesk，比例按 440×894 算（12-09 校准屏实测）")
    func iPhone17ProMaxPortrait() {
        let proMax = DeviceScreen(width: 1320, height: 2868, points: 440)
        let fit = ScreenFit(device: proMax, kind: .phone, orientation: .portrait, viewport: ToDeskRemote.viewport)
        #expect(abs(fit.ratio - 894.0 / 440) < 1e-9)
    }

    @Test("横拿让开左侧 62 点：iPhone 17 Pro Max（956×440 点）横拿适配 ToDesk，比例按 894×440 算（12-09 校准屏实测）")
    func iPhone17ProMaxLandscape() {
        let proMax = DeviceScreen(width: 1320, height: 2868, points: 440)
        let fit = ScreenFit(device: proMax, kind: .phone, orientation: .landscape, viewport: ToDeskRemote.viewport)
        #expect(abs(fit.ratio - 440.0 / 894.0) < 1e-9)
    }
}
