// CrossDesk 日志里 Snug 认的几句。日志在 ~/Library/Logs/CrossDesk/crossdesk.log（spdlog，5MB 滚动，留 3 份旧的），
// 一行：[yyyy-MM-dd HH:mm:ss.SSS] [crossdesk] [级别] [源文件:行] 内容，时间是本机的本地时间，自己那句 Logger initialized 不带源文件。
// Snug 判在场不看日志（看电源断言，见 CrossDeskRemote）；日志拿来推算 CrossDesk 选得到哪几块屏（CrossDeskSlots）和自检（CrossDeskCheck）
import Foundation
import SnugCore

package struct CrossDeskLogLine: Equatable, Sendable {
    package enum Event: Equatable, Sendable {
        /// 一个 CrossDesk 实例写的第一句：实例的边界
        case started
        /// 登记的一块屏。每登记一遍（启动时、1.7.8 起空闲时屏幕变了）从 index=0 起每块一句，远程中不登记
        case displayFound(index: Int, display: DisplayID, name: String)
        /// 建了「共享桌面」的电源断言：开始被远程
        case sharingBegan
        /// 放了这条断言：最后一台断开后的下一拍
        case sharingEnded
        /// 最后一台控制端断开
        case lastControllerLeft
        /// 开始推某一格时，这格记的屏不在了，改推了别的屏（同一序号的那块；抓屏自动恢复时也这样）
        case displayRemapped(slot: Int, display: DisplayID)
    }

    /// 原样的时间戳（本地时间）
    package var stamp: Substring
    package var event: Event

    /// 认的几句的固定开头：自检拿它们去 CrossDesk 的程序里找，找不到就是改了写法
    package static let started = "Logger initialized"
    package static let displayFound = "macOS display discovered: index="
    package static let sharingBegan = "Requested display and system idle-sleep inhibition for screen sharing"
    package static let sharingEnded = "Released screen sharing power inhibitors"
    package static let lastControllerLeft = "Last remote controller disconnected;"
    package static let displayRemapped = "macOS display mapping refreshed: slot="
    package static let phrases = [started, displayFound, sharingBegan, sharingEnded, lastControllerLeft, displayRemapped]

    /// 认不出的行（别的句子、没写完的半行、别的 logger）为 nil
    package init?(_ line: Substring) {
        guard line.first == "[", let close = line.firstIndex(of: "]") else { return nil }
        let stamp = line[line.index(after: line.startIndex)..<close]
        guard stamp.utf8.count == 23 else { return nil }
        var message = line[line.index(after: close)...]
        let logger = " [crossdesk] ["
        guard message.hasPrefix(logger) else { return nil }
        message = message.dropFirst(logger.count)
        guard let levelEnd = message.range(of: "] ") else { return nil }
        message = message[levelEnd.upperBound...]
        if message.first == "[", let sourceEnd = message.range(of: "] ") { message = message[sourceEnd.upperBound...] }
        guard let event = Self.event(message) else { return nil }
        self.stamp = stamp
        self.event = event
    }

    /// 时间戳按 timeZone 读成时刻。夏令时回拨的那一小时有两个读法，取前一个：只影响自检里的对照
    package func date(in timeZone: TimeZone = .current) -> Date? { Self.date(stamp: stamp, in: timeZone) }

    /// 任意一行（认不认得这句都行）的时刻；不是以时间戳开头的行（多行报错的续行）为 nil
    package static func date(ofLine line: Substring, in timeZone: TimeZone = .current) -> Date? {
        guard line.first == "[", let close = line.firstIndex(of: "]") else { return nil }
        return date(stamp: line[line.index(after: line.startIndex)..<close], in: timeZone)
    }

    private static func date(stamp: Substring, in timeZone: TimeZone) -> Date? {
        let digits = stamp.split(whereSeparator: { "- :.".contains($0) }).compactMap { Int($0) }
        guard stamp.utf8.count == 23, digits.count == 7 else { return nil }
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone
        let parts = DateComponents(year: digits[0], month: digits[1], day: digits[2], hour: digits[3], minute: digits[4], second: digits[5])
        return calendar.date(from: parts).map { $0 + Double(digits[6]) / 1000 }
    }

    /// 最近一遍登记起的那几行：从尾部往前找最近的实例开头或 index=0，找不到（滚动掉了）就是全部
    package static func lastListing(_ lines: [CrossDeskLogLine]) -> ArraySlice<CrossDeskLogLine> {
        lines[(lines.lastIndex { $0.startsListing } ?? lines.startIndex)...]
    }

    /// 新实例或新一遍登记的头一句：格子从这里从头记
    package var startsListing: Bool {
        switch event {
        case .started, .displayFound(index: 0, _, _): true
        default: false
        }
    }

    private static func event(_ message: Substring) -> Event? {
        switch message {
        case started: return .started
        case sharingBegan: return .sharingBegan
        case sharingEnded: return .sharingEnded
        case _ where message.hasPrefix(lastControllerLeft): return .lastControllerLeft
        case _ where message.hasPrefix(displayFound): return display(message.dropFirst(displayFound.count))
        case _ where message.hasPrefix(displayRemapped): return remap(message.dropFirst(displayRemapped.count))
        default: return nil
        }
    }

    /// 「0, display_id=1, name='Built-in Retina Display'」
    private static func display(_ rest: Substring) -> Event? {
        let idKey = ", display_id=", nameKey = ", name='"
        guard let idRange = rest.range(of: idKey), let nameRange = rest.range(of: nameKey, range: idRange.upperBound..<rest.endIndex),
              let index = Int(rest[..<idRange.lowerBound]), let display = DisplayID(rest[idRange.upperBound..<nameRange.lowerBound]),
              nameRange.upperBound < rest.endIndex, rest.last == "'" else { return nil }
        return .displayFound(index: index, display: display, name: String(rest[nameRange.upperBound..<rest.index(before: rest.endIndex)]))
    }

    /// 「0, old_id=27, new_id=1, stream='Display1'」：只要格号和新推的屏
    private static func remap(_ rest: Substring) -> Event? {
        let oldKey = ", old_id=", newKey = ", new_id=", streamKey = ", stream="
        guard let oldRange = rest.range(of: oldKey), let newRange = rest.range(of: newKey, range: oldRange.upperBound..<rest.endIndex),
              let streamRange = rest.range(of: streamKey, range: newRange.upperBound..<rest.endIndex),
              let slot = Int(rest[..<oldRange.lowerBound]), let display = DisplayID(rest[newRange.upperBound..<streamRange.lowerBound]) else { return nil }
        return .displayRemapped(slot: slot, display: display)
    }
}
