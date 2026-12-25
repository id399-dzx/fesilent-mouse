// 触摸模式的屏上 App 资源库共用的小部件：App 图标、「图标 + 标题 + 副标题」一行、行首的 SF Symbol、圆形按钮、胶囊按钮（文字的、带图标的）、
// 再点一下确认的一对键、空状态、小标题分节、卡片下面的一行小字和蓝字链接、一组行的卡片、选中打勾的一行、搜索框和它的清除键、导航栏和它两边的文字按钮、
// 输入框底、卡片底、设置类页面居中的一栏。
// 尺寸、颜色取自设计令牌 TouchTokens
import AppKit
import SwiftUI

struct AppIcon: View {
    let image: NSImage
    let size: CGFloat

    var body: some View {
        Image(nsImage: image).resizable().frame(width: size, height: size)
    }
}

/// 图标 + 标题 + 副标题的一行（App 卡片的头、搜索结果）
struct AppRowLabel: View {
    /// 卡片里这一行的字从哪里起：卡片左边距 + 图标 + 图标和字的间距。行间分隔线、窗口下面字号那一行都从这里起，和字对齐
    static let textInset = TouchTokens.Space.l + TouchTokens.Size.listIcon + TouchTokens.Space.l

    let icon: NSImage
    let title: String
    let subtitle: String
    var subtitleColor = Color.secondary

    var body: some View {
        HStack(spacing: TouchTokens.Space.l) {
            AppIcon(image: icon, size: TouchTokens.Size.listIcon)
            // 字自己撑满剩下的宽，不用 Spacer：Spacer 前还要再隔一个 Space.l，右边有键时名字平白少 16 点
            VStack(alignment: .leading, spacing: TouchTokens.Space.xs) {
                Text(title).font(TouchTokens.Font.headline.font).lineLimit(1)
                Text(subtitle).font(TouchTokens.Font.body.font).foregroundStyle(subtitleColor).lineLimit(1)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .contentShape(Rectangle())
    }
}

/// 设置类页面一行最左边的 SF Symbol（屏幕设置里的模式、两种模式的卡头、调整字号页）：listIcon 宽、强调色
struct RowSymbol: View {
    /// 这种行里字从哪里起：页边距 + 图标 + 图标和字的间距（行里 HStack 的间距用 Space.m）。行间分隔线从这里起，和字对齐
    static let textInset = TouchTokens.Space.margin + TouchTokens.Size.listIcon + TouchTokens.Space.m

    let symbol: String

    var body: some View {
        Image(systemName: symbol)
            .font(TouchTokens.Font.headline.font.weight(.regular))
            .foregroundStyle(TouchTokens.Color.tint)
            .frame(width: TouchTokens.Size.listIcon)
            .accessibilityHidden(true)
    }
}

/// 圆形的图标按钮：字号的 A− / A+（两个字母一看就懂，中间写着级数，不另加字）
struct RoundButton: View {
    let symbol: String
    let label: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(TouchTokens.Font.headline.font)
                .frame(width: TouchTokens.Size.touchTarget, height: TouchTokens.Size.touchTarget)
                .background(TouchTokens.Color.background, in: Circle())
        }
        .buttonStyle(PressableStyle())
        .accessibilityLabel(label)
    }
}

/// 胶囊形的文字按钮：App 卡片上的「置顶 / 已置顶」（图钉加文字，开着时蓝字浅蓝底）、「新窗口」「退出」，确认时的「取消 / 退出」，危险的那个红底白字。
/// 看着 capsule 高，好放进窗口那一行；上下各多算几点，点中的高度仍是 touchTarget
struct PillButton: View {
    let title: String
    /// 字前面的图标（「置顶」的图钉）：没开着时是灰的
    var symbol: String?
    var destructive = false
    /// 开着的开关键（「已置顶」）：蓝字、浅蓝底
    var selected = false
    let action: () -> Void

    var body: some View {
        Button(role: destructive ? .destructive : nil, action: action) {
            HStack(spacing: TouchTokens.Space.xs) {
                if let symbol {
                    Image(systemName: symbol).foregroundStyle(selected ? AnyShapeStyle(TouchTokens.Color.tint) : AnyShapeStyle(.secondary))
                }
                Text(title)
            }
            .font(TouchTokens.Font.body.font.weight(.medium))
            .foregroundStyle(destructive ? Color.white : selected ? TouchTokens.Color.tint : .primary)
            // 键不缩、字不折行：一行放不下时让左边的 App 名截断
            .fixedSize()
            .padding(.horizontal, TouchTokens.Space.margin)
            .frame(height: TouchTokens.Size.capsule)
            .background(destructive ? TouchTokens.Color.danger : selected ? TouchTokens.Color.tintFill : TouchTokens.Color.background, in: Capsule())
            .padding(.vertical, (TouchTokens.Size.touchTarget - TouchTokens.Size.capsule) / 2)
        }
        .buttonStyle(PressableStyle())
    }
}

