// 触摸模式的屏上的「App 资源库」：盖住整块屏（连这块屏上的菜单栏一起），看起来像手机上的原生 App。每块屏一份，只管这块屏。
// 竖屏（宽 < 高）一栏：
//   顶部固定一行：左边「‹ App 名」回到放着的窗口（放着窗口时才有，那一行一直留着，有没有返回键内容都不跳），右边「屏幕设置」；
//   标题和搜索框跟着列表滚走，分段控件「运行中 / 全部」滚到顶就停住、一直看得见，滚回顶部时页眉完整恢复。
//   - 运行中：在跑的 App，窗口挂在各自的 App 下（见 TouchAppCard），按置顶、最近用过排（见 AppList.ordered），露着时不换位置。
//     放着窗口时它的 App 单列在最上面「当前 App」；有置顶的分出「置顶」一组；有这两样之一时其余在「其他 App」
//   - 全部：本机所有 App 的图标网格，按字典序，正在运行的下方有圆点；有置顶时置顶的单列一组在最上面。这一页只陈列，置顶在 App 卡片上点
// 横屏（手机横拿、平板横屏）两栏：高度只有五六百点，左边 App 列表（小标题、搜索、分段控件，有置顶时同样分两组），右边选中 App 的窗口，不用上下来回翻。
// 平板屏右上角约 45 点压着 UU 的圆形菜单按钮（V6），右上角的按钮往左让开（读环境值 topTrailingClear，盖在上面的各页同样）。
// - 搜索：见 TouchSearchPage
// - 屏幕设置：模式、型号、分辨率、取消主屏、退出此屏幕，见 TouchScreenPage；两种模式的对照、型号、分辨率从它进，
//   见 TouchModesPage、TouchModelPage、TouchResolutionPage
// - 正在打开、正在放、正在调整屏幕（换型号、改分辨率）、正在切换模式、正在退出：整屏讲明是哪个 App、哪个窗口、哪台设备；
//   出了问题：页眉里写明出了什么事、怎么办
// 每次回到列表、每次出了问题都从最上面看起。文字只用短词，图标全用 SF Symbols
import AppKit
import SnugCore
import SwiftUI

/// 盖在首页上的页面：搜索、屏幕设置，两种模式的对照、型号、适配远控和分辨率（从屏幕设置进），调整字号（从 App 卡片进）。搜索、型号页有输入框，打开着时列表面板临时接收键盘（见 ScreenWindows），
/// query 是打开着的那一页的搜索词
@MainActor
@Observable
final class TouchPages {
    enum Page {
        case search, screen, modes, zoom, model, fitRemote, resolution
    }

    private(set) var page: Page?
    var query = ""

    var active: Bool { page != nil }
    /// 打开着的页有输入框，要接收键盘
    var needsKeys: Bool { page == .search || page == .model }
    /// 去掉首尾空格的搜索词：只打了空格算没搜
    var trimmedQuery: String { query.trimmingCharacters(in: .whitespaces) }

    func open(_ page: Page) {
        self.page = page
        query = ""
    }

    func close() {
        page = nil
        query = ""
    }
}

struct TouchHomeView: View {
    let screen: ScreenID
    let state: AppState
    let catalog: AppCatalog
    let pages: TouchPages
    let intents: any TouchIntents

    @State private var tab: Tab
    @State private var confirming: Confirm?
    /// 横屏时左栏选中的 App；没选过就跟着放着的窗口、再不然第一个
    @State private var selected: Int32?
    @Environment(\.topTrailingClear) private var topTrailingClear

    /// tab、confirming、selected：渲染样例用
    init(screen: ScreenID, state: AppState, catalog: AppCatalog, pages: TouchPages, intents: any TouchIntents,
         tab: Tab = .running, confirming: Confirm? = nil, selected: Int32? = nil) {
        self.screen = screen
        self.state = state
        self.catalog = catalog
        self.pages = pages
        self.intents = intents
        _tab = State(initialValue: tab)
        _confirming = State(initialValue: confirming)
        _selected = State(initialValue: selected)
    }

