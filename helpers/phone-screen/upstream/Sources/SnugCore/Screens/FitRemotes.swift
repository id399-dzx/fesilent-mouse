// 「适配远控」的候选：每块手机、平板屏的比例按选的那一项的画面区域算（ScreenPlan）。
// 没选过的屏按 fallback 那家，单独写明、不借登记顺序：登记顺序管归属（两家同时在场时归谁）和界面列的顺序，调它不该动老用户的比例

/// 「适配远控」里的一项
public enum FitChoice: Equatable, Identifiable, Sendable {
    /// 贴合这一家的画面区域
    case remote(RemoteIdentity)
    /// 铺满整屏：按型号的原生比例，不给任何一家留边。远控的工具栏隐藏了，或用的是没接入的远控时选它（#95）；
    /// 工具栏还在时会挡住一部分屏，所以不当默认
    case fullScreen

    /// 存进配置的值（ScreenConfig.fitRemote）：远控是它的日志名，契约测试守着各家不和「铺满整屏」重名
    public var id: String {
        switch self {
        case .remote(let remote): remote.logName
        case .fullScreen: "full-screen"
        }
    }

    public var viewport: RemoteViewport {
        switch self {
        case .remote(let remote): remote.viewport
        case .fullScreen: .fullScreen
        }
    }
}

public struct FitRemotes: Sendable {
    /// 能选的各项，界面按这个顺序列：登记的各家，最后是铺满整屏
    public let choices: [FitChoice]
    /// 没选过、或选的那家不再登记（降级、移除）时按的那家
    public let fallback: RemoteIdentity

    public init(_ remotes: [RemoteIdentity], fallback: RemoteIdentity) {
        choices = remotes.map(FitChoice.remote) + [.fullScreen]
        self.fallback = fallback
    }

    /// 这块屏选的那一项
    public func choice(for screen: ScreenConfig) -> FitChoice {
        choices.first { $0.id == screen.fitRemote } ?? .remote(fallback)
    }
}
