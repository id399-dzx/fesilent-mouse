// 借帮手进程办事：什么时候算办成、要它走它就得走。用真进程试
import Foundation
import Testing
@testable import PhoneScreenCore

@MainActor
struct HelperLeaseTests {
    private func shell(_ script: String) throws -> HelperLease {
        try HelperLease(URL(fileURLWithPath: "/bin/sh"), ["-c", script])
    }

    @Test(.timeLimit(.minutes(1))) func 说一声才算办成_关掉输入就退出() async throws {
        let helper = try shell("echo ok; exec cat")
        #expect(await helper.started(within: 10))
        #expect(helper.isRunning)
        #expect(await helper.end(patience: 10), "它自己退的，不用强制")
        #expect(!helper.isRunning)
    }

    @Test(.timeLimit(.minutes(1))) func 没说就退出是没办成_不用干等() async throws {
        let helper = try shell("exit 3")
        let began = ProcessInfo.processInfo.systemUptime
        #expect(await !helper.started(within: 30))
        #expect(ProcessInfo.processInfo.systemUptime - began < 10)
        #expect(await helper.end(patience: 1))
    }

    @Test(.timeLimit(.minutes(1))) func 迟迟不说也是没办成() async throws {
        let helper = try shell("exec cat")
        #expect(await !helper.started(within: 0.3))
        await helper.end(patience: 10)
        #expect(!helper.isRunning)
    }

    @Test(.timeLimit(.minutes(1))) func 不肯走的强制结束() async throws {
        let helper = try shell("trap '' TERM; echo ok; while :; do sleep 0.1; done")
        #expect(await helper.started(within: 10))
        #expect(await !helper.end(patience: 0.3))
        #expect(!helper.isRunning)
    }

    @Test(.timeLimit(.minutes(1))) func 别的帮手还在也能让这个走() async throws {
        // 后起的进程要是把前一个的管道也带了过去，前一个就等不到输入断开
        let first = try shell("echo ok; exec cat")
        #expect(await first.started(within: 10))
        let second = try shell("echo ok; exec cat")
        #expect(await second.started(within: 10))
        #expect(await first.end(patience: 10))
        #expect(second.isRunning)
        #expect(await second.end(patience: 10))
    }

    @Test func 镜像命令写出去读回来一样() {
        let order = MirrorOrder(onto: 62, seconds: 6.5, hiding: [1, 3])
        #expect(MirrorOrder(order.arguments) == order)
        #expect(order.arguments.first == "--mirror-onto")
        for bad in [[], ["--mirror-onto"], ["--mirror-onto", "62", "6"], ["--mirror-onto", "62", "x", "1"],
                    ["--mirror-onto", "62", "6", "屏"], ["--mirror-onto", "62", "6", "62"], ["--mirror-onto", "62", "600", "1"], ["--check"]] {
            #expect(MirrorOrder(bad) == nil, "\(bad)")
        }
    }
}
