// 测试用的空应用：由 AppWatchTests 包成一个只在菜单栏的 App 启动，等着被请退出。
// 测试中途断掉也不会一直留着：一分钟后自己退出
import AppKit

DispatchQueue.main.asyncAfter(deadline: .now() + 60) { exit(0) }
NSApplication.shared.run()
