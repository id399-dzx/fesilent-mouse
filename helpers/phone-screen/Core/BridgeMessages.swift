// 和主程序来往的消息，一行一条 JSON：组件往标准输出写状态，主程序往标准输入写命令。
// 主程序那头在 crates/app/src/phone_screen.rs，改字段两边一起改
import Foundation

public struct StateMessage: Codable, Equatable, Sendable {
    public enum Phase: String, Codable, Sendable { case waiting, connected, reconnecting }
    public enum Screen: String, Codable, Sendable { case off, preparing, ready, failed }

    public private(set) var kind = "state"
    public var trusted: Bool
    public var phase: Phase
    /// 型号，如「iPhone 17 Pro Max」
    public var device: String
    /// 字号默认放大几级
    public var zoom: Int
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

    public init(trusted: Bool, phase: Phase, device: String, zoom: Int, controllers: [String], remote: String?,
                screen: Screen, entering: Bool, watching: Bool, conflict: String?) {
        self.trusted = trusted
        self.phase = phase
        self.device = device
        self.zoom = zoom
        self.controllers = controllers
        self.remote = remote
        self.screen = screen
        self.entering = entering
        self.watching = watching
        self.conflict = conflict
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
    // 上面两种消息只有字符串、数字和开关，编码不会失败
    return (try? encoder.encode(value)).map { String(decoding: $0, as: UTF8.self) } ?? "{}"
}

public enum Command: Equatable, Sendable {
    /// 放回窗口、撤掉屏再退出
    case quit
    /// 请不能一起用的 App 退出
    case quitConflict
    /// 字号默认放大几级
    case setZoom(Int)
    /// 换型号，给的是型号库里的全名（品牌 型号）
    case setDevice(String)

    private struct Line: Decodable {
        let command: String
        let value: Int?
        let model: String?
    }

    /// 不认识的、缺了东西的命令返回 nil：新版主程序多说的话，旧组件不理会就行
    public static func parse(_ line: String) -> Command? {
        guard let line = try? JSONDecoder().decode(Line.self, from: Data(line.utf8)) else { return nil }
        switch line.command {
        case "quit": return .quit
        case "quitConflict": return .quitConflict
        case "setZoom": return line.value.map(Command.setZoom)
        case "setDevice": return line.model.map(Command.setDevice)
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
