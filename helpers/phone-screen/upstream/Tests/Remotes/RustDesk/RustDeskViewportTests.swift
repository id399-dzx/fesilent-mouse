import RemoteRustDesk
import SnugCore
import Testing

@Suite("RustDesk 的画面区域")
struct RustDeskViewportTests {
    @Test("竖拿只让开顶上 62 点：iPhone Air（420×912 点）竖拿适配 RustDesk，比例按 420×850 算")
    func iPhoneAirPortrait() {
        let iPhoneAir = DeviceScreen(width: 1260, height: 2736, points: 420)
        let fit = ScreenFit(device: iPhoneAir, kind: .phone, orientation: .portrait, viewport: RustDeskRemote.viewport)
        #expect(abs(fit.ratio - 850.0 / 420) < 1e-9)
    }
}
