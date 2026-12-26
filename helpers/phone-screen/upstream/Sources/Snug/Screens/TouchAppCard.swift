// 「运行中」页的一张 App 卡片：头上是 App（点它同点 Dock 图标；右边「置顶」「新窗口」「退出」），下面是它的各个窗口
// （点一下放上这块屏，右边关掉）。放在这块屏上的那个窗口排第一、标「正在显示」，紧跟一行字号和还原；
// 调不了字号的 App 那里写明原因和自己怎么调，点进「调整字号」页（TouchZoomPage）。
// 退出、关窗口都要再点一下确认，「取消 / 退出」原地换掉原来的键、不跳；同一时刻只有一处在等确认（见 TouchHomeView.Confirm）
import AppKit
import SnugCore
import SwiftUI

struct AppCard: View {
    /// 窗口按要显示的顺序（放在这块屏上的排第一，见 AppCatalog.app(of:)）
    let app: RunningApp
    /// 置顶了：置顶键写「已置顶」、蓝色，再点一下取消
    let pinned: Bool
    let panel: PanelState
    /// 放在这块屏上的那个窗口的图标：跟着屏的类别和方向
    let screenSymbol: String
    @Binding var confirming: TouchHomeView.Confirm?
    let icon: NSImage
    let intents: any TouchIntents
    /// 调不了字号的 App：点那两行说明，进「调整字号」页
    let explainZoom: () -> Void

    private var quitting: Bool { panel.quitting.contains(app.pid) }
    private var askingQuit: Bool { confirming == .quit(app.pid) }
    /// 这个 App 放在这块屏上的窗口
    private var placed: DeskState.Placed? { panel.placed.flatMap { $0.window.key.pid == app.pid ? $0 : nil } }

    var body: some View {
        VStack(spacing: 0) {
            header
            ForEach(app.windows) { window in
                let isPlaced = window.key == placed?.window.key
                Divider().padding(.leading, AppRowLabel.textInset)
                WindowRow(window: window, isPlaced: isPlaced, screenSymbol: screenSymbol, closing: panel.closing.contains(window.key),
                          confirming: $confirming, intents: intents)
                if isPlaced, let placed {
                    PlacedControls(placed: placed, work: panel.work, intents: intents, explainZoom: explainZoom)
                }
            }
            .disabled(quitting)
        }
        .card()
    }

    private var header: some View {
        HStack(spacing: TouchTokens.Space.s) {
            Button { intents.open(app.app) } label: {
                AppRowLabel(icon: icon, title: app.app.name, subtitle: subtitle, subtitleColor: askingQuit ? .red : .secondary)
            }
            .buttonStyle(PressableStyle())
            .disabled(quitting)
            actions
        }
        .padding(.leading, TouchTokens.Space.l)
        .padding(.trailing, TouchTokens.Space.m)
        .padding(.vertical, TouchTokens.Space.m)
    }

    private var subtitle: String {
        if askingQuit { return "退出 \(app.app.name)？" }
        if quitting { return "正在退出" }
        return app.windowSummary
    }

    @ViewBuilder private var actions: some View {
        if quitting {
            ProgressView().controlSize(.small).frame(width: TouchTokens.Size.touchTarget)
        } else if askingQuit {
            ConfirmButtons(title: "退出", confirming: $confirming) { intents.quit(app) }
        } else {
            HStack(spacing: TouchTokens.Space.s) {
                PillButton(title: pinned ? "已置顶" : "置顶", symbol: pinned ? "pin.fill" : "pin", selected: pinned) {
                    intents.setPinned(app.app, !pinned)
                }
                PillButton(title: "新窗口") { intents.newWindow(app) }
                if AppList.canQuit(app.app) {
                    PillButton(title: "退出") { confirming = .quit(app.pid) }
                }
            }
        }
    }
}

/// App 卡片里的一个窗口：点一下放上这块屏，已经在这块屏上的就回到它；右边关掉它
private struct WindowRow: View {
    let window: WindowInfo
    let isPlaced: Bool
    let screenSymbol: String
    let closing: Bool
    @Binding var confirming: TouchHomeView.Confirm?
    let intents: any TouchIntents

    private var askingClose: Bool { confirming == .close(window.key) }

