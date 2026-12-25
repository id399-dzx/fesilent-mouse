// 远控适配层的端口：核心只认这几样，不认识具体是哪家远控。每家远控一个适配器（Sources/Remotes），在 App 层登记（Snug/App/Remotes.swift）。
// 适配器每拍交一份中性的观测；连接判定、会话、建屏、手势翻译都在核心，各家共用
import Foundation

/// 一家远控的身份
public struct RemoteIdentity: Equatable, Identifiable, Sendable {
    /// 写进日志和命令行参数的名字（「检测到 UU 连入」）。日志措辞靠它保持不变，自检也按它认
    public let logName: String
    /// 界面上的名字（「在 UU远程 中选择 Snug 的屏」）
    public let displayName: String
    /// 这家远控自己的 App：不出现在 App 资源库里（把遥控器放到 Snug 的屏上没有意义，退了它远程就断了）
    public let bundleIDs: Set<String>
    /// 被远程时注入鼠标事件的进程：手势翻译只接管它发来的
    public let injector: InjectedEventSource
    /// 这家注入的指针事件怎么整理成标准手指输入（手势层，见 TouchNormalizer）；远控发的就是手指的按下、拖动、抬起时直通
    public let normalizer: any TouchNormalizer.Type
    /// 这家什么时候认得新建的屏。不随时认的，设置里给出「提前准备虚拟屏」，让屏在它认屏之前就在
    public let screenDiscovery: ScreenDiscovery
    /// 这家连上时先推 Mac 的主屏：设为主屏的那块，每次连接即进入（界面上讲「设为主屏」时点它的名字）
    public let opensOnMainScreen: Bool
    /// 控制端上把画面铺在哪：屏的「适配远控」选这家时，比例按它算（见 RemoteViewport）。照源码或实测填，各家都要写明
    public let viewport: RemoteViewport

    public init(logName: String, displayName: String, bundleIDs: Set<String>, injector: InjectedEventSource, viewport: RemoteViewport,
                normalizer: any TouchNormalizer.Type = DirectTouch.self, screenDiscovery: ScreenDiscovery = .anytime, opensOnMainScreen: Bool = false) {
        self.logName = logName
        self.displayName = displayName
        self.bundleIDs = bundleIDs
        self.injector = injector
        self.viewport = viewport
        self.normalizer = normalizer
        self.screenDiscovery = screenDiscovery
        self.opensOnMainScreen = opensOnMainScreen
    }

    public var id: String { logName }

    /// 身份按日志名认：各家不重名由契约测试守着。整理是元类型，不能自动合成判等；逐项比的话每加一项能力都要记得补
    public static func == (a: Self, b: Self) -> Bool { a.logName == b.logName }
}

/// 一家远控什么时候认得新建的屏（Snug 的屏都是新建的）
public enum ScreenDiscovery: Equatable, Sendable {
    /// 随时认：加屏、撤屏时它自己重列屏幕
    case anytime
    /// 每次连接时列一次屏：连上以后才建的屏，这次连接选不到，断开重连才有（重连等待期内屏不撤，重连一次就行）
    case perConnection
}

/// 认哪个进程注入的事件：按来源进程的可执行文件名认，本机的触控板、鼠标不是它发的
public struct InjectedEventSource: Equatable, Sendable {
    public let executableName: String

    public init(executableName: String) {
        self.executableName = executableName
    }

    /// executablePath：事件来源进程的可执行文件路径，读不到时为空串
    public func matches(executablePath: String) -> Bool {
        (executablePath as NSString).lastPathComponent == executableName
    }
}

/// 一拍里对一家远控的观测
public struct RemoteObservation: Equatable, Sendable {
    /// 有人在远程的正面证据。读不到、没认出都不算缺席：适配器只在确有证据时报在场
    public var present: Bool
    /// 认出的控制端，按适配器给的顺序。空 = 没认出，不代表没人
    public var controllers: [String]
    /// 此刻在推的屏。nil = 不知道，不代表没在推（AppState.watching 把 nil 当作「在看」）
    public var streamedDisplay: DisplayID?
    /// 写进连入、断开日志的信号快照：排查误判时才知道是哪一路信号在变
    public var evidence: String
    /// 此刻在线、这家远控却选不到的显示器：每次连接时认屏的远控（RemoteIdentity.screenDiscovery）在连着时报，按它这次连接认屏时认到的推算。
    /// 只报在线的（和推算用同一份屏幕快照）：正在撤的屏已经下线，不会被当成选不到。
    /// nil = 不知道（没在运行、读不到）或不用报（远控随时认新屏；每次连接时认屏的没在连着，下次连上就认）
    public var unreachableDisplays: Set<DisplayID>?

    public init(present: Bool, controllers: [String], streamedDisplay: DisplayID?, evidence: String, unreachableDisplays: Set<DisplayID>? = nil) {
        self.present = present
        self.controllers = controllers
        self.streamedDisplay = streamedDisplay
        self.evidence = evidence
        self.unreachableDisplays = unreachableDisplays
    }
}

/// 一家远控这一拍的观测，带上是哪家
public struct RemoteReading: Equatable, Sendable {
    public let remote: RemoteIdentity
    public let observation: RemoteObservation

    public init(remote: RemoteIdentity, observation: RemoteObservation) {
        self.remote = remote
        self.observation = observation
    }

    /// 这几块 Snug 屏里这家远控选不到的：它这次连接认屏之后才建的，重连它才选得到。不知道它选不到哪些时为空
    public func unseen(_ snugDisplays: Set<DisplayID>) -> Set<DisplayID> {
        observation.unreachableDisplays.map { snugDisplays.intersection($0) } ?? []
    }

    /// 该提示「重新连接它才选得到」的那一家（这次远程的那家，owner），和它选不到的 Snug 屏；没有为 nil。
    /// 别家在后台开着、选不到为别人的远程建的屏不算事，远程一结束那些屏就撤了
    public static func blind(_ readings: [RemoteReading], owner: RemoteIdentity?, snugDisplays: Set<DisplayID>) -> (remote: RemoteIdentity, displays: Set<DisplayID>)? {
        guard let owner, let reading = readings.first(where: { $0.remote == owner }) else { return nil }
        let unseen = reading.unseen(snugDisplays)
        return unseen.isEmpty ? nil : (owner, unseen)
    }
}

/// 一家远控的适配器：盯着这家远控在本机留下的痕迹（进程、日志、界面），每拍交一份观测
@MainActor
public protocol RemoteAdapter: AnyObject {
    /// 身份是这家远控的，不是某个实例的：登记处、诊断命令、运行中的适配器都从这里取，只有一份
    static var identity: RemoteIdentity { get }
    init()
    /// App 开始监控时调一次
    func start()
    /// 退出收尾前调一次
    func stop()
    /// 每拍调一次。wallClock 是墙钟（系统日志的时间戳是墙钟）；会话层另用单调时钟
    func sample(wallClock: Date) -> RemoteObservation
}

extension RemoteAdapter {
    public var identity: RemoteIdentity { Self.identity }
}