    enum Tab: CaseIterable, Identifiable {
        case running, all
        var id: Self { self }
        var title: String { self == .running ? "运行中" : "全部" }
    }

    /// 在等再点一下确认的：退出哪个 App、关哪个窗口。同一时刻只有一个；
    /// 有了别的动作、换了页、收起了列表就作废，防误触要的是连着按两下
    enum Confirm: Equatable {
        case quit(Int32)
        case close(WindowKey)
    }

    private static let top = "top"
    private var panel: PanelState { state.panel(screen) }
    private var config: ScreenConfig? { state.screen(screen) }
    /// 在跑的 App，按这块屏的列表露出时的顺序（见 AppCatalog.running(for:)）
    private var listed: [RunningApp] { catalog.running(for: .touch(screen)) }
    private var pins: [String] { state.config.pinnedApps }
    private func isPinned(_ app: RunningApp) -> Bool { pins.contains(app.app.bundleID) }

    var body: some View {
        GeometryReader { geo in
            ZStack {
                switch pages.page {
                case .search: SearchPage(catalog: catalog, running: listed, search: pages, panel: panel, intents: intents)
                case .screen: TouchScreenPage(screen: screen, state: state, pages: pages, intents: intents)
                case .modes: TouchModesPage(pages: pages)
                case .zoom: TouchZoomPage(pages: pages)
                case .model: TouchModelPage(screen: screen, state: state, pages: pages, intents: intents)
                case .fitRemote: TouchFitRemotePage(screen: screen, state: state, pages: pages, intents: intents)
                case .resolution: TouchResolutionPage(screen: screen, state: state, pages: pages, intents: intents)
                case nil:
                    if geo.size.width > geo.size.height { split(width: geo.size.width) } else { home }
                }
                if let busy = BusyView.Content(panel.work, catalog: catalog, screen: config, size: config.map(state.sizeText(of:))) {
                    BusyView(content: busy).transition(.opacity)
                }
            }
        }
        .animation(.easeOut(duration: MotionTokens.standard), value: panel.work)
        .background(TouchTokens.Color.background)
        .onChange(of: panel.listVisible) { confirming = nil }
        .onChange(of: panel.work) { confirming = nil }
        .onChange(of: tab) { confirming = nil }
        .onChange(of: pages.active) { confirming = nil }
    }