/// 首页顶栏的胶囊键：左边「‹ App 名」回到屏上的窗口（和 iPhone 左上角回到上一个 App 一样），右边「屏幕设置」。
/// 两个同一种样子、各占一头；看着 capsule 高，点中的高度仍是 touchTarget
struct CapsuleButton: View {
    let symbol: String
    let title: String
    /// 图标和字的间距：返回键的「‹」贴近些
    var spacing = TouchTokens.Space.s
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: spacing) {
                Image(systemName: symbol).accessibilityHidden(true)
                Text(title).lineLimit(1)
            }
            .font(TouchTokens.Font.body.font.weight(.medium))
            .foregroundStyle(TouchTokens.Color.tint)
            .padding(.horizontal, TouchTokens.Space.l)
            .frame(height: TouchTokens.Size.capsule)
            .background(TouchTokens.Color.tintFill, in: Capsule())
            .padding(.vertical, (TouchTokens.Size.touchTarget - TouchTokens.Size.capsule) / 2)
        }
        .buttonStyle(PressableStyle())
    }
}

/// 再点一下确认：「取消」和红色的确认键（退出 App、关窗口，屏幕设置里的退出此屏幕、取消主屏）。两个键都先作废等确认的状态，确认键再做事
struct ConfirmButtons<Value>: View {
    let title: String
    @Binding var confirming: Value?
    let action: () -> Void

    var body: some View {
        HStack(spacing: TouchTokens.Space.s) {
            PillButton(title: "取消") { confirming = nil }
            PillButton(title: title, destructive: true) {
                confirming = nil
                action()
            }
        }
    }
}

/// 空的、正在读取、没找到：symbol 为 nil 时显示加载动画
struct EmptyState: View {
    let symbol: String?
    var title: String?
    let text: String

    var body: some View {
        VStack(spacing: TouchTokens.Space.m) {
            if let symbol {
                Image(systemName: symbol).font(TouchTokens.Font.largeTitle.font).foregroundStyle(.tertiary)
            } else {
                ProgressView()
            }
            if let title { Text(title).font(TouchTokens.Font.headline.font) }
            Text(text).font(TouchTokens.Font.body.font).foregroundStyle(.secondary).multilineTextAlignment(.center)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 48)
    }
}

/// 列表里的一节：小标题 + 内容
struct TitledSection<Content: View>: View {
    let title: String
    @ViewBuilder let content: Content

    init(_ title: String, @ViewBuilder content: () -> Content) {
        self.title = title
        self.content = content()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: TouchTokens.Space.s) {
            Text(title)
                .font(TouchTokens.Font.label.font)
                .foregroundStyle(.secondary)
                .padding(.leading, TouchTokens.Space.xs)
            content
        }
    }
}

/// 卡片下面的一行小字：写明后果、补充说明，和小标题同一个缩进
struct Footnote: View {
    let text: String

    init(_ text: String) {
        self.text = text
    }

    var body: some View {
        Text(text)
            .font(TouchTokens.Font.label.font.weight(.regular))
            .foregroundStyle(.secondary)
            .padding(.horizontal, TouchTokens.Space.xs)
    }
}

/// 卡片下面一行蓝字，点进下一页（「两种模式有什么不同？」）。字离卡片 s，点中的高度从卡片底下算起补到 touchTarget，
/// 下面接着的小标题不用再留上边距
struct FootnoteLink: View {
    let title: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text(title)
                .font(TouchTokens.Font.label.font.weight(.regular))
                .foregroundStyle(TouchTokens.Color.tint)
                .padding(.horizontal, TouchTokens.Space.xs)
                .padding(.top, TouchTokens.Space.s)
                .frame(minHeight: TouchTokens.Size.touchTarget, alignment: .top)
                .contentShape(Rectangle())
        }
        .buttonStyle(PressableStyle())
    }
}

/// 一组行放在一张卡片里，中间用分隔线隔开（分隔线从 dividerInset 起，和标题对齐）
struct ListCard<Item: Identifiable, Row: View>: View {
    let items: [Item]
    let dividerInset: CGFloat
    let row: (Item) -> Row

    init(_ items: [Item], dividerInset: CGFloat = AppRowLabel.textInset, @ViewBuilder row: @escaping (Item) -> Row) {
        self.items = items
        self.dividerInset = dividerInset
        self.row = row
    }

    var body: some View {
        VStack(spacing: 0) {
            ForEach(Array(items.enumerated()), id: \.element.id) { index, item in
                if index > 0 { Divider().padding(.leading, dividerInset) }
                row(item)
            }
        }
        .card()
    }
}

