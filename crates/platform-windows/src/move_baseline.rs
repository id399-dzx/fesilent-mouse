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

    /// F-1088：本机物理移动。钩子里 `pt` 是「当前光标 + 本次位移」，光标此刻还没动，
    /// `cursor` 是 `GetCursorPos` 读到的真实位置。位移按 `pt - cursor` 算：
    /// 光标顶在屏幕边上时 `pt` 越界而光标被夹住，旧算法拿上一次越界的 `pt` 当基准，
    /// 连续往外推的位移互相抵消（≈0）——推不满穿屏蓄力，被控时也推不出「收回」。
    /// 读不到光标时退回旧算法。
    pub(crate) fn on_physical_at(
        &mut self,
        pt: (i32, i32),
        cursor: Option<(i32, i32)>,
    ) -> (f64, f64) {
        match cursor {
            Some((cx, cy)) => {
                self.last = Some(pt);
                ((pt.0 - cx) as f64, (pt.1 - cy) as f64)
            }
            None => self.on_physical(pt),
        }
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

    #[test]
    fn 光标顶在边上继续推_每次都算出朝外的位移() {
        // 屏幕右边缘 x=2879，光标被夹在边上；用户持续往右推，钩子 pt 每次越界一点。
        let mut b = MoveBaseline::default();
        let edge = Some((2879, 900));
        let pushes = [(2885, 900), (2883, 900), (2890, 900), (2884, 900)];
        let total: f64 = pushes.iter().map(|&pt| b.on_physical_at(pt, edge).0).sum();
        assert_eq!(total, 6.0 + 4.0 + 11.0 + 5.0, "每次推都应计入");

        // 旧算法（以上一次越界的 pt 为基准）：位移互相抵消，几乎为零
        let mut old = MoveBaseline::default();
        old.on_physical((2879, 900));
        let old_total: f64 = pushes.iter().map(|&pt| old.on_physical(pt).0).sum();
        assert!(old_total < 6.0, "旧算法推了 26 像素只算出 {old_total}");
    }

    #[test]
    fn 读不到光标位置时退回按上一落点计算() {
        let mut b = MoveBaseline::default();
        b.on_physical_at((100, 100), None);
        assert_eq!(b.on_physical_at((103, 100), None), (3.0, 0.0));
    }
}
