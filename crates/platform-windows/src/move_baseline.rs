//! 低级鼠标钩子里「本机物理移动」的位移基准（F-1087）。
//!
//! 非 grab 时钩子用「本次落点 − 上次落点」算位移。自家注入的移动（被对端控制时）
//! 会挪动光标，但旧实现不更新基准：用户轻碰一下本机鼠标，算出的位移就等于对端
//! 这段时间挪动的全部距离，被控端立刻误判「人在本机」并收回控制。

/// 钩子的位移基准：上一次光标落点。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MoveBaseline {
    last: Option<(i32, i32)>,
}

impl MoveBaseline {
    /// 自家注入的移动把光标挪到了 `pt`：下一次本机物理移动从这里算起。
    pub(crate) fn on_injected(&mut self, pt: (i32, i32)) {
        self.last = Some(pt);
    }

    /// 本机物理移动到 `pt`：返回相对上一落点的位移，并更新基准。
    pub(crate) fn on_physical(&mut self, pt: (i32, i32)) -> (f64, f64) {
        let delta = match self.last {
            Some((lx, ly)) => ((pt.0 - lx) as f64, (pt.1 - ly) as f64),
            None => (0.0, 0.0),
        };
        self.last = Some(pt);
        delta
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) fn get(&self) -> Option<(i32, i32)> {
        self.last
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) fn set(&mut self, last: Option<(i32, i32)>) {
        self.last = last;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 注入挪动光标后_本机轻碰只算细微位移() {
        let mut b = MoveBaseline::default();
        assert_eq!(b.on_physical((100, 100)), (0.0, 0.0), "首次无基准");
        // 对端控制期间把光标挪到了 (900, 700)
        b.on_injected((500, 400));
        b.on_injected((900, 700));
        assert_eq!(b.on_physical((901, 700)), (1.0, 0.0), "只算本机那 1 像素");
        assert_eq!(b.on_physical((905, 698)), (4.0, -2.0));
    }
}
