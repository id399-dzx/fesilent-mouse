// 触摸模式屏上的「两种模式」页：屏幕设置里模式下面的「两种模式有什么不同？」进来，左上角回到屏幕设置。
// 每种一张卡，排法一样：头上是图标、名字和哪些设备默认用它，下面同样几行对照——先写适合怎么用（手指、触控笔，
// 还是键盘、鼠标、触控板），再写窗口、操作、字号上的差别，对着看一眼就分得清（文案见 ScreenBehavior.comparison）。
// 最后一行写切换的代价。宽屏上和屏幕设置一样收在中间一栏
import SnugCore
import SwiftUI

struct TouchModesPage: View {
    let pages: TouchPages

    var body: some View {
        VStack(spacing: 0) {
            NavBar(title: "两种模式", leading: { BarButton(title: "屏幕设置", back: true) { pages.open(.screen) } })
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(Array(ScreenBehavior.allCases.enumerated()), id: \.element) { index, behavior in
                        ModeCard(behavior: behavior).padding(.top, index == 0 ? 0 : TouchTokens.Space.section)
                    }
                    Footnote("可随时切换，即时生效，无需重新连接；切换前，屏幕上的窗口先还原")
                        .padding(.top, TouchTokens.Space.s)
                }
                .readableColumn()
            }
            .scrollIndicators(.never)
        }
    }
}

/// 一种模式：图标、名字、默认用它的设备，下面一项一行，项名都是两个字、自然对齐
private struct ModeCard: View {
    let behavior: ScreenBehavior

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: TouchTokens.Space.m) {
                RowSymbol(symbol: behavior.symbol)
                VStack(alignment: .leading, spacing: TouchTokens.Space.xxs) {
                    Text(behavior.title).font(TouchTokens.Font.headline.font)
                    Text("\(behavior.defaultKinds)默认").font(TouchTokens.Font.label.font.weight(.regular)).foregroundStyle(.secondary)
                }
            }
            .padding(.horizontal, TouchTokens.Space.margin)
            .padding(.vertical, TouchTokens.Space.l)
            ForEach(behavior.comparison, id: \.aspect) { item in
                Divider().padding(.leading, TouchTokens.Space.margin)
                HStack(alignment: .firstTextBaseline, spacing: TouchTokens.Space.l) {
                    Text(item.aspect).font(TouchTokens.Font.label.font).foregroundStyle(.secondary)
                    Text(item.text).font(TouchTokens.Font.body.font).fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, TouchTokens.Space.margin)
                .padding(.vertical, TouchTokens.Space.m)
            }
        }
        .card()
        .accessibilityElement(children: .combine)
    }
}
