// 触摸模式屏上的「适配远控」页：屏幕设置里点「适配远控」进来（见 TouchScreenPage），左上角回到屏幕设置；改的是这一块屏的适配远控。
// 列出登记的远控和「铺满整屏」，现在的那一项打勾；选另一项回到首页，这块屏当场换成按它的画面区域算的比例（整屏写明「正在调整屏幕」）。
// 和设置里这块屏的详情是同一份配置
import SnugCore
import SwiftUI

struct TouchFitRemotePage: View {
    let screen: ScreenID
    let state: AppState
    let pages: TouchPages
    let intents: any TouchIntents

    var body: some View {
        VStack(spacing: 0) {
            NavBar(title: "适配远控", leading: { BarButton(title: "屏幕设置", back: true) { pages.open(.screen) } })
            ScrollView {
                if let config = state.screen(screen) {
                    VStack(alignment: .leading, spacing: TouchTokens.Space.s) {
                        list(current: state.fitRemotes.choice(for: config))
                        Footnote("比例贴合所选远控的画面区域，用它连接时黑边最少。远控的工具栏隐藏后可选「铺满整屏」，未隐藏时工具栏会挡住一部分屏幕")
                    }
                    .readableColumn()
                }
            }
            .scrollIndicators(.never)
        }
    }

    private func list(current: FitChoice) -> some View {
        ListCard(state.fitRemotes.choices, dividerInset: TouchTokens.Space.margin) { choice in
            CheckRow(selected: choice == current) { choose(choice, current: current) } label: {
                Text(choice.title).font(TouchTokens.Font.body.font)
            }
        }
    }

    /// 选中的那一项不用再选；选另一项回到首页，整屏写明「正在调整屏幕」
    private func choose(_ choice: FitChoice, current: FitChoice) {
        guard choice != current else { return }
        pages.close()
        intents.setFitRemote(choice)
    }
}
