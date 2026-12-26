// 和主程序来往的消息，一行一条 JSON：组件往标准输出写状态，主程序往标准输入写命令。
// 主程序那头在 crates/app/src/phone_screen.rs，改字段两边一起改
import Foundation

public struct StateMessage: Codable, Equatable, Sendable {
    public enum Phase: String, Codable, Sendable { case waiting, connected, reconnecting }
    public enum Screen: String, Codable, Sendable { case off, preparing, ready, failed }

    /// 手机靠哪家远控连进来
    public struct Host: Codable, Equatable, Sendable {
        /// 开着、装了没开、没装
        public enum State: String, Codable, Sendable { case running, closed, missing }
        public var name: String
        public var state: State

        public init(name: String, state: State) {
            self.name = name
            self.state = state
        }

        public struct Candidate: Sendable {
            let name: String
            let installed: Bool
            let running: Bool

            public init(name: String, installed: Bool, running: Bool) {
                self.name = name
                self.installed = installed
                self.running = running
            }
        }

        /// 有开着的就是它，不然说装了的，都没装就说排在最前的那家
        public static func pick(_ candidates: [Candidate]) -> Host {
            if let app = candidates.first(where: \.running) { return Host(name: app.name, state: .running) }
            if let app = candidates.first(where: \.installed) { return Host(name: app.name, state: .closed) }
            return Host(name: candidates.first?.name ?? "", state: .missing)
        }
    }

    public private(set) var kind = "state"
    public var trusted: Bool
    public var phase: Phase
    /// 连进来的设备
    public var controllers: [String]
    /// 从哪家远控连进来的
    public var remote: String?
    public var screen: Screen
    /// 屏建好了，正在把画面从主屏带过来（F-1101）
    public var entering: Bool
    /// 手机此刻看的就是手机屏
    public var watching: Bool
    /// 正在运行、不能一起用的 App
    public var conflict: String?
    /// 已经请它退出，还在等；关不掉就是 false
    public var closing: Bool
    public var host: Host
    /// 上次手机连进来的时间（Unix 秒）
    public var lastConnected: Int?
    public var settings: PhoneSettings

    public init(trusted: Bool, phase: Phase, controllers: [String], remote: String?, screen: Screen, entering: Bool, watching: Bool,
                conflict: String?, closing: Bool, host: Host, lastConnected: Int?, settings: PhoneSettings) {
        self.trusted = trusted
        self.phase = phase
        self.controllers = controllers
        self.remote = remote
        self.screen = screen
        self.entering = entering
        self.watching = watching
        self.conflict = conflict
        self.closing = closing
        self.host = host
        self.lastConnected = lastConnected
        self.settings = settings
    }

    public var line: String { jsonLine(self) }
}

/// --settings 的结果：开关关着时，主程序拿它显示现在的设置
public struct SettingsMessage: Encodable, Sendable {
    public private(set) var kind = "settings"
    public var settings: PhoneSettings
    public var lastConnected: Int?

    public init(settings: PhoneSettings, lastConnected: Int?) {
        self.settings = settings
        self.lastConnected = lastConnected
    }

    public var line: String { jsonLine(self) }
}

/// --check 的结果
public struct CheckMessage: Encodable, Sendable {
    public private(set) var kind = "check"
    public var trusted: Bool
    public var os: String
    public var conflict: String?
    /// 装着的远控
    public var remotes: [String]

    public init(trusted: Bool, os: String, conflict: String?, remotes: [String]) {
        self.trusted = trusted
        self.os = os
        self.conflict = conflict
        self.remotes = remotes
    }

    public var line: String { jsonLine(self) }
}

private func jsonLine(_ value: some Encodable) -> String {
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
    // 上面几种消息只有字符串、数字和开关，编码不会失败
    return (try? encoder.encode(value)).map { String(decoding: $0, as: UTF8.self) } ?? "{}"
}

public enum Command: Equatable, Sendable {
    /// 放回窗口、撤掉屏再退出
    case quit
    /// 不能一起用的 App 请不走，用户让强制关闭
    case forceQuitConflict
    /// 字号默认放大几级
    case setZoom(Int)
    /// 换型号，给的是型号库里的全名（品牌 型号）
    case setDevice(String)
    /// 分辨率：基准宽度（点）
    case setResolution(Int)
    case setOption(Option, Bool)
    /// 打开手机要用的远控
    case openHost
    /// 去要截图用的录屏权限
    case allowRecording

    /// 开关，名字和 PhoneSettings 里的一样
    public enum Option: String, Decodable, Sendable { case gestures, screenshot, toolbarRoom, dockOff }

    private struct Line: Decodable {
        let command: String
        let value: Int?
        let model: String?
        let option: String?
        let on: Bool?
    }

    /// 不认识的、缺了东西的命令返回 nil：新版主程序多说的话，旧组件不理会就行
    public static func parse(_ line: String) -> Command? {
        guard let line = try? JSONDecoder().decode(Line.self, from: Data(line.utf8)) else { return nil }
        switch line.command {
        case "quit": return .quit
        case "forceQuitConflict": return .forceQuitConflict
        case "setZoom": return line.value.map(Command.setZoom)
        case "setDevice": return line.model.map(Command.setDevice)
        case "setResolution": return line.value.map(Command.setResolution)
        case "setOption":
            guard let option = line.option.flatMap(Option.init), let on = line.on else { return nil }
            return .setOption(option, on)
        case "openHost": return .openHost
        case "allowRecording": return .allowRecording
        default: return nil
        }
    }
}

/// 把一段一段读到的内容拆成行，不完整的那一行留到下一段
public struct LineBuffer {
    private var pending = Data()

    public init() {}

    public mutating func append(_ data: Data) -> [String] {
        pending.append(data)
        var lines: [String] = []
        while let end = pending.firstIndex(of: 0x0A) {
            let line = String(decoding: pending[pending.startIndex..<end], as: UTF8.self)
            pending.removeSubrange(pending.startIndex...end)
            if !line.isEmpty { lines.append(line) }
        }
        return lines
    }
}