    private var home: some View {
        ScrollViewReader { proxy in
            VStack(spacing: 0) {
                topBar
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0, pinnedViews: [.sectionHeaders]) {
                        header.id(Self.top)
                        SwiftUI.Section {
                            page
                                .padding(.horizontal, TouchTokens.Space.margin)
                                .padding(.top, TouchTokens.Space.xs)
                                .padding(.bottom, TouchTokens.Space.xxl)
                        } header: {
                            TabPicker(selection: $tab)
                                .padding(.horizontal, TouchTokens.Space.margin)
                                .padding(.vertical, TouchTokens.Space.m)
                                .background(TouchTokens.Color.background)
                        }
                    }
                }
                .scrollIndicators(.never)
                .onChange(of: panel.listVisible) { _, visible in
                    if visible { proxy.scrollTo(Self.top, anchor: .top) }
                }
                // 提示在页眉里：翻到下面时出了问题，滚回去让人看见
                .onChange(of: panel.notice) { _, notice in
                    if notice != nil { withAnimation { proxy.scrollTo(Self.top, anchor: .top) } }
                }
            }
        }
        .disabled(panel.work != nil)
    }

    /// 顶部一行一直留着：左边回到放着的窗口（放着窗口时才有），右边「屏幕设置」；有没有返回键，下面的内容都不跳。
    /// App 名太长时截它，「屏幕设置」不截
    private var topBar: some View {
        HStack(spacing: TouchTokens.Space.m) {
            if let placed = panel.placed {
                CapsuleButton(symbol: "chevron.left", title: placed.window.app, spacing: TouchTokens.Space.xs) { intents.returnToPlaced() }
                    .accessibilityLabel("返回 \(placed.window.app)")
            }
            Spacer(minLength: 0)
            CapsuleButton(symbol: config?.symbol ?? "iphone", title: "屏幕设置") { pages.open(.screen) }
                .layoutPriority(1)
                .padding(.trailing, topTrailingClear)
        }
        .frame(height: TouchTokens.Size.touchTarget)
        .padding(.horizontal, TouchTokens.Space.margin)
        .padding(.top, TouchTokens.Space.m)
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: TouchTokens.Space.m) {
            Text("App").font(TouchTokens.Font.largeTitle.font)
            Button { pages.open(.search) } label: {
                SearchBar { Text("搜索 App").foregroundStyle(.secondary) }
            }
            .buttonStyle(PressableStyle())
            if let notice = panel.notice { NoticeBanner(notice: notice, intents: intents) }
        }
        .padding(.horizontal, TouchTokens.Space.margin)
        .padding(.top, TouchTokens.Space.xs)
    }

    @ViewBuilder private var page: some View {
        switch tab {
        case .running: runningPage
        case .all: AllApps(catalog: catalog, pins: pins, quitting: panel.quitting, intents: intents)
        }
    }

    private var runningPage: some View {
        VStack(alignment: .leading, spacing: TouchTokens.Space.xxl) {
            if let placed = panel.placed {
                TitledSection("当前 App") { appCard(catalog.app(of: placed.window)) }
            }
            // 当前 App 置顶了也只在「当前 App」里，不重复
            let others = listed.filter { $0.pid != panel.placed?.window.key.pid }
            let pinned = others.filter(isPinned)
            let rest = others.filter { !isPinned($0) }
            if !catalog.loaded {
                EmptyState(symbol: nil, text: "正在读取")
            } else if others.isEmpty {
                if panel.placed == nil { EmptyState(symbol: "square.grid.2x2", text: "没有正在运行的 App") }
            } else if panel.placed != nil || !pinned.isEmpty {
                if !pinned.isEmpty { TitledSection("置顶") { appCards(pinned) } }
                if !rest.isEmpty { TitledSection("其他 App") { appCards(rest) } }
            } else {
                appCards(others)
            }
        }
    }

    private func appCards(_ apps: [RunningApp]) -> some View {
        LazyVStack(spacing: TouchTokens.Space.m) {
            ForEach(apps) { appCard($0) }
        }
    }

    private func appCard(_ app: RunningApp) -> some View {
        AppCard(app: app, pinned: isPinned(app), panel: panel, screenSymbol: config?.symbol ?? "iphone", confirming: $confirming,
                icon: catalog.icon(for: app.app), intents: intents, explainZoom: { pages.open(.zoom) })
    }

    // MARK: 横屏两栏

    /// 左边 App 列表，右边选中 App 的窗口
    private func split(width: CGFloat) -> some View {
        HStack(spacing: 0) {
            sideColumn.frame(width: (config?.device.kind ?? .phone).landscapeSidebar(in: width))
            Divider()
            VStack(alignment: .leading, spacing: 0) {
                topBar
                ScrollView {
                    VStack(alignment: .leading, spacing: TouchTokens.Space.m) {
                        if let notice = panel.notice { NoticeBanner(notice: notice, intents: intents) }
                        detail
                    }
                    .padding(.horizontal, TouchTokens.Space.margin)
                    .padding(.vertical, TouchTokens.Space.m)
                }
                .scrollIndicators(.never)
            }
        }
        .disabled(panel.work != nil)
        .onChange(of: panel.listVisible) { _, visible in if visible { selected = nil } }
    }

    private var sideColumn: some View {
        VStack(alignment: .leading, spacing: TouchTokens.Space.m) {
            Text("App").font(TouchTokens.Font.headline.font.weight(.bold))
            Button { pages.open(.search) } label: {
                SearchBar { Text("搜索 App").foregroundStyle(.secondary) }
            }
            .buttonStyle(PressableStyle())
            TabPicker(selection: $tab)
            ScrollView {
                LazyVStack(alignment: .leading, spacing: TouchTokens.Space.xs) {
                    switch tab {
                    case .running:
                        sideGroups(pinned: listed.filter(isPinned), others: listed.filter { !isPinned($0) }) { sideRow(running: $0) }
                    case .all:
                        let split = AppList.splitPinned(catalog.installed, pins: pins)
                        sideGroups(pinned: split.pinned, others: split.others) { sideRow(installed: $0.app) }
                    }
                }
            }
            .scrollIndicators(.never)
            .overlay {
                if !catalog.loaded || (tab == .all && catalog.installed.isEmpty) {
                    EmptyState(symbol: nil, text: "正在读取")
                } else if tab == .running, listed.isEmpty {
                    EmptyState(symbol: "square.grid.2x2", text: "没有正在运行的 App")
                }
            }
        }
        .padding(.horizontal, TouchTokens.Space.margin)
        .padding(.top, TouchTokens.Space.margin)
    }

    /// 左栏的列表：有置顶时分「置顶」「其他 App」两组，组名是小字；没有时不分组
    @ViewBuilder
    private func sideGroups<Item: Identifiable, Row: View>(pinned: [Item], others: [Item], @ViewBuilder row: @escaping (Item) -> Row) -> some View {
        if pinned.isEmpty {
            ForEach(others) { row($0) }
        } else {
            sideCaption("置顶")
            ForEach(pinned) { row($0) }
            if !others.isEmpty {
                sideCaption("其他 App")
                ForEach(others) { row($0) }
            }
        }
    }

    private func sideCaption(_ title: String) -> some View {
        Text(title)
            .font(TouchTokens.Font.caption.font)
            .foregroundStyle(.secondary)
            .padding(.horizontal, TouchTokens.Space.m)
            .padding(.top, TouchTokens.Space.s)
            .accessibilityAddTraits(.isHeader)
    }

    /// 选中的 App：没选过就是放着的窗口的 App，再不然第一个
    private var shown: RunningApp? {
        let pid = selected ?? panel.placed?.window.key.pid
        if let pid, let app = listed.first(where: { $0.pid == pid }) { return app }
        if let placed = panel.placed { return catalog.app(of: placed.window) }
        return listed.first
    }

    private func sideRow(running app: RunningApp) -> some View {
        Button { selected = app.pid } label: {
            sideLabel(icon: catalog.icon(for: app.app), title: app.app.name, subtitle: app.windowSummary, chosen: shown?.pid == app.pid)
        }
        .buttonStyle(PressableStyle())
        .disabled(panel.quitting.contains(app.pid))
    }

    /// 全部 App：在跑的选中看窗口，没在跑的点了就打开
    private func sideRow(installed app: AppInfo) -> some View {
        let running = catalog.running(app)
        return Button {
            if let running { selected = running.pid } else { intents.open(app) }
        } label: {
            sideLabel(icon: catalog.icon(for: app), title: app.name, subtitle: running.map { "运行中 · \($0.windowSummary)" },
                      chosen: running != nil && shown?.pid == running?.pid)
        }
        .buttonStyle(PressableStyle())
    }

    private func sideLabel(icon: NSImage, title: String, subtitle: String?, chosen: Bool) -> some View {
        HStack(spacing: TouchTokens.Space.m) {
            AppIcon(image: icon, size: TouchTokens.Size.listIcon * 0.75)
            VStack(alignment: .leading, spacing: TouchTokens.Space.xxs) {
                Text(title).font(TouchTokens.Font.label.font).lineLimit(1)
                if let subtitle { Text(subtitle).font(TouchTokens.Font.caption.font).foregroundStyle(.secondary).lineLimit(1) }
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, TouchTokens.Space.m)
        .frame(minHeight: TouchTokens.Size.touchTarget)
        .background(chosen ? TouchTokens.Color.tintFill : .clear, in: RoundedRectangle(cornerRadius: TouchTokens.Radius.control, style: .continuous))
        .contentShape(Rectangle())
    }

    @ViewBuilder private var detail: some View {
        if let app = shown {
            // 放着窗口的 App：那个窗口排第一（见 AppCatalog.app(of:)）
            appCard(panel.placed.flatMap { $0.window.key.pid == app.pid ? catalog.app(of: $0.window) : nil } ?? app)
            Text("轻点窗口，即可在此屏幕上铺满显示").font(TouchTokens.Font.caption.font).foregroundStyle(.secondary)
                .padding(.horizontal, TouchTokens.Space.xs)
        } else if catalog.loaded {
            EmptyState(symbol: "square.grid.2x2", text: "没有正在运行的 App")
        }
    }
}


