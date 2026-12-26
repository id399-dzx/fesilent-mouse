// 手机屏组件的入口。主程序（crates/app/src/phone_screen.rs）启动它，关掉它的标准输入就是请它收尾退出。
//   （无参数）                         正常运行
//   --preview-screens                 不等手机连入就把屏建出来（自测）
//   --check                           打印一行 JSON：授权没有、和谁冲突、装了哪些远控。已授权时退出码为 0
//   --settings                        打印一行 JSON：现在的设置。开关关着时主程序拿它显示，只读不写
//   --settings <命令>                 照这条命令（格式和标准输入里的一样）改一项设置，存好再打印。开关关着时主程序这样改
//   --check-remote / --dump-remote    上游自带的远控兼容自检
//   --set-mode / --restore-mode / --turn-on    组件自己拉起的短命帮手（见 LaunchMode）
//   --mirror-onto                     同上，把别的屏临时镜像到手机屏（见 ScreenMirror）
import AppKit
import PhoneScreenCore
import SnugCore
import SnugSystem

let arguments = Array(CommandLine.arguments.dropFirst())
let paths = PhoneScreenPaths.resolve(ProcessInfo.processInfo.environment)

func fail(_ message: String, code: Int32) -> Never {
    FileHandle.standardError.write(Data("\(message)\n".utf8))
    exit(code)
}

/// 帮手进程：做一件事，记一行，用退出码告诉组件成没成
func runAsHelper(_ work: () -> (line: String, ok: Bool)) -> Never {
    Log.setSink(FileLogSink(url: paths.logFile, processTag: "帮手"))
    let (line, ok) = work()
    Log.info(line)
    Log.flush()
    exit(ok ? 0 : 1)
}

if arguments == ["--check"] {
    let message = MainActor.assumeIsolated {
        CheckMessage(trusted: AX.isTrusted, os: systemVersion, conflict: Conflicts.running, remotes: Remotes.installed)
    }
    print(message.line)
    exit(message.trusted ? 0 : 1)
}

/// 改一项设置，存好了才返回
func changeSettings(_ line: String, remotes: FitRemotes) -> AppConfig {
    guard let command = Command.parse(line) else { fail("不认识的命令：\(line)", code: 2) }
    Log.setSink(FileLogSink(url: paths.logFile, processTag: "设置"))
    defer { Log.flush() }
    let devices = Bundle.main.url(forResource: "device-models", withExtension: "json").flatMap { try? DeviceCatalog(contentsOf: $0) }
    do {
        let config = try PhoneScreenConfig.change(paths.config, importing: PhoneScreenPaths.snugConfig) {
            command.change(&$0, devices: devices ?? .empty, remotes: remotes)
        }
        Log.info("手机屏没在运行，另外存一项设置：\(line)")
        return config
    } catch {
        Log.error("设置写不进 \(paths.config.path)：\(error)")
        Log.flush()
        fail("设置写不进 \(paths.config.path)：\(error.localizedDescription)", code: 3)
    }
}

if arguments.first == "--settings", arguments.count <= 2 {
    let message = MainActor.assumeIsolated {
        let last = LastConnection(PhoneScreenPaths.lastConnection(paths))
        let remotes = FitRemotes(following: Hosts.current.likely(connected: nil, last: last.remote)?.remote ?? Remotes.defaultFit)
        let config = arguments.count == 2
            ? changeSettings(arguments[1], remotes: remotes)
            : PhoneScreenConfig.peek(paths.config, importing: PhoneScreenPaths.snugConfig)
        return SettingsMessage(settings: PhoneSettings(config, remotes: remotes, recordingAllowed: CGPreflightScreenCaptureAccess()),
                               lastConnected: last.at.map { Int($0.timeIntervalSince1970) })
    }
    print(message.line)
    exit(0)
}

if arguments.first == MirrorOrder.flag {
    guard let order = MirrorOrder(arguments) else { fail("写错了：\(arguments.joined(separator: " "))", code: 2) }
    runAsHelper { ScreenMirror.run(order) }
}

let mode: LaunchMode
do {
    mode = try LaunchMode.parse(arguments)
} catch {
    fail("\(error)", code: 2)
}

switch mode {
case .dumpRemote(let name):
    exit(MainActor.assumeIsolated { Remotes.dump(name) })
case .checkRemote(let name, let hours):
    exit(MainActor.assumeIsolated { Remotes.check(name, hours: hours) })
case .setMode(let display, let target):
    runAsHelper {
        let outcome = DisplayMode.apply(target, to: display)
        return ("切屏幕 #\(display) 到 \(target)：\(outcome)", outcome == .switched)
    }
case .turnOn(let display):
    runAsHelper {
        let result = Lid.turnOn(display)
        return ("开内建屏 #\(display)：\(result == .success ? "已打开" : "没打开（CGError=\(result.rawValue)）")", result == .success)
    }
case .render, .probeScreens:
    fail("这个组件不带这项功能", code: 2)
case .app, .previewScreens:
    Log.setSink(FileLogSink(url: paths.logFile))
    do {
        let origin = try PhoneScreenConfig.prepare(paths.config, importing: PhoneScreenPaths.snugConfig)
        Log.info("设置：\(origin.title)（\(paths.config.path)）")
    } catch {
        Log.error("设置写不进 \(paths.config.path)：\(error)")
        Log.flush()
        fail("设置写不进 \(paths.config.path)：\(error.localizedDescription)", code: 3)
    }
    let app = NSApplication.shared
    let delegate = MainActor.assumeIsolated { HelperDelegate(paths: paths, preview: mode == .previewScreens) }
    app.delegate = delegate
    app.setActivationPolicy(.accessory)
    app.run()
}

private var systemVersion: String {
    let version = ProcessInfo.processInfo.operatingSystemVersion
    return "\(version.majorVersion).\(version.minorVersion).\(version.patchVersion)"
}

extension PhoneScreenConfig.Origin {
    fileprivate var title: String {
        switch self {
        case .kept: "沿用已有的"
        case .imported: "照搬 Snug 的型号、字号和置顶"
        case .fresh: "没有可照搬的，用默认的"
        }
    }
}
