// 上次手机连进来是什么时候、用的哪家远控，存在组件自己的目录里
import Foundation
import SnugCore

public struct LastConnection {
    private struct Record: Codable {
        /// Unix 秒
        var at: Int
        /// 哪家远控（界面上的名字）。旧版没记
        var remote: String?
    }

    private let file: JSONFile<Record>
    private var connected = false
    public private(set) var at: Date?
    public private(set) var remote: String?

    public init(_ url: URL) {
        file = JSONFile(url: url)
        let record = file.loadOrQuarantine()
        at = record.map { Date(timeIntervalSince1970: TimeInterval($0.at)) }
        remote = record?.remote
    }

    /// 每次状态变化都来说一声；从没连着变成连着，才算一次。中途换了一家只改名字
    public mutating func note(connected isConnected: Bool, remote name: String?, now: Date = Date()) {
        defer { connected = isConnected }
        guard isConnected else { return }
        let changed = name != nil && name != remote
        guard !connected || changed else { return }
        if !connected { at = now }
        remote = name ?? remote
        do {
            try file.save(Record(at: Int((at ?? now).timeIntervalSince1970), remote: remote))
        } catch {
            Log.warn("上次连接没存下：\(error)")
        }
    }
}
