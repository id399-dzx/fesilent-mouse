// 组件和主程序之间一行一条的消息
import Foundation
import Testing
@testable import PhoneScreenCore

struct BridgeMessageTests {
    private let sample = StateMessage(trusted: true, phase: .connected, device: "iPhone 17 Pro Max", zoom: 4, controllers: ["我的 iPhone"],
                                      remote: "UU远程", screen: .ready, entering: true, watching: true, conflict: nil)

    @Test func 状态写成一行且能读回() throws {
        let line = sample.line
        #expect(!line.contains("\n"))
        let object = try #require(try JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any])
        #expect(object["kind"] as? String == "state")
        #expect(object["phase"] as? String == "connected")
        #expect(object["screen"] as? String == "ready")
        #expect(object["entering"] as? Bool == true)
        #expect(object["watching"] as? Bool == true)
        #expect(object["device"] as? String == "iPhone 17 Pro Max")
        #expect(try JSONDecoder().decode(StateMessage.self, from: Data(line.utf8)) == sample)
    }

    @Test func 自检结果写成一行() throws {
        let line = CheckMessage(trusted: false, os: "26.6.0", conflict: "Snug", remotes: ["UU远程"]).line
        let object = try #require(try JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any])
        #expect(object["kind"] as? String == "check")
        #expect(object["trusted"] as? Bool == false)
        #expect(object["conflict"] as? String == "Snug")
        #expect(object["remotes"] as? [String] == ["UU远程"])
    }

    @Test func 名字里的换行不会断成两行() {
        var message = sample
        message.controllers = ["第一行\n第二行"]
        #expect(message.line.split(separator: "\n").count == 1)
    }

    @Test(arguments: [
        (#"{"command":"quit"}"#, Command.quit), (#"{"command":"quitConflict"}"#, .quitConflict), (#" {"command":"quit","extra":1} "#, .quit),
        (#"{"command":"setZoom","value":3}"#, .setZoom(3)),
        (#"{"command":"setDevice","model":"华为 Mate 70 Pro"}"#, .setDevice("华为 Mate 70 Pro")),
    ])
    func 认得的命令(line: String, command: Command) {
        #expect(Command.parse(line) == command)
    }

    @Test(arguments: [
        "", "quit", "{}", #"{"command":"explode"}"#, #"{"command":3}"#, "{坏",
        #"{"command":"setZoom"}"#, #"{"command":"setZoom","value":"3"}"#, #"{"command":"setDevice"}"#, #"{"command":"setDevice","value":3}"#,
    ])
    func 不认识的命令忽略(line: String) {
        #expect(Command.parse(line) == nil)
    }

    @Test func 收到的内容按行拆且半行等下一段() {
        var lines = LineBuffer()
        #expect(lines.append(Data(#"{"command":"qu"#.utf8)).isEmpty)
        #expect(lines.append(Data("it\"}\n\n{\"a\":1}\n{".utf8)) == [#"{"command":"quit"}"#, #"{"a":1}"#])
        #expect(lines.append(Data("}\n".utf8)) == ["{}"])
    }

    @Test func 汉字断在两段中间也不会坏() {
        let bytes = Array("手机屏\n".utf8)
        var lines = LineBuffer()
        #expect(lines.append(Data(bytes[0..<4])).isEmpty)
        #expect(lines.append(Data(bytes[4...])) == ["手机屏"])
    }
}
