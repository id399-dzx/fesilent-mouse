// 组件和主程序之间一行一条的消息
import Foundation
import Testing
@testable import PhoneScreenCore

struct BridgeMessageTests {
    private let settings = PhoneSettings(device: "iPhone 17 Pro Max", zoom: 4,
                                         resolution: .init(width: 540, stops: [[540, 950], [660, 1161]], sharpest: 660),
                                         gestures: true, screenshot: false, recordingAllowed: false, toolbarRoom: nil, dockOff: true)
    private var sample: StateMessage {
        StateMessage(trusted: true, phase: .connected, controllers: ["我的 iPhone"], remote: "UU远程", screen: .ready, entering: true,
                     watching: true, conflict: nil, closing: false, prepared: true, unseen: false, host: .init(name: "UU远程", state: .closed), lastConnected: 1_798_200_000, settings: settings)
    }

    @Test func 状态写成一行且能读回() throws {
        let line = sample.line
        #expect(!line.contains("\n"))
        let object = try #require(try JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any])
        #expect(object["kind"] as? String == "state")
        #expect(object["phase"] as? String == "connected")
        #expect(object["screen"] as? String == "ready")
        #expect(object["entering"] as? Bool == true)
        #expect(object["watching"] as? Bool == true)
        #expect(object["closing"] as? Bool == false)
        #expect(object["prepared"] as? Bool == true)
        #expect(object["unseen"] as? Bool == false)
        #expect((object["host"] as? [String: String]) == ["name": "UU远程", "state": "closed"])
        #expect(object["lastConnected"] as? Int == 1_798_200_000)
        let settings = try #require(object["settings"] as? [String: Any])
        #expect(settings["device"] as? String == "iPhone 17 Pro Max")
        #expect(settings["zoom"] as? Int == 4)
        #expect(settings["dockOff"] as? Bool == true)
        #expect((settings["resolution"] as? [String: Any])?["stops"] as? [[Int]] == [[540, 950], [660, 1161]])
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

    @Test func 只报设置时也写成一行() throws {
        let line = SettingsMessage(settings: settings, lastConnected: nil).line
        #expect(!line.contains("\n"))
        let object = try #require(try JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any])
        #expect(object["kind"] as? String == "settings")
        #expect((object["settings"] as? [String: Any])?["zoom"] as? Int == 4)
    }

    @Test func 名字里的换行不会断成两行() {
        var message = sample
        message.controllers = ["第一行\n第二行"]
        #expect(message.line.split(separator: "\n").count == 1)
    }

    @Test(arguments: [
        (#"{"command":"quit"}"#, Command.quit), (#"{"command":"forceQuitConflict"}"#, .forceQuitConflict), (#" {"command":"quit","extra":1} "#, .quit),
        (#"{"command":"setZoom","value":3}"#, .setZoom(3)),
        (#"{"command":"setDevice","model":"华为 Mate 70 Pro"}"#, .setDevice("华为 Mate 70 Pro")),
        (#"{"command":"setResolution","value":660}"#, .setResolution(660)),
        (#"{"command":"setOption","option":"gestures","on":false}"#, .setOption(.gestures, false)),
        (#"{"command":"setOption","option":"screenshot","on":true}"#, .setOption(.screenshot, true)),
        (#"{"command":"setOption","option":"toolbarRoom","on":true}"#, .setOption(.toolbarRoom, true)),
        (#"{"command":"setOption","option":"dockOff","on":true}"#, .setOption(.dockOff, true)),
        (#"{"command":"openHost"}"#, .openHost), (#"{"command":"allowRecording"}"#, .allowRecording),
    ])
    func 认得的命令(line: String, command: Command) {
        #expect(Command.parse(line) == command)
    }

    @Test(arguments: [
        "", "quit", "{}", #"{"command":"explode"}"#, #"{"command":3}"#, "{坏",
        #"{"command":"setZoom"}"#, #"{"command":"setZoom","value":"3"}"#, #"{"command":"setDevice"}"#, #"{"command":"setDevice","value":3}"#,
        #"{"command":"setResolution"}"#, #"{"command":"setOption","option":"gestures"}"#, #"{"command":"setOption","on":true}"#,
        #"{"command":"setOption","option":"lasers","on":true}"#,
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
