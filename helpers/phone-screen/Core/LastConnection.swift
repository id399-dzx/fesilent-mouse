// 上次手机连进来是什么时候，存在组件自己的目录里
import Foundation
import SnugCore

public struct LastConnection {
    private struct Record: Codable {
        /// Unix 秒
        var at: Int
    }

    private let file: JSONFile<Record>
    private var connected = false
    public private(set) var at: Date?

    public init(_ url: URL) {
        file = JSONFile(url: url)
        at = file.loadOrQuarantine().map { Date(timeIntervalSince1970: TimeInterval($0.at)) }
    }

    /// 每次状态变化都来说一声；从没连着变成连着，才算一次
    public mutating func note(connected isConnected: Bool, now: Date = Date()) {
        defer { connected = isConnected }
        guard isConnected, !connected else { return }
        at = now
        do {
            try file.save(Record(at: Int(now.timeIntervalSince1970)))
        } catch {
            Log.warn("上次连接的时间没存下：\(error)")
        }
    }
}
