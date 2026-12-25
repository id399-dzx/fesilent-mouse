// 触摸模式屏上的「型号」页：屏幕设置里点「型号」进来（见 TouchScreenPage），左上角回到屏幕设置；改的是这一块屏的型号。
// 只管选型号：顶部搜索，最上面是现在用的那台，下面自己填分辨率或比例，最后按品牌列出机型库（Assets/device-models.json）里
// 这块屏能换的机型（这块屏的类别排前面）。选好型号就回到首页，这块屏当场换成它的比例、分辨率回到默认（换的时候整屏写明「正在调整屏幕」）。
// 和设置里这块屏的详情是同一份配置
import SnugCore
import SwiftUI

struct TouchModelPage: View {
    let screen: ScreenID
    let state: AppState
    @Bindable var pages: TouchPages
    let intents: any TouchIntents

    private var query: String { pages.trimmedQuery }
    private var current: DeviceChoice { state.screen(screen)?.device ?? .standard }
    private var orientation: Orientation { state.screen(screen)?.orientation ?? .portrait }

    var body: some View {
        VStack(spacing: 0) {
            NavBar(title: "型号", leading: { BarButton(title: "屏幕设置", back: true) { pages.open(.screen) } })
            ScrollView {
                VStack(alignment: .leading, spacing: TouchTokens.Space.xxl) {
                    SearchBar {
                        TextField("搜索型号", text: $pages.query).textFieldStyle(.plain)
                        ClearButton(text: $pages.query)
                    }
                    content
                }
                .padding(.horizontal, TouchTokens.Space.margin)
                .padding(.top, TouchTokens.Space.s)
                .padding(.bottom, TouchTokens.Space.xxl)
            }
            .scrollIndicators(.never)
        }
    }

    @ViewBuilder private var content: some View {
        // 只列这块屏能换成的几类（见 DeviceKind.swappableKinds），这块屏的类别排前面
        let kinds = current.kind.swappableKinds
        let found = state.devices.search(query, in: kinds)
        let brands = found.filter { $0.kind == current.kind } + found.filter { $0.kind != current.kind }
        LazyVStack(alignment: .leading, spacing: TouchTokens.Space.xxl) {
            if query.isEmpty {
                TitledSection("当前型号") { CurrentPhone(choice: current, orientation: orientation) }
            }
            if brands.isEmpty {
                if query.isEmpty {
                    EmptyState(symbol: current.kind.symbol(orientation), title: "未读取到机型库", text: "可在下方自定义比例")
                } else {
                    EmptyState(symbol: "magnifyingglass", title: "无结果", text: "没有与「\(query)」相符的型号")
                }
            }
            // 搜不到时也给自定义：列表里没有的设备就靠它（类别沿用这块屏现在的）
            if query.isEmpty || brands.isEmpty {
                TitledSection("自定义") {
                    CustomScreen(current: current, orientation: orientation) { choose(DeviceChoice(model: nil, screen: $0, kind: current.kind)) }
                }
            }
            ForEach(brands) { brand in
                TitledSection(brand.label(mixed: kinds.count > 1)) {
                    ListCard(brand.models, dividerInset: TouchTokens.Space.margin) { model in
                        ModelRow(model: model, orientation: orientation, selected: model.id == current.model) { choose(DeviceChoice(model)) }
                    }
                }
            }
        }
    }

    private func choose(_ device: DeviceChoice) {
        pages.close()
        intents.setDevice(device)
    }
}

/// 现在用的那台：名字、分辨率
private struct CurrentPhone: View {
    let choice: DeviceChoice
    let orientation: Orientation

    var body: some View {
        HStack(spacing: TouchTokens.Space.l) {
            Image(systemName: choice.kind.symbol(orientation))
                .font(TouchTokens.Font.headline.font.weight(.regular))
                .foregroundStyle(TouchTokens.Color.tint)
                .frame(width: TouchTokens.Size.listIcon)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: TouchTokens.Space.xs) {
                Text(choice.displayName).font(TouchTokens.Font.headline.font).lineLimit(1)
                Text(choice.screen.sizeText(in: orientation)).font(TouchTokens.Font.body.font).foregroundStyle(.secondary)
            }
            Spacer(minLength: 0)
        }
        .padding(TouchTokens.Space.l)
        .card()
    }
}

/// 自己填分辨率：宽 × 高，横着填也行，比例也行（见 DeviceScreen.custom）。现在用的是自己填的，就先填上它
private struct CustomScreen: View {
    let current: DeviceChoice
    let orientation: Orientation
    let use: (DeviceScreen) -> Void
    @State private var width = ""
    @State private var height = ""

    private var screen: DeviceScreen? { DeviceScreen.custom(Int(width), Int(height)) }

    var body: some View {
        VStack(alignment: .leading, spacing: TouchTokens.Space.m) {
            HStack(spacing: TouchTokens.Space.m) {
                NumberField(placeholder: "宽", text: $width)
                Text("×").font(TouchTokens.Font.body.font).foregroundStyle(.secondary)
                NumberField(placeholder: "高", text: $height)
                PillButton(title: "使用") { screen.map(use) }
                    .disabled(screen == nil)
            }
            Text(orientation.customHint)
                .font(TouchTokens.Font.label.font)
                .foregroundStyle(.secondary)
        }
        .padding(TouchTokens.Space.l)
        .card()
        .onAppear {
            guard let size = current.customScreen?.dimensions(in: orientation) else { return }
            width = String(size.width)
            height = String(size.height)
        }
    }
}

private struct NumberField: View {
    let placeholder: String
    @Binding var text: String

    var body: some View {
        TextField(placeholder, text: $text)
            .textFieldStyle(.plain)
            .font(TouchTokens.Font.body.font.monospacedDigit())
            .multilineTextAlignment(.center)
            .padding(.horizontal, TouchTokens.Space.m)
            .fieldBackground()
            .onChange(of: text) { _, new in
                let digits = new.filter(\.isASCII).filter(\.isNumber)
                if digits != new { text = digits }
            }
    }
}

/// 机型库里的一台：型号、分辨率，选中的打勾
private struct ModelRow: View {
    let model: DeviceModel
    let orientation: Orientation
    let selected: Bool
    let action: () -> Void

    var body: some View {
        CheckRow(selected: selected, minHeight: TouchTokens.Size.touchTarget + 12, action: action) {
            VStack(alignment: .leading, spacing: TouchTokens.Space.xs) {
                Text(model.name).font(TouchTokens.Font.body.font).lineLimit(1)
                Text(model.screen.sizeText(in: orientation)).font(TouchTokens.Font.label.font).foregroundStyle(.secondary)
            }
        }
    }
}
