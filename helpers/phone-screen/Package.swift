// swift-tools-version: 6.0
// 手机屏组件。upstream/ 是 Snug（MIT）的原样源码，编译前由 scripts/phone-screen.py 打上 snug.patch；
// 目标的划分和依赖照它的 Package.swift，只是去掉了设置窗口用的授权引导库和发版工具。
import PackageDescription

let core = "upstream/Sources"
let tests = "upstream/Tests"

let package = Package(
    name: "PhoneScreen",
    platforms: [.macOS(.v14)],
    products: [
        .executable(name: "fesilent-phone-screen", targets: ["FesilentPhoneScreen"]),
    ],
    targets: [
        .target(name: "SnugCore", path: "\(core)/SnugCore"),
        .target(name: "CGVirtualDisplayBridge", path: "\(core)/CGVirtualDisplayBridge"),
        .target(name: "SnugSystem", dependencies: ["SnugCore", "CGVirtualDisplayBridge"], path: "\(core)/SnugSystem"),
        .target(name: "RemoteUU", dependencies: ["SnugCore"], path: "\(core)/Remotes/UU/Logic"),
        .target(name: "RemoteUUSystem", dependencies: ["RemoteUU", "SnugCore", "SnugSystem"], path: "\(core)/Remotes/UU/System"),
        .target(name: "RemoteCrossDesk", dependencies: ["SnugCore"], path: "\(core)/Remotes/CrossDesk/Logic"),
        .target(name: "RemoteCrossDeskSystem", dependencies: ["RemoteCrossDesk", "SnugCore", "SnugSystem"], path: "\(core)/Remotes/CrossDesk/System"),
        .target(name: "RemoteAskLink", dependencies: ["SnugCore"], path: "\(core)/Remotes/AskLink/Logic"),
        .target(name: "RemoteAskLinkSystem", dependencies: ["RemoteAskLink", "SnugCore", "SnugSystem"], path: "\(core)/Remotes/AskLink/System"),
        .target(name: "RemoteRustDesk", dependencies: ["SnugCore"], path: "\(core)/Remotes/RustDesk/Logic"),
        .target(name: "RemoteRustDeskSystem", dependencies: ["RemoteRustDesk", "SnugCore", "SnugSystem"], path: "\(core)/Remotes/RustDesk/System"),
        .target(name: "RemoteToDesk", dependencies: ["SnugCore"], path: "\(core)/Remotes/ToDesk/Logic"),
        .target(name: "RemoteToDeskSystem", dependencies: ["RemoteToDesk", "SnugCore", "SnugSystem"], path: "\(core)/Remotes/ToDesk/System"),
        .target(name: "Dock", dependencies: ["SnugCore"], path: "\(core)/Dock/Logic"),
        .target(name: "DockSystem", dependencies: ["Dock", "SnugCore"], path: "\(core)/Dock/System"),
        // 我们自己的纯逻辑：导入 Snug 的设置、和主程序来往的消息
        .target(name: "PhoneScreenCore", dependencies: ["SnugCore"], path: "Core"),
        // 组件本体：上游的界面层（内部类型，只能编在同一个模块里）加上我们的启动代码
        .executableTarget(
            name: "FesilentPhoneScreen",
            dependencies: [
                "PhoneScreenCore", "SnugCore", "SnugSystem", "DockSystem",
                "RemoteUUSystem", "RemoteCrossDeskSystem", "RemoteAskLinkSystem", "RemoteRustDeskSystem", "RemoteToDeskSystem",
            ],
            path: ".",
            exclude: [
                "Core", "Tests", "upstream/Tests", "upstream/Assets", "upstream/LICENSE", "upstream/VERSION",
                "upstream/Sources/SnugCore", "upstream/Sources/SnugSystem", "upstream/Sources/CGVirtualDisplayBridge",
                "upstream/Sources/Remotes", "upstream/Sources/Dock", "README.md", "LICENSES.txt", "Info.plist.in",
            ],
            sources: ["Sources", "upstream/Sources/Snug"]
        ),
        .executableTarget(name: "MenuBarStub", path: "Tests/MenuBarStub"),
        .testTarget(name: "PhoneScreenCoreTests", dependencies: [
            "PhoneScreenCore", "SnugCore", "MenuBarStub", "RemoteUU", "RemoteCrossDesk", "RemoteAskLink", "RemoteRustDesk", "RemoteToDesk",
        ], path: "Tests/PhoneScreenCoreTests"),
        .testTarget(name: "SnugCoreTests", dependencies: ["SnugCore"], path: "\(tests)/SnugCoreTests"),
        .testTarget(name: "SnugSystemTests", dependencies: ["SnugSystem", "SnugCore"], path: "\(tests)/SnugSystemTests"),
        .testTarget(name: "DockTests", dependencies: ["Dock", "SnugCore"], path: "\(tests)/Dock"),
        .testTarget(name: "RemoteUUTests", dependencies: ["RemoteUU", "SnugCore"], path: "\(tests)/Remotes/UU", resources: [.copy("Fixtures")]),
        .testTarget(name: "RemoteCrossDeskTests", dependencies: ["RemoteCrossDesk", "SnugCore"], path: "\(tests)/Remotes/CrossDesk", resources: [.copy("Fixtures")]),
        .testTarget(name: "RemoteAskLinkTests", dependencies: ["RemoteAskLink", "SnugCore"], path: "\(tests)/Remotes/AskLink", resources: [.copy("Fixtures")]),
        .testTarget(name: "RemoteRustDeskTests", dependencies: ["RemoteRustDesk", "SnugCore"], path: "\(tests)/Remotes/RustDesk", resources: [.copy("Fixtures")]),
        .testTarget(name: "RemoteToDeskTests", dependencies: ["RemoteToDesk", "SnugCore"], path: "\(tests)/Remotes/ToDesk", resources: [.copy("Fixtures")]),
        .testTarget(name: "RemoteContractTests", dependencies: ["SnugCore", "RemoteUU", "RemoteCrossDesk", "RemoteAskLink", "RemoteRustDesk", "RemoteToDesk"], path: "\(tests)/RemoteContractTests"),
    ]
)
