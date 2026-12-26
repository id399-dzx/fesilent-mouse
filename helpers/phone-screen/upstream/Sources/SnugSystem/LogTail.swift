// 跟着读一份日志新追加的行：每拍看一眼文件，从哪读到哪、怎么拼行由 LogFollower 定，这里只读文件
import Foundation
import SnugCore

public struct LogTail {
    public let url: URL
    private var follower: LogFollower

    /// initialWindow：头一次只读末尾这么多字节，nil 从头读整份（见 LogFollower）
    public init(url: URL, initialWindow: UInt64? = LogFollower.initialWindow) {
        self.url = url
        follower = LogFollower(initialWindow: initialWindow)
    }

    /// 新追加的完整的行；日志还没有、没变为空
    public mutating func poll() throws -> [Substring] {
        guard let attributes = try? FileManager.default.attributesOfItem(atPath: url.path) else { return [] }
        let id = (attributes[.systemFileNumber] as? NSNumber)?.uint64Value
        guard let range = follower.range(file: id, size: (attributes[.size] as? NSNumber)?.uint64Value ?? 0) else { return [] }
        let handle = try FileHandle(forReadingFrom: url)
        defer { try? handle.close() }
        try handle.seek(toOffset: range.lowerBound)
        return follower.lines(from: try handle.read(upToCount: Int(range.count)) ?? Data())
    }
}
