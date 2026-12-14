# 空间排列内对齐 + 真实屏幕参考线（F-1067 二期）实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax.

**Goal:** 主控端在空间排列里按真实比例拖动对端屏幕调对齐位置，拖动时两块真实屏幕相邻边上各显示一条参考线；被控端灰色只读；偏好页滑块删除。

**Architecture:** 核心层补对齐位置与毫米起点互换、相邻边尺寸与参考点等纯函数；协议 v12 新增 `0x1B AlignGuide`；状态里加物理布局快照（守护 → 界面）、参考线发件箱（界面 → 守护，50 ms 轮询发送）与收件回调（守护 → 界面）；界面新增参考线浮层（照 drag_badge：GlWindow + 矩形着色），空间排列按比例画并处理沿边拖动。

**Spec:** `docs/superpowers/specs/2026-12-13-physical-cursor-alignment-design.md` §10.1

## Global Constraints

- 只认 `bash scripts/verify.sh`；协议新版本同提交补 `new_legacy_v11`、roundtrip 计数 31、loopback 最高版本 12、SPEC 修订与消息表。
- 对齐位置范围 −0.5～1.5，越界夹紧、非数值按 0.5。
- 参考线约 160×4 逻辑像素、紫色（PURPLE）、置顶点击穿透；松手后保留 3 s；接收端 3 s 无更新自动收起；发送节流靠守护 50 ms 轮询（每次只发最新一条）。
- 参考线位置：本机相邻边第一块显示器沿边中点；对端位置 = 该点按候选对齐位置算出的入口比例。
- 只有 `can_initiate_here` 为真的一端可拖、可发参考线；另一端灰色，文案「对齐由主控设备调节」。
- 浮层沿用已真机验证的做法：创建时隐藏，画好一帧再 `show_native`（drag_badge 同款）；创建成功 / 失败、发送开始 / 结束、接收显示 / 收起各打一行日志。

## Review Focus

1. 对端是 v11：不发 0x1B，界面提示「对端版本较旧，只在本机显示参考线」，本机线照常。→ Task 2 legacy 测试 + Task 5 文案函数测试。
2. 拖动中断线：接收端 3 s 自动收起，发送端会话结束清空发件箱。→ Task 3 测试 `参考线收件超时收起`。
3. 拖动换边（沿边位移与换方向同时发生）：换边时不改对齐位置。→ Task 5 纯函数测试 `换边时对齐位置不变`。
4. 对齐位置 −0.5 / 1.5 两端：换算仍得到 [0,1) 的入口比例。→ Task 1 测试。
5. 被控端（不可编辑）界面不发送任何参考线。→ Task 5 由 `editable` 守卫，预览冒烟确认灰色。

---

### Task 1: 核心层（physical.rs）
- Produces: `normalize_align` 范围改为 [−0.5, 1.5]；`pub fn peer_start_mm(own_len: f64, peer_len: f64, align: f64) -> f64`（= (own−peer)×align）；`pub fn align_for_peer_start(own_len: f64, peer_len: f64, peer_start: f64) -> f64`（逆运算，own==peer 时返回 0.5）；`pub fn edge_extent(monitors, rect, side) -> Option<(f64, f64)>`（沿边总毫米、第一块垂直边毫米）；`pub fn guide_point(monitors, rect, side) -> Option<Point>`（第一块沿边中点、贴边坐标）。
- 测试：放宽范围两端入口比例在 [0,1)；正逆互换往返；`edge_extent`/`guide_point` 对 mac/big 样例的值；原「越界按 1.0」用例改为 7.0 → 1.5。

### Task 2: 协议 v12
- `AlignGuide { edge: Edge, ratio: f32, on: bool }` 0x1B；`ALPN_V12`；`Conn::align_guide()`（≥12）；`new_legacy_v11`；`new_legacy_v10` 改 `[2..]`、`new_legacy_v9` 改 `[3..]`；roundtrip 31；loopback 12 与 v11 两种角色回落；SPEC。

### Task 3: 状态与守护接线
- `ConnStatus`：`physical_layout: Mutex<Option<PhysicalLayout>>`（`PhysicalLayout { own: Vec<Monitor>, peer: Vec<Monitor>, own_rect: Rect, peer_rect: Rect, side: Edge, guide_supported: bool }`，在 core 定义或 status 定义均可，放 status）；`align_guide_outbox: Mutex<Option<ms_proto::AlignGuide>>`（`push_align_guide` 覆盖 / `take_align_guide`）；收件回调 `set_align_guide_listener`（同 drag badge 写法）；`GuideTimeout` 纯逻辑：`fn guide_expired(last: Instant, now: Instant) -> bool`（≥3 s）。
- 守护：两端物理信息变化时写 `physical_layout`；`control_poll` 时 `take_align_guide` 且 `conn.align_guide()` 才发送；收到 `Msg::AlignGuide` 调回调；会话结束清空快照与发件箱并回调 `on=false`。
- 测试：`参考线收件超时收起`（guide_expired 3 s 边界）；发件箱覆盖只留最新。

### Task 4: 参考线浮层（ui/align_guide.rs + ui.rs）
- `AlignGuide` 浮层：`unsafe fn new(event_loop)`；`show_at(x, y, horizontal: bool)`（平台坐标：Windows 物理像素、macOS 逻辑点，线中心落在该点、贴边向内）；`hide()`；`tick(now)` 处理到期收起；`draw(make_current)`。
- ui.rs：`OverlayKind::Guide`、懒创建、`UserEvent::AlignGuide{…}`（本机显示与对端来件两种来源）、重画 / 尺寸 / 唤醒接入。
- 本机线：界面拖动时直接调用；对端来件：回调发 `UserEvent`，按本机 `own_rect` 与入口边比例换算屏幕坐标。

### Task 5: 空间排列与偏好页
- workspace.rs 纯函数：`physical_rects(canvas, side, own_mm: (f64, f64), peer_mm: (f64, f64), peer_start_mm: f64) -> DeviceRects`（按毫米比例缩放进画布）；`align_from_drag(own_len, peer_len, scale_px_per_mm, drag_along_px, start_align) -> f64`；测试含 `换边时对齐位置不变`（由调用处保证：换边分支不写对齐位置——以 `drag_outcome(...) -> DragOutcome { side, align: Option<f64> }` 纯函数表达并测试）。
- views.rs：物理模式下用 `physical_rects`；沿边拖动跟手、拖动中算候选对齐位置 → 本机线 + 发件箱；松手写 `physical_align_pos`，3 s 后收线；不可编辑时灰色 + 文案；对端不支持时提示文案；删除偏好页滑块与 `align_label`（保留开关与当前方式一行）。
- 预览冒烟：Windows / Mac 预览空间排列截图（预览状态模拟物理布局）。

### Task 6: 交付
- verify.sh；本机安装；CI 出 Windows 包；TASKS / OPLOG；真机步骤见设计稿 §10.1。
