// ToDesk 的适配器：每拍合成一份观测：会话进程（查进程表）、推流（日志子进程，按此刻的会话进程认）
import Foundation
import RemoteToDesk
import SnugCore
import SnugSystem

@MainActor
package final class ToDeskRemoteAdapter: RemoteAdapter {
    package static let identity = ToDeskRemote.identity
    private let captureLog = CaptureLogWatcher(remote: ToDeskRemote.identity.logName, source: ToDeskRemote.capture, currentProcess: ToDeskHost.sessionPID)

    package init() {}

    package func start() { captureLog.start() }
    package func stop() { captureLog.stop() }

    package func sample(wallClock: Date) -> RemoteObservation {
        ToDeskSignals(sessionRunning: ToDeskHost.sessionPID() != nil, capture: captureLog.sample(at: wallClock)).observation
    }
}
