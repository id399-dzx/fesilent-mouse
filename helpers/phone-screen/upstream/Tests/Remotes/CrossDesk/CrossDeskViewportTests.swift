import RemoteCrossDesk
import SnugCore
import Testing

@Suite("CrossDesk 的画面区域")
struct CrossDeskViewportTests {
    @Test("#75：iPhone Air（420×912 点）竖拿适配 CrossDesk，只让开顶上 62 点，不再是按 UU 扣工具栏的 420×730（上下大片黑边）")
    func iPhoneAirPortrait() {
        let iPhoneAir = DeviceScreen(width: 1260, height: 2736, points: 420)
        let fit = ScreenFit(device: iPhoneAir, kind: .phone, orientation: .portrait, viewport: CrossDeskRemote.viewport)
        #expect(abs(fit.ratio - 850.0 / 420) < 1e-9)
    }
}
