import CoreGraphics
import Foundation
import Testing
@testable import SnugCore

@Suite("屏的身份 ScreenSpec")
struct ScreenSpecTests {
    @Test("物理尺寸按像素上限（框住所有档位）、220ppi 折算（不是手机的 460ppi）")
    func millimeters() {
        let mm = phoneSpec.millimeters
        #expect(abs(mm.width - 2160.0 / 220 * 25.4) < 0.001)
        #expect(abs(mm.height - 4320.0 / 220 * 25.4) < 0.001)
    }
}


@Suite("窗口信息")
struct WindowInfoTests {
    private func w(_ id: UInt32, _ app: String) -> WindowInfo {
        WindowInfo(key: WindowKey(pid: 1, id: id), app: app, bundleID: nil, title: "")
    }

    @Test("日志标签：有标题带标题，太长截断")
    func label() {
        #expect(w(1, "Finder").label == "Finder")
        let long = WindowInfo(key: WindowKey(pid: 1, id: 1), app: "Safari", bundleID: nil, title: String(repeating: "长", count: 40))
        #expect(long.label == "Safari「\(String(repeating: "长", count: 30))」")
    }

    @Test("标题去掉看不见的格式字符（网页的隐形水印），组合表情的零宽连接符留着")
    func visibleTitle() {
        #expect(WindowInfo.visibleTitle("\u{200C}\u{200B}\u{2061}\u{FEFF}报销 - Feishu Docs") == "报销 - Feishu Docs")
        #expect(WindowInfo.visibleTitle("\u{200E}README.md\u{200F}") == "README.md")
        #expect(WindowInfo.visibleTitle("家 👨\u{200D}👩\u{200D}👧") == "家 👨\u{200D}👩\u{200D}👧")
    }

    @Test("框对比：2 点以内算对上")
    func matches() {
        let a = CGRect(x: 0, y: 25, width: 540, height: 897)
        #expect(a.matches(CGRect(x: 1, y: 26, width: 541, height: 896)))
        #expect(!a.matches(CGRect(x: 0, y: 25, width: 540, height: 870)))
    }
}

@Suite("字号账本 ZoomBook")
struct ZoomBookTests {
    @Test("名单里的 App 按记住的级数，没记过用默认；名单外一律 0（不乱发 ⌘=）")
    func steps() {
        var book = ZoomBook()
        #expect(book.steps(for: "com.mitchellh.ghostty", in: .phone, default: 2) == 2)
        book.remember(3, for: "com.mitchellh.ghostty", in: .phone)
        #expect(book.steps(for: "com.mitchellh.ghostty", in: .phone, default: 2) == 3)
        #expect(book.steps(for: "com.apple.finder", in: .phone, default: 2) == 0)
        #expect(book.steps(for: nil, in: .phone, default: 2) == 0)
        // 浏览器按网站记缩放、改了收不回来：不调
        #expect(book.steps(for: "com.apple.Safari", in: .phone, default: 2) == 0)
        #expect(book.steps(for: "com.google.Chrome", in: .phone, default: 2) == 0)
    }

    @Test("名单钉住：界面上把这几个 App 写作「终端与代码编辑器」，名单一变就提醒去改界面上的说法")
    func zoomableAppsPinned() {
        let apps: Set = ["com.mitchellh.ghostty", "com.apple.Terminal", "com.googlecode.iterm2",
                         "com.microsoft.VSCode", "com.todesktop.230313mzl4w4u92", "dev.zed.Zed"]
        #expect(Set(ZoomBook.zoomableApps.keys) == apps,
                "字号名单变了：加了别类 App 的话同步改 Snug/UI/DeviceText 的 ZoomBook.appKinds 和调整字号页（TouchZoomPage）的说明，再改这里")
    }

    @Test("手机、平板各记一份：一档记的不影响另一档；清一档只清它，清空的一档返回 false")
    func perGroup() {
        var book = ZoomBook()
        book.remember(3, for: "com.mitchellh.ghostty", in: .phone)
        #expect(book.steps(for: "com.mitchellh.ghostty", in: .tablet, default: 0) == 0)
        book.remember(1, for: "com.mitchellh.ghostty", in: .tablet)
        let cleared = book.forget(.tablet)
        let clearedAgain = book.forget(.tablet)
        #expect(cleared)
        #expect(!clearedAgain)
        #expect(book.steps(for: "com.mitchellh.ghostty", in: .tablet, default: 0) == 0)
        #expect(book.steps(for: "com.mitchellh.ghostty", in: .phone, default: 0) == 3)
    }

    @Test("级数夹在 -4...8")
    func clamped() {
        var book = ZoomBook()
        book.remember(20, for: "com.googlecode.iterm2", in: .phone)
        #expect(book.steps(for: "com.googlecode.iterm2", in: .phone, default: 0) == 8)
        #expect(book.steps(for: "com.apple.Terminal", in: .phone, default: -9) == -4)
    }

    @Test("编码后能读回")
    func roundTrip() throws {
        var book = ZoomBook()
        book.remember(1, for: "dev.zed.Zed", in: .phone)
        book.remember(2, for: "com.mitchellh.ghostty", in: .tablet)
        #expect(try JSONDecoder().decode(ZoomBook.self, from: JSONEncoder().encode(book)) == book)
        #expect(try JSONDecoder().decode(ZoomBook.self, from: JSONEncoder().encode(ZoomBook())) == ZoomBook())
    }

    @Test("2.11 及以前的 zoom.json 只有 remembered 一份：读成手机那一档，平板从默认起；写回时 remembered 仍是手机那一档，旧版降级照读")
    func legacy() throws {
        let old = try JSONDecoder().decode(ZoomBook.self, from: Data(#"{"remembered":{"com.mitchellh.ghostty":3}}"#.utf8))
        #expect(old.steps(for: "com.mitchellh.ghostty", in: .phone, default: 2) == 3)
        #expect(old.steps(for: "com.mitchellh.ghostty", in: .tablet, default: 0) == 0)
        let json = try JSONSerialization.jsonObject(with: JSONEncoder().encode(old)) as? [String: Any]
        #expect(json?["remembered"] as? [String: Int] == ["com.mitchellh.ghostty": 3])
        #expect(json?["tablet"] as? [String: Int] == [:])
    }
}
