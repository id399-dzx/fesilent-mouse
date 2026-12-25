// 内核的进程表：按进程号查可执行文件路径（认远控注入的事件），按可执行文件名找进程（每次连接单独起、没有 App 身份的会话进程）。
// 找这类进程不问系统应用列表（NSRunningApplication）：它漏报过还在跑的会话进程（ToDesk，2026-12-09 真机实测）。
// 有 bundle ID 的主程序照旧按 bundle ID 认：同名的进程不止一个时（连连控的 MCP 桥）这里任取其一，分不开
import Darwin
import SnugCore

public enum ProcessTable {
    /// 这个进程的可执行文件路径；进程已退出、读不到为 nil
    static func executablePath(of pid: pid_t) -> String? {
        var buffer = [CChar](repeating: 0, count: Int(MAXPATHLEN))
        let length = Int(proc_pidpath(pid, &buffer, UInt32(buffer.count)))
        guard length > 0 else { return nil }
        return String(decoding: buffer.prefix(length).map { UInt8(bitPattern: $0) }, as: UTF8.self)
    }

    /// 可执行文件名（路径最后一段）是 name 的进程；没有为 nil，有几个时任取其一。
    /// 先按内核记的进程名粗筛（它是可执行文件名截断后的前缀），再按路径确认：全表 1300 个进程扫一遍约 0.6 毫秒，全按路径扫要 2 毫秒
    public static func pid(executableName name: String) -> pid_t? {
        allPIDs().first { pid in
            guard let short = processName(of: pid), name.utf8.starts(with: short),
                  let path = executablePath(of: pid) else { return false }
            return path.split(separator: "/").last.map(String.init) == name
        }
    }

    /// 内核记的进程名：可执行文件名截到 31 字节（2026-12-09 实测 32、40 字节的名字都只回 31 字节），没记时退回截到 15 字节的那份
    private static func processName(of pid: pid_t) -> [UInt8]? {
        var buffer = [CChar](repeating: 0, count: 2 * Int(MAXCOMLEN))
        let length = Int(proc_name(pid, &buffer, UInt32(buffer.count)))
        guard length > 0 else { return nil }
        return buffer.prefix(length).map { UInt8(bitPattern: $0) }
    }

    /// 此刻所有进程的进程号。先问个数再取，两次调用之间新起的进程多留些余量
    private static func allPIDs() -> [pid_t] {
        var pids = [pid_t](repeating: 0, count: Int(max(proc_listallpids(nil, 0), 0)) + 64)
        let filled = proc_listallpids(&pids, Int32(pids.count * MemoryLayout<pid_t>.stride))
        guard filled > 0 else {
            Log.error("读不出进程表（proc_listallpids 返回 \(filled)），按进程名找进程一律找不到")
            return []
        }
        return Array(pids.prefix(Int(filled)))
    }
}
