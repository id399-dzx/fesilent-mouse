//! 穿屏场景矩阵（2026-12-21 复盘 R7）：两台机器的引擎直接互连，按真实平台语义模拟物理鼠标。
//!
//! F-1077 → F-1086 → F-1087 → F-1088 四轮真机返工的共同原因：引擎单测喂的是理想位移，
//! 从没模拟过「光标被屏幕边缘夹住时还在往外推」「被控时对端注入挪动了光标」这类真实输入，
//! 一个修复会悄悄改掉另一个场景。这里把「物理鼠标在哪台 × 谁正在控制谁 × 锁定状态 ×
//! 光标在边缘 / 角落」逐格写成测试；改动穿屏、收回、锁定、落点逻辑时必须全部通过。
//!
//! 平台契约（两端平台层必须满足，见 TECH-REVIEW B-23）：本机物理移动事件的 `dx/dy`
//! 是设备真实位移——光标顶在边上被夹住时仍然非零；`ax/ay` 是移动后光标的真实位置。

#![allow(clippy::unwrap_used)]

use ms_core::control::ControlState;
use ms_core::engine::{BlockedCrossing, EdgeConfig, Engine, EngineOut, Inject};
use ms_core::physical::Monitor;
use ms_platform::{InputEvent, Rect};
use ms_proto::{Edge, Layout, Msg};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Who {
    Mac,
    Win,
}

struct Machine {
    engine: Engine,
    rect: Rect,
    cursor: (f64, f64),
    /// 本机发出的 EnterScreen 次数（检查是否贴边反复进出）。
    enters_sent: usize,
}

impl Machine {
    fn new(rect: Rect, peer: Rect, side: Edge, push: f64, ret: f64) -> Self {
        let mut engine = Engine::new(
            rect,
            peer,
            Layout {
                peer_position: side,
            },
            EdgeConfig {
                threshold: 2.0,
                corner_dead: 10.0,
            },
        );
        engine.set_edge_push(push);
        engine.set_return_push(ret);
        Self {
            engine,
            rect,
            cursor: (rect.w / 2.0, rect.h / 2.0),
            enters_sent: 0,
        }
    }

    fn clamp(&self, x: f64, y: f64) -> (f64, f64) {
        (
            x.clamp(self.rect.x, self.rect.x + self.rect.w - 1.0),
            y.clamp(self.rect.y, self.rect.y + self.rect.h - 1.0),
        )
    }
}

/// Mac（4K 外接屏，约 820×469 mm）在左，Windows 笔记本（302×189 mm）在右：与用户实际
/// 布局一致。两端都按物理尺寸换算——Mac 左边缘只有中段对得上笔记本，偏下处穿过去会被
/// 夹到笔记本的下角（F-1087 的现场）。
struct World {
    mac: Machine,
    win: Machine,
}

fn rect(w: f64, h: f64) -> Rect {
    Rect {
        x: 0.0,
        y: 0.0,
        w,
        h,
    }
}

impl World {
    fn new() -> Self {
        let mac = rect(3840.0, 2160.0);
        let win = rect(2880.0, 1800.0);
        let mac_mm = vec![Monitor {
            rect: mac,
            width_mm: 819.6,
            height_mm: 468.9,
        }];
        let win_mm = vec![Monitor {
            rect: win,
            width_mm: 302.0,
            height_mm: 189.0,
        }];
        let mut w = Self {
            mac: Machine::new(mac, win, Edge::Left, 180.0, 120.0),
            win: Machine::new(win, mac, Edge::Right, 100.0, 60.0),
        };
        w.mac.engine.set_own_physical(mac_mm.clone());
        w.mac.engine.set_peer_physical(win_mm.clone());
        w.win.engine.set_own_physical(win_mm);
        w.win.engine.set_peer_physical(mac_mm);
        w
    }

    fn machine(&mut self, who: Who) -> &mut Machine {
        match who {
            Who::Mac => &mut self.mac,
            Who::Win => &mut self.win,
        }
    }

    fn state(&self, who: Who) -> ControlState {
        match who {
            Who::Mac => self.mac.engine.state(),
            Who::Win => self.win.engine.state(),
        }
    }

    /// 用户在 `who` 这台的物理鼠标上移动 (dx, dy)。
    fn hand(&mut self, who: Who, dx: f64, dy: f64) {
        let m = self.machine(who);
        // 控制对端（grab）时本机光标冻结；否则光标移动并被屏幕边缘夹住。
        if m.engine.state() != ControlState::Remote {
            m.cursor = m.clamp(m.cursor.0 + dx, m.cursor.1 + dy);
        }
        let (ax, ay) = m.cursor;
        let out = m
            .engine
            .feed_local(InputEvent::MouseMove { dx, dy, ax, ay });
        self.apply(who, out, 0);
    }

    /// 连续 `n` 次同样的移动。
    fn hands(&mut self, who: Who, n: usize, dx: f64, dy: f64) {
        for _ in 0..n {
            self.hand(who, dx, dy);
        }
    }

    fn put(&mut self, who: Who, x: f64, y: f64) {
        let m = self.machine(who);
        m.cursor = m.clamp(x, y);
        let (ax, ay) = m.cursor;
        let out = m.engine.feed_local(InputEvent::MouseMove {
            dx: 0.0,
            dy: 0.0,
            ax,
            ay,
        });
        self.apply(who, out, 0);
    }

