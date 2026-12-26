import Foundation
@testable import SnugCore

/// 手机上压着工具栏的画面区域：竖拿上下共 182 点、横拿左右共 154 点，平板不压（数值同 UU 实测，比例的老测试照旧成立）
let toolbarViewport = RemoteViewport(phonePortrait: .init(vertical: 182), phoneLandscape: .init(horizontal: 154))

/// 假的远控：核心的测试不认识任何一家真的远控。甲压工具栏，乙铺满整块屏
let fakeRemote = RemoteIdentity(logName: "甲", displayName: "甲远程", bundleIDs: ["com.example.jia"],
                                injector: InjectedEventSource(executableName: "JiaServer"), viewport: toolbarViewport)
let otherRemote = RemoteIdentity(logName: "乙", displayName: "乙远程", bundleIDs: ["com.example.yi"],
                                 injector: InjectedEventSource(executableName: "YiServer"), viewport: .fullScreen)
/// 适配远控的候选：只有甲，没选过的按甲
let fakeFits = FitRemotes([fakeRemote], fallback: fakeRemote)

/// 在场，认出了这些控制端（可以一个都没认出）
func present(_ names: String..., display: DisplayID? = nil) -> RemoteObservation {
    RemoteObservation(present: true, controllers: names, streamedDisplay: display, evidence: "在场 \(names)")
}

/// 没有在场的证据
let absent = RemoteObservation(present: false, controllers: [], streamedDisplay: nil, evidence: "不在场")

func reading(_ observation: RemoteObservation, from remote: RemoteIdentity = fakeRemote) -> RemoteReading {
    RemoteReading(remote: remote, observation: observation)
}