// MARK: 页眉

/// 分段控件：和 iOS 的一样，选中的那段浮起来
private struct TabPicker: View {
    @Binding var selection: TouchHomeView.Tab

    var body: some View {
        HStack(spacing: 0) {
            ForEach(TouchHomeView.Tab.allCases) { tab in
                Button { selection = tab } label: {
                    Text(tab.title)
                        .font(TouchTokens.Font.label.font.weight(selection == tab ? .semibold : .medium))
                        .frame(maxWidth: .infinity)
                        .frame(height: 38)
                        .background {
                            if selection == tab {
                                RoundedRectangle(cornerRadius: 9, style: .continuous)
                                    .fill(TouchTokens.Color.segment)
                                    .shadow(color: .black.opacity(0.12), radius: 4, y: 2)
                            }
                        }
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
        .padding(3)
        .background(TouchTokens.Color.fill, in: RoundedRectangle(cornerRadius: TouchTokens.Radius.card, style: .continuous))
        .animation(.easeOut(duration: MotionTokens.fast), value: selection)
    }
}

/// 页眉里的一张卡：出了什么事、怎么办；没退出的 App 给「稍后 / 强制退出」
private struct NoticeBanner: View {
    let notice: DeskNotice
    let intents: any TouchIntents

    var body: some View {
        let text = notice.text
        HStack(alignment: .firstTextBaseline, spacing: TouchTokens.Space.m) {
            Image(systemName: "exclamationmark.circle.fill").foregroundStyle(.orange)
            VStack(alignment: .leading, spacing: TouchTokens.Space.xs) {
                Text(text.headline).font(TouchTokens.Font.body.font.weight(.semibold))
                if let detail = text.detail {
                    Text(detail).font(TouchTokens.Font.body.font).foregroundStyle(.secondary)
                }
                if case .quitStalled(let app, let pid) = notice {
                    HStack(spacing: TouchTokens.Space.m) {
                        PillButton(title: "稍后") { intents.dismissNotice() }
                        PillButton(title: "强制退出", destructive: true) { intents.forceQuit(pid: pid, app: app) }
                    }
                }
            }
        }
        .font(TouchTokens.Font.body.font)
        .padding(TouchTokens.Space.l)
        .frame(maxWidth: .infinity, alignment: .leading)
        .card()
    }
}

// MARK: 全部

/// 本机所有 App：图标网格，4 列，按字典序；有置顶时置顶的（按置顶先后）单列「置顶」一组在最上面，其余在「其他 App」。
/// 正在运行的下方有圆点，正在退出的点不了
private struct AllApps: View {
    let catalog: AppCatalog
    let pins: [String]
    let quitting: Set<Int32>
    let intents: any TouchIntents

    private static let columns = Array(repeating: GridItem(.flexible(), spacing: 0), count: 4)

    var body: some View {
        if catalog.installed.isEmpty {
            EmptyState(symbol: nil, text: "正在读取")
        } else {
            let split = AppList.splitPinned(catalog.installed, pins: pins)
            if split.pinned.isEmpty {
                grid(split.others)
            } else {
                VStack(alignment: .leading, spacing: TouchTokens.Space.xxl) {
                    TitledSection("置顶") { grid(split.pinned) }
                    if !split.others.isEmpty { TitledSection("其他 App") { grid(split.others) } }
                }
            }
        }
    }

    private func grid(_ apps: [InstalledApp]) -> some View {
        let running = Dictionary(catalog.running.map { ($0.app.bundleID, $0.pid) }, uniquingKeysWith: { first, _ in first })
        return LazyVGrid(columns: Self.columns, spacing: TouchTokens.Space.margin) {
            ForEach(apps) { item in
                let pid = running[item.app.bundleID]
                Button { intents.open(item.app) } label: {
                    VStack(spacing: TouchTokens.Space.s) {
                        AppIcon(image: catalog.icon(for: item.app), size: 72)
                        Text(item.app.name).font(TouchTokens.Font.label.font).lineLimit(1).frame(maxWidth: 116)
                        Circle()
                            .fill(.secondary)
                            .frame(width: 6, height: 6)
                            .opacity(pid == nil ? 0 : 1)
                            .padding(.top, -TouchTokens.Space.xs)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(PressableStyle())
                .disabled(pid.map(quitting.contains) ?? false)
            }
        }
    }
}

// MARK: 正在打开、正在放、正在调整屏幕、正在切换模式、正在退出

/// 整屏讲明正在打开哪个 App、放哪个窗口、按哪台设备调整屏幕（换型号、改分辨率）、正在切换模式、正在退出此屏幕。窗口挪好列表就收起，失败了回到列表、顶部写明原因
private struct BusyView: View {
    struct Content: Equatable {
        enum Art: Equatable {
            case icon(NSImage)
            case symbol(String)
        }

        let art: Art
        let title: String
        let subtitle: String?
        let status: String

        @MainActor
        init?(_ work: DeskWork?, catalog: AppCatalog, screen: ScreenConfig?, size: String?) {
            switch work {
            case .opening(let app):
                (art, title, subtitle, status) = (.icon(catalog.icon(for: app)), app.name, nil, "正在打开")
            case .placing(let window):
                (art, title, subtitle, status) = (.icon(catalog.icon(for: window)), window.app,
                                                  window.title.isEmpty ? nil : window.title, "正在打开")
            case .reshaping:
                (art, title, subtitle, status) = (.symbol(screen?.symbol ?? "iphone"), screen?.device.displayName ?? "",
                                                  size, "正在调整屏幕")
            case .switching(let behavior):
                (art, title, subtitle, status) = (.symbol(behavior.symbol), "\(behavior.title)模式", screen?.name, "正在切换")
            case .dismissing:
                (art, title, subtitle, status) = (.symbol("rectangle.portrait.and.arrow.forward"), screen?.name ?? "", nil, "正在退出")
            default:
                return nil
            }
        }
    }

    let content: Content

    var body: some View {
        VStack(spacing: TouchTokens.Space.l) {
            switch content.art {
            case .icon(let image):
                AppIcon(image: image, size: TouchTokens.Size.listIcon * 2)
            case .symbol(let name):
                Image(systemName: name)
                    .font(.system(size: TouchTokens.Size.listIcon * 1.5, weight: .light))
                    .foregroundStyle(.secondary)
                    .frame(width: TouchTokens.Size.listIcon * 2, height: TouchTokens.Size.listIcon * 2)
                    .accessibilityHidden(true)
            }
            VStack(spacing: TouchTokens.Space.xs) {
                Text(content.title).font(TouchTokens.Font.headline.font).lineLimit(1)
                if let subtitle = content.subtitle {
                    Text(subtitle).font(TouchTokens.Font.body.font).foregroundStyle(.secondary).lineLimit(1)
                }
            }
            VStack(spacing: TouchTokens.Space.s) {
                ProgressView()
                Text(content.status).font(TouchTokens.Font.label.font).foregroundStyle(.secondary)
            }
            .padding(.top, TouchTokens.Space.l)
        }
        .padding(.horizontal, TouchTokens.Space.section)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(TouchTokens.Color.background)
    }
}
