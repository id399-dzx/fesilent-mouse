// 触摸模式屏上的「屏幕设置」页：首页顶栏右边「屏幕设置」进来，管这一块屏，和 Mac 上设置里这块屏的详情是同一份配置。
// 和 iOS 的设置一样分组：
// - 模式在最上面，选中的打勾；选另一种回到首页，整屏写明「正在切换」，窗口还原后换过去。
//   每种下面一行最短的概括，拿不准时点下面的「两种模式有什么不同？」看对照（见 TouchModesPage）
// - 显示：型号、适配远控、分辨率三行，右边写现在的值，点进去调（见 TouchModelPage、TouchFitRemotePage、TouchResolutionPage；
//   电脑屏没有后两行，原生比例的机型没有适配远控）
// - 最底下单独一组红字「退出此屏幕」，设为主屏的那块上面多一组「取消主屏」，下面一行各写明后果。
//   点了不马上做：那一行原地换成「退出此屏幕？」和「取消 / 退出」，再点一下才做；离开这一页就作废
// 宽屏（平板横屏）上内容收在中间一栏，最宽 readableWidth，行不会拉得太长
import SnugCore
import SwiftUI

struct TouchScreenPage: View {
    let screen: ScreenID
    let state: AppState
    let pages: TouchPages
    let intents: any TouchIntents
    @State private var confirming: Confirm?

    /// 在等再点一下确认的那一行
    enum Confirm {
        case cancelMain, dismiss
    }

    /// confirming：渲染样例用
    init(screen: ScreenID, state: AppState, pages: TouchPages, intents: any TouchIntents, confirming: Confirm? = nil) {
        self.screen = screen
        self.state = state
        self.pages = pages
        self.intents = intents
        _confirming = State(initialValue: confirming)
    }

    private var panel: PanelState { state.panel(screen) }

    var body: some View {
        if let config = state.screen(screen) {
            VStack(spacing: 0) {
                NavBar(title: "屏幕设置", trailing: { BarButton(title: "完成", bold: true) { pages.close() } })
                ScrollView {
                    content(config).readableColumn()
                }
                .scrollIndicators(.never)
            }
            .onChange(of: panel.work) { confirming = nil }
        } else {
            Color.clear.onAppear { pages.close() }
        }
    }

    private func content(_ config: ScreenConfig) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            TitledSection("模式") { BehaviorList(current: ScreenPlan.behavior(of: config), choose: use) }
                .padding(.top, TouchTokens.Space.s)
            FootnoteLink(title: "两种模式有什么不同？") { pages.open(.modes) }
            TitledSection("显示") {
                VStack(spacing: 0) {
                    LinkRow(title: "型号", value: config.device.displayName) { pages.open(.model) }
                    if ScreenPlan.adaptsToRemote(config) {
                        Divider().padding(.leading, TouchTokens.Space.margin)
                        LinkRow(title: "适配远控", value: state.fitRemotes.choice(for: config).title) { pages.open(.fitRemote) }
                    }
                    if state.resolution(of: config) != nil {
                        Divider().padding(.leading, TouchTokens.Space.margin)
                        LinkRow(title: "分辨率", value: state.resolutionText(of: config)) { pages.open(.resolution) }
                    }
                }
                .card()
            }
            if state.config.mainScreen == screen {
                action(.cancelMain, title: "取消主屏", tint: TouchTokens.Color.tint, confirm: "确定",
                       note: "主屏幕将改回 Mac，远程结束后移除此屏幕") { intents.cancelMain() }
            }
            action(.dismiss, title: "退出此屏幕", tint: TouchTokens.Color.danger, confirm: "退出", note: "窗口将还原，下次远程连接时恢复此屏幕") {
                pages.close()
                intents.dismissScreen()
            }
        }
    }

    /// 单独一组的一行动作，下面写明后果。点了原地换成「X？」和「取消 / 确认」，行高不变
    private func action(_ kind: Confirm, title: String, tint: Color, confirm: String, note: String,
                        perform: @escaping () -> Void) -> some View {
        VStack(alignment: .leading, spacing: TouchTokens.Space.s) {
            Group {
                if confirming == kind {
                    HStack(spacing: TouchTokens.Space.s) {
                        Text("\(title)？").foregroundStyle(tint).lineLimit(1)
                        Spacer(minLength: 0)
                        ConfirmButtons(title: confirm, confirming: $confirming, action: perform)
                    }
                    .padding(.leading, TouchTokens.Space.margin)
                    .padding(.trailing, TouchTokens.Space.m)
                } else {
                    Button { confirming = kind } label: {
                        Text(title)
                            .foregroundStyle(tint)
                            .frame(maxWidth: .infinity, minHeight: TouchTokens.Size.touchTarget, alignment: .leading)
                            .padding(.horizontal, TouchTokens.Space.margin)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(PressableStyle())
                }
            }
            .font(TouchTokens.Font.body.font)
            .card()
            Footnote(note)
        }
        .padding(.top, TouchTokens.Space.section)
    }

    /// 选中的那种不用再选；选另一种回到首页，整屏写明「正在切换」
    private func use(_ behavior: ScreenBehavior) {
        guard let config = state.screen(screen), behavior != ScreenPlan.behavior(of: config) else { return }
        pages.close()
        intents.setBehavior(behavior)
    }
}

/// 两种模式，选中的打勾：图标、名字、怎么用。分隔线从字起，和 iOS 设置里带图标的行一样
private struct BehaviorList: View {
    let current: ScreenBehavior
    let choose: (ScreenBehavior) -> Void

    var body: some View {
        ListCard(ScreenBehavior.allCases, dividerInset: RowSymbol.textInset) { behavior in
            CheckRow(selected: behavior == current, minHeight: TouchTokens.Size.touchTarget + TouchTokens.Space.m) { choose(behavior) } label: {
                RowSymbol(symbol: behavior.symbol)
                VStack(alignment: .leading, spacing: TouchTokens.Space.xs) {
                    Text(behavior.title).font(TouchTokens.Font.body.font)
                    Text(behavior.summary).font(TouchTokens.Font.label.font).foregroundStyle(.secondary).lineLimit(1)
                }
            }
        }
    }
}

/// 点进下一页的一行：左边名字，右边现在的值和「›」。值太长时截它，名字不截
private struct LinkRow: View {
    let title: String
    let value: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: TouchTokens.Space.m) {
                Text(title).layoutPriority(1)
                Spacer(minLength: TouchTokens.Space.m)
                Text(value).foregroundStyle(.secondary).lineLimit(1)
                Image(systemName: "chevron.right").font(TouchTokens.Font.body.font.weight(.semibold)).foregroundStyle(.tertiary)
            }
            .font(TouchTokens.Font.body.font)
            .padding(.horizontal, TouchTokens.Space.margin)
            .frame(minHeight: TouchTokens.Size.touchTarget)
            .contentShape(Rectangle())
        }
        .buttonStyle(PressableStyle())
    }
}
