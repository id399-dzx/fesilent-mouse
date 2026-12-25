// 同一时间只有一份组件管屏：更新本机、关了又马上打开时，旧的那份还在放回窗口，新的要等它做完
import Foundation
import SnugCore

@MainActor
final class InstanceLock {
    private let descriptor: Int32

    init(url: URL) {
        // O_CLOEXEC：组件拉起的 log、帮手进程不能带着这把锁，不然组件退出了锁还在
        descriptor = open(url.path, O_CREAT | O_RDWR | O_CLOEXEC, 0o644)
        if descriptor < 0 { Log.error("锁文件打不开（\(url.path)，errno=\(errno)）") }
    }

    /// 拿到就一直拿着，进程退出时系统收回
    func acquire() -> Bool {
        // 打不开锁文件时照常开始：最多是交接时两份重叠一会儿，好过一直用不了
        descriptor < 0 || flock(descriptor, LOCK_EX | LOCK_NB) == 0
    }
}
