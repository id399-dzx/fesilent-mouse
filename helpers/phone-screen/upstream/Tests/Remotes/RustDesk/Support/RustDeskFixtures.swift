import CoreGraphics
import Foundation
import RemoteRustDesk
import SnugCore

/// 夹具（出处和格式见 Fixtures/README.md）
enum RustDeskFixtures {
    /// 录下的一段手势：「# 名字」那行之后、下一个「#」之前的事件
    struct Segment {
        var name: String
        var events: [PointerEvent]
    }

    /// 事件录制，按「#」分段；没有分段的整份是一段（名字为空）。滚轮不经过手势层，跳过
    static func recording(_ name: String) throws -> [Segment] {
        let kinds: [Substring: PointerEvent.Kind] = ["move": .move, "Ldown": .leftDown, "Ldrag": .leftDrag, "Lup": .leftUp,
                                                     "Rdown": .rightDown, "Rup": .rightUp]
        var segments = [Segment(name: "", events: [])]
        for line in try text(name, extension: "log").split(separator: "\n") {
            if line.hasPrefix("# ") {
                segments.append(Segment(name: String(line.dropFirst(2)), events: []))
                continue
            }
            let fields = line.split(separator: " ")
            guard fields.count >= 3, let time = Double(fields[0]), let kind = kinds[fields[1]] else { continue }
            let xy = fields[2].dropFirst().dropLast().split(separator: ",").compactMap { Double($0) }
            guard xy.count == 2 else { throw CocoaError(.fileReadCorruptFile) }
            segments[segments.count - 1].events.append(PointerEvent(kind, at: CGPoint(x: xy[0], y: xy[1]), time: time))
        }
        return segments.filter { !$0.events.isEmpty || !$0.name.isEmpty }
    }

    static func log(_ name: String) throws -> [Substring] {
        try text(name, extension: "log").split(separator: "\n")
    }

    private static func text(_ name: String, extension ext: String) throws -> String {
        guard let url = Bundle.module.url(forResource: name, withExtension: ext, subdirectory: "Fixtures") else { throw CocoaError(.fileNoSuchFile) }
        return try String(contentsOf: url, encoding: .utf8)
    }
}

/// 把事件喂给 RustDesk 的整理，记下交出的输入、放过的事件，并按标准语法逐条核对
struct RustDeskRun {
    var touch = RustDeskTouch()
    private(set) var inputs: [TouchInput] = []
    private(set) var ignored: [PointerEvent] = []
    private var grammar = TouchGrammar()
    private(set) var problems: [String] = []

    mutating func feed(_ events: [PointerEvent]) {
        for event in events {
            let n = touch.normalize(event)
            take(n.before, synthesized: true)
            if let current = n.current { take([current], synthesized: false) } else { ignored.append(event) }
        }
    }

    private mutating func take(_ next: [TouchInput], synthesized: Bool) {
        inputs += next
        problems += next.compactMap { grammar.check($0, synthesized: synthesized) }
    }

    var kinds: [TouchInput.Kind] { inputs.map(\.kind) }
}
