// 镜像帮手（--mirror-onto）：把真显示器临时镜像到手机屏上，打一行 ok，等标准输入断开或者到点就退出。
// 镜像只跟着本进程（forAppOnly）：退出、崩溃、被强制结束，系统都会把屏恢复原样，所以这里没有「改回去」这一步。
// 也因此不能由组件自己来做：它要一直活着；上游还实测过，管着虚拟屏的进程自己改屏幕配置，撤屏会拖几十秒
import CoreGraphics
import Foundation
import PhoneScreenCore

enum ScreenMirror {
    static func run(_ order: MirrorOrder) -> (line: String, ok: Bool) {
        let what = "把屏幕 \(order.hidden.map { "#\($0)" }.joined(separator: "、")) 镜像到 #\(order.phone)"
        var config: CGDisplayConfigRef?
        let begin = CGBeginDisplayConfiguration(&config)
        guard begin == .success else { return ("\(what)：开不了头（CGError=\(begin.rawValue)）", false) }
        for display in order.hidden {
            let staged = CGConfigureDisplayMirrorOfDisplay(config, display, order.phone)
            guard staged == .success else {
                CGCancelDisplayConfiguration(config)
                return ("\(what)：#\(display) 不行（CGError=\(staged.rawValue)）", false)
            }
        }
        let done = CGCompleteDisplayConfiguration(config, .forAppOnly)
        guard done == .success else { return ("\(what)：没生效（CGError=\(done.rawValue)）", false) }
        print("ok")
        fflush(stdout)
        let began = ProcessInfo.processInfo.systemUptime
        var input = pollfd(fd: STDIN_FILENO, events: Int16(POLLIN), revents: 0)
        let told = poll(&input, 1, Int32(order.seconds * 1000)) != 0
        let held = String(format: "%.1f", ProcessInfo.processInfo.systemUptime - began)
        return ("\(what)：\(held) 秒后结束（\(told ? "组件叫停" : "到点了")）", true)
    }
}