    var body: some View {
        HStack(spacing: TouchTokens.Space.s) {
            Button { isPlaced ? intents.returnToPlaced() : intents.pull(window) } label: {
                HStack(spacing: TouchTokens.Space.l) {
                    Image(systemName: isPlaced ? screenSymbol : "macwindow")
                        .font(TouchTokens.Font.headline.font.weight(.regular))
                        .foregroundStyle(isPlaced ? TouchTokens.Color.tint : .secondary)
                        .frame(width: TouchTokens.Size.listIcon)
                    Text(askingClose ? "关闭此窗口？" : window.displayTitle)
                        .font(TouchTokens.Font.body.font)
                        .foregroundStyle(askingClose ? Color.red : .primary)
                        .lineLimit(1)
                    Spacer(minLength: 0)
                    if !askingClose {
                        if isPlaced { Tag(text: "正在显示", color: TouchTokens.Color.tint) }
                        if window.minimized { Tag(text: "已最小化", color: .secondary) }
                    }
                }
                .frame(maxHeight: .infinity)
                .contentShape(Rectangle())
            }
            .buttonStyle(PressableStyle())
            trailing
        }
        .padding(.leading, TouchTokens.Space.l)
        .padding(.trailing, TouchTokens.Space.m)
        .frame(height: TouchTokens.Size.touchTarget)
        .disabled(closing)
    }

    @ViewBuilder private var trailing: some View {
        if closing {
            HStack(spacing: TouchTokens.Space.s) {
                ProgressView().controlSize(.small)
                Text("正在关闭").font(TouchTokens.Font.label.font).foregroundStyle(.secondary)
            }
        } else if askingClose {
            ConfirmButtons(title: "关闭", confirming: $confirming) { intents.close(window) }
        } else {
            Button { confirming = .close(window.key) } label: {
                Image(systemName: "xmark.circle.fill")
                    .font(TouchTokens.Font.headline.font.weight(.regular))
                    .foregroundStyle(.tertiary)
                    .frame(width: TouchTokens.Size.touchTarget, height: TouchTokens.Size.touchTarget)
            }
            .buttonStyle(PressableStyle())
            .accessibilityLabel("关闭窗口")
        }
    }
}

/// 窗口行右边的小标签：正在显示、已最小化
private struct Tag: View {
    let text: String
    let color: Color

    var body: some View {
        Text(text)
            .font(TouchTokens.Font.label.font)
            .foregroundStyle(color)
            .padding(.horizontal, TouchTokens.Space.s)
            .padding(.vertical, TouchTokens.Space.xxs)
            .background(color.opacity(0.12), in: Capsule())
    }
}

/// 放在这块屏上那个窗口的字号和还原，排在它下面一行、和标题对齐。这个 App 调不了字号时，字号的位置写明原因和自己怎么调
private struct PlacedControls: View {
    let placed: DeskState.Placed
    let work: DeskWork?
    let intents: any TouchIntents
    let explainZoom: () -> Void

    var body: some View {
        HStack(spacing: TouchTokens.Space.m) {
            if placed.zoomable {
                RoundButton(symbol: "textformat.size.smaller", label: "缩小字号") { intents.zoom(by: -1) }
                    .disabled(placed.zoom <= ZoomBook.range.lowerBound)
                Text(zoomText)
                    .font(TouchTokens.Font.body.font.monospacedDigit())
                    .foregroundStyle(.secondary)
                    .frame(minWidth: 72)
                    .contentTransition(.numericText())
                RoundButton(symbol: "textformat.size.larger", label: "放大字号") { intents.zoom(by: 1) }
                    .disabled(placed.zoom >= ZoomBook.range.upperBound)
            } else {
                // 两行整块可点（点中的高度不小于 touchTarget），末尾的「为什么？」是提示
                Button(action: explainZoom) {
                    VStack(alignment: .leading, spacing: TouchTokens.Space.xxs) {
                        Text("字号调整仅支持\(ZoomBook.appKinds)")
                        Text("可在 App 中按 ⌘+ / ⌘− 缩放 ") + Text("为什么？").foregroundStyle(TouchTokens.Color.tint)
                    }
                    .font(TouchTokens.Font.label.font.weight(.regular))
                    .foregroundStyle(.secondary)
                    .frame(minHeight: TouchTokens.Size.touchTarget)
                    .contentShape(Rectangle())
                }
                .buttonStyle(PressableStyle())
            }
            Spacer(minLength: TouchTokens.Space.s)
            Button { intents.putBack() } label: {
                HStack(spacing: TouchTokens.Space.s) {
                    if work == .puttingBack {
                        ProgressView().controlSize(.small)
                    } else {
                        Image(systemName: "arrow.uturn.backward")
                    }
                    Text("还原")
                }
                .font(TouchTokens.Font.body.font.weight(.medium))
                .padding(.horizontal, TouchTokens.Space.margin)
                .frame(height: TouchTokens.Size.touchTarget)
                .background(TouchTokens.Color.background, in: Capsule())
            }
            .buttonStyle(PressableStyle())
        }
        .padding(.leading, AppRowLabel.textInset)
        .padding(.trailing, TouchTokens.Space.m)
        .padding(.bottom, TouchTokens.Space.m)
    }

    private var zoomText: String {
        placed.zoom == 0 ? "默认字号" : "字号 \(placed.zoom > 0 ? "+" : "")\(placed.zoom)"
    }
}