    fn apply(&mut self, who: Who, out: EngineOut, depth: usize) {
        assert!(depth < 8, "两端消息来回超过 8 层，可能死循环");
        let m = self.machine(who);
        for inj in &out.inject {
            match *inj {
                Inject::MoveTo { x, y } | Inject::WarpTo { x, y } => m.cursor = m.clamp(x, y),
                _ => {}
            }
        }
        m.enters_sent += out
            .to_peer
            .iter()
            .filter(|msg| matches!(msg, Msg::EnterScreen(_)))
            .count();
        let other = match who {
            Who::Mac => Who::Win,
            Who::Win => Who::Mac,
        };
        for msg in out.to_peer {
            let reply = self.machine(other).engine.feed_peer(msg);
            self.apply(other, reply, depth + 1);
        }
    }
}

use ControlState::{Controlled, Local, Remote};

/// 格 1：两边空闲，用 Windows 鼠标正常往右推 → 穿到 Mac。
#[test]
fn 空闲时windows鼠标往右推_穿到mac() {
    let mut w = World::new();
    w.put(Who::Win, 2700.0, 900.0);
    w.hands(Who::Win, 20, 20.0, 0.0);
    assert_eq!((w.state(Who::Win), w.state(Who::Mac)), (Remote, Controlled));
}

/// 格 2：光标已经顶在右边上，再往右推（不靠甩）→ 也要穿过去（F-1088）。
#[test]
fn 光标已顶在边上_继续往外推也能穿() {
    let mut w = World::new();
    w.put(Who::Win, 2879.0, 900.0);
    w.hands(Who::Win, 30, 4.0, 0.0);
    assert_eq!(w.state(Who::Win), Remote, "顶边慢推 120 像素应穿过去");
}

/// 格 3：Mac 鼠标从屏幕偏下处穿到 Windows（落点被夹到角落），再拿起 Windows 鼠标往 Mac
/// 方向推 → 先收回控制，接着穿到 Mac（F-1087 角落死区、F-1088 顶边位移）。
#[test]
fn mac穿到windows后_windows鼠标往mac推能收回并穿过去() {
    let mut w = World::new();
    // 从 Mac 屏幕偏下处穿过去：按物理尺寸已超出笔记本高度，比例被夹到 1。
    w.put(Who::Mac, 5.0, 1800.0);
    w.hands(Who::Mac, 12, -20.0, 0.0);
    assert_eq!((w.state(Who::Mac), w.state(Who::Win)), (Remote, Controlled));
    assert!(
        w.win.cursor.1 < 1800.0 - 10.0,
        "落点 y={} 不应在角落死区",
        w.win.cursor.1
    );
    w.hands(Who::Win, 80, 5.0, 0.0);
    assert_eq!(
        (w.state(Who::Win), w.state(Who::Mac)),
        (Remote, Controlled),
        "Windows 应先收回控制再穿到 Mac"
    );
}

/// 格 4：Mac 鼠标控制 Windows，Windows 鼠标完全没碰 → 控制一直保持，不能被误收回（F-1087）。
#[test]
fn mac控制windows时_不碰windows鼠标就不会被收回() {
    let mut w = World::new();
    w.put(Who::Mac, 5.0, 1000.0);
    w.hands(Who::Mac, 12, -20.0, 0.0);
    assert_eq!(w.state(Who::Mac), Remote);
    for _ in 0..10 {
        w.hands(Who::Mac, 20, -15.0, 6.0);
        w.hands(Who::Mac, 20, 10.0, -6.0);
    }
    assert_eq!((w.state(Who::Mac), w.state(Who::Win)), (Remote, Controlled));
}

/// 格 5：Mac 鼠标控制 Windows 后往回推到 Windows 右边缘 → 回到 Mac，两边都回本机控制。
#[test]
fn mac控制windows后往回推_回到mac() {
    let mut w = World::new();
    w.put(Who::Mac, 5.0, 1000.0);
    w.hands(Who::Mac, 12, -20.0, 0.0);
    assert_eq!(w.state(Who::Mac), Remote);
    w.hands(Who::Mac, 200, 20.0, 0.0);
    assert_eq!((w.state(Who::Mac), w.state(Who::Win)), (Local, Local));
}

/// 格 6：Mac 前台全屏触发自动锁定 → Windows 推过来照样进入（F-1086）。
#[test]
fn mac自动锁定时_windows仍能推进来() {
    let mut w = World::new();
    w.mac.engine.set_auto_lock(true);
    w.put(Who::Win, 2700.0, 900.0);
    w.hands(Who::Win, 20, 20.0, 0.0);
    assert_eq!((w.state(Who::Win), w.state(Who::Mac)), (Remote, Controlled));
}

/// 格 7：Mac 手动锁定 → Windows 被退回一次并得到原因，贴边继续推不会反复进出（F-1086）。
#[test]
fn mac手动锁定时_windows被退回一次且说明原因() {
    let mut w = World::new();
    w.mac.engine.set_local_lock(true);
    w.put(Who::Win, 2700.0, 900.0);
    w.hands(Who::Win, 60, 20.0, 0.0);
    assert_eq!((w.state(Who::Win), w.state(Who::Mac)), (Local, Local));
    assert_eq!(w.win.enters_sent, 1, "被退回后不能贴边反复进出");
    assert_eq!(
        w.win.engine.take_blocked_crossing(),
        Some(BlockedCrossing::PeerRefused)
    );
}

/// 格 8：光标停在边上轻微抖动（桌面震动、传感器漂移）→ 不穿屏（F-1077）。
#[test]
fn 边上轻微抖动_不会误穿() {
    let mut w = World::new();
    w.put(Who::Mac, 0.0, 1000.0);
    // 光标始终在 2 像素边缘带内来回 1 像素（传感器漂移）。
    for _ in 0..400 {
        w.hand(Who::Mac, -1.0, 0.0);
        w.hand(Who::Mac, 1.0, 0.0);
    }
    assert_eq!(w.state(Who::Mac), Local);
}
