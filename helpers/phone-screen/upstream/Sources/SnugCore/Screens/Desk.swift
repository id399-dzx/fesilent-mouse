// 一块屏上的事，每块屏一个，按屏幕模式分两种：TouchDesk（触摸）、DesktopDesk（桌面），两种共用的在 DeskCore。
// DeskSet 经这里管它们；只属于一种模式的动作（触摸的小横条、字号，桌面的「切换」「还原」）才认具体是哪种。
// 隔离：只动 Snug 放上来、挪过来的窗口。每一处改动先记账再动手，还原成功才销账；没销的账（Snug 崩溃、App 卡住没放成）
// 在下次启动（DeskSet.recover）按账还原，不会被新的记录盖掉。窗口在 Snug 之外没了，账转成留下的账（LeftBehind），它回来时再还。
// 不建屏、不撤屏；换档经 ScreenSet。方法都在 DeskSet 的队里调用，一个做完再做下一个
import Foundation

@MainActor
protocol Desk: AnyObject {
    var core: DeskCore { get }
    /// Snug 放上来、挪过来、还记着账的窗口：清场时不动，转屏时按它找到窗口在哪块屏
    var held: Set<WindowKey> { get }
    /// 放上这块屏。zoom 为 false：放的是在问用户的窗口（对话框、挂着 sheet 的文档），不调字号，按键会被对话框挡下。
    /// handover：从别的屏转过来（见 DeskSet.place）
    func place(_ window: WindowInfo, zoom: Bool, from handover: Handover?) async
    /// 把这块屏上的这个窗口交给别的屏；不是这块屏的窗口交回 nil
    func lend(_ window: WindowKey) -> Handover?
    /// 让屏跟上该用的那一档（档位只归触摸模式管）
    func matchWidth() async
    /// 屏幕配置变了：屏还是不是该用的那一档、窗口还在不在该在的样子
    func recheck() async
    /// 换成了新的比例或分辨率：窗口按新档位重新放
    func refit() async
    /// 定期核对：屏上的窗口在 Snug 之外关了、挪走了，就不再算着
    func verify() async
    /// 远程结束、屏留着（提前准备的屏）：放回窗口。放不回去的（App 卡住）照旧算着、账照旧留着，下次远程接着用或再放
    func returnAll() async
    /// 屏要撤了、要换模式了：放回窗口，屏上不再算有窗口；放不回去的留着账，下次启动再放
    func vacate() async
    /// 设主屏、取消主屏时系统在原主屏和新主屏之间整体互换窗口（V11）：这块屏留着，Snug 放上来、挪过来的窗口却被换去了别的屏，挪回来
    func reclaimSwapped() async
}

/// 从别的屏转过来的窗口：跟过来的还原记录（原位记录跟着窗口走，中间不还原一次），和让那块屏放手的那一下。
/// 接手的屏把账写下了才让它放手：在那之前哪一步没成（够不着、自己原来那个放不回去、账写不进去），窗口都还归原来那块屏
struct Handover {
    let record: PlacedRecord
    let release: () -> Void
}

extension Desk {
    var id: ScreenID { core.id }
    var state: DeskState { core.state }
    var behavior: ScreenBehavior { core.state.behavior }
    var wanted: Bool {
        get { core.wanted }
        set { core.wanted = newValue }
    }
    /// 要不要核对：屏上有记着账的窗口、没在做别的
    var needsVerify: Bool { !held.isEmpty && core.state.work == nil }

    func begin(_ work: DeskWork) -> DeskCore.Ticket { core.begin(work) }
    func start(_ ticket: DeskCore.Ticket) { core.start(ticket) }
    func start(_ work: DeskWork) { core.start(work) }
    func advance(to work: DeskWork) { core.advance(to: work) }
    func end() { core.end() }
    func cancel(_ ticket: DeskCore.Ticket) { core.cancel(ticket) }
    func perform(_ ticket: DeskCore.Ticket, _ body: () async -> Void) async { await core.perform(ticket, body) }
    func perform(_ work: DeskWork, _ body: () async -> Void) async { await core.perform(work, body) }
    func setNotice(_ notice: DeskNotice?) { core.notice = notice }
    func screenChanged(_ screen: ScreenSet.State) { core.screenChanged(screen) }
    func readyDisplay(for what: String) -> DisplayID? { core.readyDisplay(for: what) }

    /// 换了比例或分辨率：ok 为 false 时屏还是原来的档位，之后照旧按屏上的比例选档。ratioChanged：比例变了（换型号），要提示在远控里切走再切回
    func reshaped(_ ok: Bool, ratioChanged: Bool) async {
        guard ok else { return setNotice(.reshapeFailed) }
        if ratioChanged { setNotice(.reshaped) }
        await refit()
    }
}