/// 几项里选一项的一行：左边是内容，选中的右边打勾（屏幕设置里的模式、型号、适配远控）
struct CheckRow<Label: View>: View {
    let selected: Bool
    var minHeight: CGFloat = TouchTokens.Size.touchTarget
    let action: () -> Void
    @ViewBuilder let label: Label

    var body: some View {
        Button(action: action) {
            HStack(spacing: TouchTokens.Space.m) {
                label
                Spacer(minLength: TouchTokens.Space.s)
                if selected {
                    Image(systemName: "checkmark").font(TouchTokens.Font.body.font.weight(.semibold)).foregroundStyle(TouchTokens.Color.tint)
                }
            }
            .padding(.horizontal, TouchTokens.Space.margin)
            .frame(minHeight: minHeight)
            .contentShape(Rectangle())
        }
        .buttonStyle(PressableStyle())
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

/// 搜索框的样子（首页上是个按钮，搜索页里是真的输入框）
struct SearchBar<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        HStack(spacing: TouchTokens.Space.s) {
            Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
            content
            Spacer(minLength: 0)
        }
        .font(TouchTokens.Font.body.font)
        .padding(.horizontal, TouchTokens.Space.m)
        .fieldBackground()
    }
}

/// 输入框里的清除键：有字时才出现
struct ClearButton: View {
    @Binding var text: String

    var body: some View {
        if !text.isEmpty {
            Button { text = "" } label: {
                Image(systemName: "xmark.circle.fill").foregroundStyle(.tertiary)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("清除")
        }
    }
}

/// 盖在首页上的页面的导航栏：和 iOS 的一样，标题居中，左右各放一个文字按钮。
/// 只有右边的让开右上角（topTrailingClear），标题仍在整块屏的正中。只有一边时写明 leading: 或 trailing:
struct NavBar<Leading: View, Trailing: View>: View {
    let title: String
    @ViewBuilder let leading: Leading
    @ViewBuilder let trailing: Trailing
    @Environment(\.topTrailingClear) private var topTrailingClear

    var body: some View {
        ZStack {
            Text(title).font(TouchTokens.Font.headline.font)
            HStack {
                leading
                Spacer()
                trailing.padding(.trailing, topTrailingClear)
            }
        }
        .frame(height: TouchTokens.Size.touchTarget)
        .padding(.horizontal, TouchTokens.Space.margin)
        .padding(.top, TouchTokens.Space.m)
    }
}

extension NavBar where Leading == EmptyView {
    init(title: String, @ViewBuilder trailing: () -> Trailing) {
        self.init(title: title, leading: { EmptyView() }, trailing: trailing)
    }
}

extension NavBar where Trailing == EmptyView {
    init(title: String, @ViewBuilder leading: () -> Leading) {
        self.init(title: title, leading: leading, trailing: { EmptyView() })
    }
}

/// 导航栏两边的文字按钮（取消、完成、「‹ 上一页」），点中的范围不小于 touchTarget
struct BarButton: View {
    let title: String
    var bold = false
    /// 左上角回到上一页：字前面带「‹」、靠左
    var back = false
    /// 字在按钮里靠哪边：导航栏右边的靠右（默认），左边的靠左
    var alignment: Alignment = .trailing
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: TouchTokens.Space.xxs) {
                if back {
                    Image(systemName: "chevron.left").font(TouchTokens.Font.headline.font).accessibilityHidden(true)
                }
                Text(title)
            }
            .font(bold ? TouchTokens.Font.body.font.weight(.semibold) : TouchTokens.Font.body.font)
            .foregroundStyle(TouchTokens.Color.tint)
            .frame(minWidth: TouchTokens.Size.touchTarget, minHeight: TouchTokens.Size.touchTarget, alignment: back ? .leading : alignment)
        }
        .buttonStyle(PressableStyle())
    }
}

extension View {
    /// 分组列表的卡片底（iOS 的 secondarySystemGroupedBackground）
    func card() -> some View {
        background(TouchTokens.Color.card, in: RoundedRectangle(cornerRadius: TouchTokens.Radius.card, style: .continuous))
    }

    /// 输入框的底（搜索框、数字框）：48 点高，iOS 的 tertiarySystemFill
    func fieldBackground() -> some View {
        frame(height: 48)
            .background(TouchTokens.Color.fill, in: RoundedRectangle(cornerRadius: TouchTokens.Radius.card, style: .continuous))
    }

    /// 盖在首页上的设置类页面（屏幕设置、两种模式、调整字号）的内容：宽屏上收在中间一栏，两边留页边距
    func readableColumn() -> some View {
        frame(maxWidth: TouchTokens.Size.readableWidth)
            .frame(maxWidth: .infinity)
            .padding(.horizontal, TouchTokens.Space.margin)
            .padding(.top, TouchTokens.Space.s)
            .padding(.bottom, TouchTokens.Space.xxl)
    }
}
