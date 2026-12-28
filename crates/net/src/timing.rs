use std::time::Duration;

/// 断线重试的等待时间，逐次加长。
#[derive(Debug, Default)]
pub struct Backoff {
    failures: u32,
}

impl Backoff {
    /// 下一次重试前该等多久：0.5、1、2、4、8 秒，之后一直 10 秒。
    pub fn next_delay(&mut self) -> Duration {
        let delay = Duration::from_millis(500 << self.failures);
        self.failures = (self.failures + 1).min(5);
        delay.min(Duration::from_secs(10))
    }

    /// 连上以后从头开始。
    pub fn reset(&mut self) {
        self.failures = 0;
    }
}

/// 心跳计数，判断对方是否已经失联。
#[derive(Debug, Default)]
pub struct Heartbeat {
    outstanding: u32,
}

impl Heartbeat {
    /// 每秒发一次心跳前调用；已经连续 3 个心跳没有任何回音时返回 `true`。
    pub fn tick(&mut self) -> bool {
        let lost = self.outstanding >= 3;
        if !lost {
            self.outstanding += 1;
        }
        lost
    }

    /// 收到对端任何消息都调用，重新计数。
    pub fn alive(&mut self) {
        self.outstanding = 0;
    }

    /// 还没有回音的心跳个数。
    pub fn outstanding(&self) -> u32 {
        self.outstanding
    }
}

/// 断线的原因，只用于日志。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisconnectReason {
    HeartbeatTimeout,
    ConnectionLost,
    PeerSuspend,
    PeerShutdown,
    AuthRejected,
    PermissionRevoked,
    VersionMismatch,
}
