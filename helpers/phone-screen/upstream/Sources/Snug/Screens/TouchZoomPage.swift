// 触摸模式屏上的「调整字号」页：放在屏上的 App 调不了字号时，A− / A+ 那里的两行说明进来（见 TouchAppCard），右上角「完成」回到首页。
// 一种 App 一行：图标、类别、为什么调或不调，名单里的那一类排第一（名单见 ZoomBook.zoomableApps）；
// 最后一行写别的 App 怎么调、默认级数在哪改。宽屏上和屏幕设置一样收在中间一栏
import SnugCore
import SwiftUI

struct TouchZoomPage: View {
    let pages: TouchPages

    private static let reasons = [
        Reason(symbol: "terminal", title: ZoomBook.appKinds, detail: "⌘+ / ⌘− 仅改变字号，还原时按相同级数缩回"),
        Reason(symbol: "safari", title: "浏览器", detail: "缩放按网站记住，会影响同一网站的其他窗口，且无法准确还原"),
        Reason(symbol: "keyboard", title: "其他 App", detail: "⌘+ / ⌘− 在各 App 中作用不一，Snug 不代为发送"),
    ]

    var body: some View {
        VStack(spacing: 0) {
            NavBar(title: "调整字号", trailing: { BarButton(title: "完成", bold: true) { pages.close() } })
            ScrollView {
                VStack(alignment: .leading, spacing: TouchTokens.Space.s) {
                    ListCard(Self.reasons, dividerInset: RowSymbol.textInset) { ReasonRow(reason: $0) }
                    Footnote("浏览器与其他 App 可按 ⌘+ / ⌘− 自行缩放；默认级数在 Mac 的「设置 › 触控」中调整")
                }
                .readableColumn()
            }
            .scrollIndicators(.never)
        }
    }
}

/// 一类 App 为什么调、为什么不调
private struct Reason: Identifiable {
    let symbol: String
    let title: String
    let detail: String
    var id: String { title }
}

/// 和屏幕设置里模式那几行同一种排法：图标 ｜ 类别（加粗）和原因
private struct ReasonRow: View {
    let reason: Reason

    var body: some View {
        HStack(spacing: TouchTokens.Space.m) {
            RowSymbol(symbol: reason.symbol)
            VStack(alignment: .leading, spacing: TouchTokens.Space.xs) {
                Text(reason.title).font(TouchTokens.Font.body.font.weight(.semibold))
                Text(reason.detail)
                    .font(TouchTokens.Font.label.font.weight(.regular))
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, TouchTokens.Space.margin)
        .padding(.vertical, TouchTokens.Space.m)
        .frame(minHeight: TouchTokens.Size.touchTarget + TouchTokens.Space.m)
        .accessibilityElement(children: .combine)
    }
}
