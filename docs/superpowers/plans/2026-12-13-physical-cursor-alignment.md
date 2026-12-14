# 光标按物理位置穿屏（F-1067 一期）实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 两端都能读到显示器毫米尺寸时，发起穿屏的一端按毫米换算对端入口比例；读不到、旧对端或用户关闭时与现在完全一致。

**Architecture:** 核心层新增纯函数模块 `physical.rs` 做毫米换算；平台层 `ScreenInfo` 新增 `monitors_physical()`（Mac CG、Windows EDID）；协议 ALPN v11 新增 `0x1A DisplayPhysical` 在握手时交换；引擎在现有「离开 → 入口比例」处优先用毫米换算，失败回退原逻辑；配置开关 `physical_align` 与界面状态文字。

**Tech Stack:** Rust workspace（ms-core / ms-proto / ms-net / ms-platform* / ms-app），quinn ALPN，bincode wire，egui。

**Spec:** `docs/superpowers/specs/2026-12-13-physical-cursor-alignment-design.md`

## Global Constraints

- 只有 `bash scripts/verify.sh` 算通过；不得用会吞退出码的写法拼校验（CLAUDE.md §4）。
- `unsafe` 只在 platform-macos / platform-windows，每处 `// SAFETY:`。
- 新 ALPN 版本同提交完成：`quic.rs` 常量与 `protocol_version`、能力函数、`wire.rs` 编号、`tests/roundtrip.rs` 计数、`tests/loopback.rs` 最高版本断言、上一版 `new_legacy_v10` 兼容测试、SPEC 修订说明与消息表（cross-machine-feature §3）。
- 每个只能真机验证的步骤打「成功 / 失败原因」日志（CLAUDE.md §6 R3）。
- 可信尺寸：宽、高都在 100–2000 mm；毫米宽高比与像素宽高比相差 ≤ 15%；否则视为未知。
- 消息里最多 16 块显示器，多余截断；`width_mm`/`height_mm` 为 0 表示未知。
- 默认沿边居中对齐；非零布局偏移按本端离开显示器的密度换成毫米替代居中；超出对端边缘贴到最近端点；回程保持 `exit_pos` 现状。
- 配置字段 `physical_align: bool`，缺省 true，不升 `config_ver`。
- 提交按任务分开，信息末尾 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`；每任务在 OPLOG 追加一行。

## Review Focus

1. Windows 多显示器只有部分显示器读到尺寸：只要离开点或入口所在那条边上有任一显示器未知，就整段回退比例（不能用残缺数据算出错位）。→ Task 1 测试 `沿边任一显示器未知则回退`。
2. 离开点恰好在两块上下拼接显示器的交界像素、或边缘最后一个像素：不 panic，比例落在 [0, 1)。→ Task 1 测试 `交界与末像素不越界`。
3. 对端边缘比本端短且叠加偏移后完全错开：贴到最近端点进入，不返回 None。→ Task 1 测试 `偏移后完全错开也贴边进入`。
4. Mac 端坐标是「点」：`monitors_physical` 的 rect 必须与 `virtual_screen` 同为点坐标，否则密度算错一倍。→ Task 3 测试 `mac显示器矩形与虚拟屏同单位`（仅 macOS 运行）。
5. 会话中断线重连：上一条连接的对端物理信息必须清空，新连接没收到 `DisplayPhysical` 前按比例。→ Task 4 测试 `新会话未收到物理信息前按比例`。

---

### Task 1: 核心层毫米换算

**Files:**
- Create: `crates/core/src/physical.rs`
- Modify: `crates/core/src/lib.rs`（`pub mod physical;`）

**Interfaces:**
- Produces:
  - `pub struct Monitor { pub rect: Rect, pub width_mm: f64, pub height_mm: f64 }`（`Rect` 用 `crate::layout` 现有类型）
  - `pub fn plausible_mm(width_px: f64, height_px: f64, width_mm: f64, height_mm: f64) -> bool`
  - `pub fn physical_entry_ratio(own: &[Monitor], peer: &[Monitor], own_rect: &Rect, peer_rect: &Rect, pos: Point, side: Edge, offset_px: f64) -> Option<f32>` —— `side` 为对端相对本端的方位（与 `layout.peer_position` 同义）；返回对端入口边上的比例；任何所需信息缺失返回 None。

- [ ] **Step 1: 写失败测试**（`physical.rs` 内 `#[cfg(test)]`，单块显示器用 `mon(x,y,w,h,wmm,hmm)` 辅助函数构造）
  - `同尺寸同密度与比例换算一致`：own=peer=1920×1080 / 527×296mm，side=Right，pos.y=270 → ratio ≈ 0.25（误差 1e-4）。
  - `小屏到大屏居中对齐`：own 1470×956 点 / 303×197mm（13.6″），peer 2560×1440 / 597×336mm，side=Right，pos.y=478（本端中点）→ ratio ≈ 0.5；pos.y=0 → 期望入口 mm = 0 −(197−336)/2 = 69.5 → ratio ≈ 69.5/336。
  - `非零偏移按本端密度换成毫米`：同上两屏，offset_px=100（点），pos.y=0 → 入口 mm = 0 − 100×197/956 → 小于 0 → 贴边 → ratio = 0.0。
  - `偏移后完全错开也贴边进入`：offset_px = 5000 → 返回 Some(0.0)；offset_px = −5000 → 返回 Some(r) 且 r ≥ 0.999 且 r < 1。
  - `沿边任一显示器未知则回退`：peer 两块沿右边上下拼接，其一 height_mm=0 → None；own 空切片 → None。
  - `交界与末像素不越界`：peer 两块上下拼接（各 1080 高，各 296mm），pos 映射到交界与最后一个像素 → Some(r) 且 0 ≤ r < 1。
  - `上下相邻换轴`：side=Bottom，按 x 轴换算，构造与「小屏到大屏居中」对称的数据，结果一致。
  - `plausible_mm`：(1920,1080,527,296)=true；(1920,1080,160,90)=true；(1920,1080,0,0)=false；(1920,1080,50,30)=false（<100）；(1920,1080,527,527)=false（比例差 >15%）；(1920,1080,3000,1700)=false。

- [ ] **Step 2: 运行确认失败**
  Run: `cargo test -p ms-core physical`  Expected: 编译失败（模块/函数不存在）。

- [ ] **Step 3: 实现**
  算法（左右相邻沿 y 轴，上下相邻沿 x 轴）：
  1. 本端「边上显示器」= rect 贴着 `own_rect` 在 `side` 那条边的显示器（容差 1 像素），按沿边起点排序；对端取贴着 `peer_rect` 对侧边的显示器。任一端为空或其中有 mm ≤ 0 → None。
  2. 沿边毫米坐标：依次累加各块的沿边毫米长度作为各自起点（不计缝隙）。离开点所在块 M：`along_mm = start(M) + (pos_along − M.start_px) × M.len_mm / M.len_px`；pos 不在任何边上块内 → None。
  3. 基准：`offset_px == 0` → `peer_start = (own_total − peer_total) / 2`；否则 `peer_start = offset_px × M.len_mm / M.len_px`。
  4. `target = clamp(along_mm − peer_start, 0, peer_total − 1e-6)`，找到所在对端块换回像素，`ratio = (px − peer_rect.start) / peer_rect.len`，再夹到 `[0, 1 − 1e-6]`。

- [ ] **Step 4: 运行确认通过**  Run: `cargo test -p ms-core physical`  Expected: 全部 PASS。
- [ ] **Step 5: 提交**  `feat(core): map crossings by physical millimetres (F-1067)`

### Task 2: 协议 v11 与 DisplayPhysical

**Files:**
- Modify: `crates/proto/src/msg.rs`、`crates/proto/src/wire.rs`、`crates/proto/tests/roundtrip.rs`
- Modify: `crates/net/src/quic.rs`、`crates/net/tests/loopback.rs`
- Modify: `SPEC.md`（修订说明 + 消息表行 `| 0x1A | DisplayPhysical（各显示器像素矩形与毫米尺寸，ALPN v11+） | 可靠流 |`）

**Interfaces:**
- Produces:
  - `ms_proto::DisplayPhysical { pub monitors: Vec<MonitorPhysical> }`、`ms_proto::MonitorPhysical { pub rect: Rect, pub width_mm: f32, pub height_mm: f32 }`，`Msg::DisplayPhysical`，wire `0x1A`；常量 `pub const MAX_PHYSICAL_MONITORS: usize = 16;`
  - `Conn::display_physical(&self) -> bool`（协商版本 ≥ 11）
  - `Endpoint::new_legacy_v10(bind, identity)` = `&SUPPORTED_ALPN[1..]`；现有 `new_legacy_v9` 改为 `[2..]`

- [ ] **Step 1: 写失败测试**
  - roundtrip：加 `DisplayPhysical` 样本（两块显示器，一块 mm=0），期望编号 0x1A；总数断言 29 → 30，说明文字追加「v11 DisplayPhysical」。
  - loopback：最高版本断言 10 → 11 且 `display_physical()`；新增 `v10_与_v11_两种角色都回落到10`：v10 端（`new_legacy_v10`）分别作服务端/客户端连 v11 端 → `protocol_version()==10`、`!display_physical()`、`move_stamps()` 仍为 true。
- [ ] **Step 2: 运行确认失败**  Run: `cargo test -p ms-proto -p ms-net`  Expected: 编译失败。
- [ ] **Step 3: 实现** ALPN_V11=`b"mouseshare/11"` 置于 `SUPPORTED_ALPN` 首位，`protocol_version` 返回 11，文件流 ALPN 接受列表加 V11；SPEC 修订说明写明 F-1067、0x1A、旧对端回落。
- [ ] **Step 4: 运行确认通过**  Run: `cargo test -p ms-proto -p ms-net`  Expected: PASS。
- [ ] **Step 5: 提交**  `proto: ALPN v11 DisplayPhysical (F-1067)`

### Task 3: 平台层读取物理尺寸

**Files:**
- Modify: `crates/platform/src/lib.rs`（`ScreenInfo` 加默认方法）
- Modify: `crates/platform-macos/src/screen.rs`
- Create: `crates/platform-windows/src/edid.rs`（`#[cfg(any(target_os = "windows", test))]`）
- Modify: `crates/platform-windows/src/screen.rs`、`crates/platform-windows/src/lib.rs`、`crates/platform-windows/Cargo.toml`（按需加 `Win32_Devices_DeviceAndDriverInstallation`、`Win32_Graphics_Gdi` 已有）

**Interfaces:**
- Consumes: Task 1 `ms_core::physical::plausible_mm`（平台层只在 app 层调用前不做判定也可；本任务只读原值，可信度在 Task 4 判定）
- Produces:
  - `ms_platform::PhysicalMonitor { pub rect: Rect, pub width_mm: f64, pub height_mm: f64, pub source: String }`（mm=0 时 `source` 写未知原因）
  - `ScreenInfo::monitors_physical(&mut self) -> Vec<PhysicalMonitor>`，默认返回空 Vec
  - `edid::edid_size_mm(edid: &[u8]) -> Option<(f64, f64, &'static str)>`：先取第一个详细时序描述符（字节 54 起，像素时钟非 0 时 66–68 为宽高毫米），否则取基本参数字节 21–22（厘米 ×10）；校验头 `00 FF FF FF FF FF FF 00`、长度 ≥ 128；两者都为 0 → None；来源字符串分别为 `"EDID 时序"`、`"EDID 基本参数"`。

- [ ] **Step 1: 写失败测试**
  - `edid.rs`：用一段真实 128 字节 EDID 样本（可取任一常见 27 寸显示器的公开 EDID 十六进制）断言时序毫米值；把时序描述符像素时钟清零后断言退回基本参数；基本参数也清零 → None；头错误、长度 < 128 → None。
  - `screen.rs`（macOS，`#[cfg(target_os = "macos")]` 测试）`mac显示器矩形与虚拟屏同单位`：`monitors_physical()` 返回 1 块，其 rect 等于 `virtual_screen().rect`。
- [ ] **Step 2: 运行确认失败**  Run: `cargo test -p ms-platform-windows edid && cargo test -p ms-platform-macos screen`
- [ ] **Step 3: 实现** Mac：`CGDisplayScreenSize(CGMainDisplayID())`，rect 同 `virtual_screen`，来源 `"CoreGraphics"`。Windows：`EnumDisplayMonitors` + `GetMonitorInfoW(MONITORINFOEXW)` 取物理像素矩形与设备名，经 `EnumDisplayDevicesW(…, EDD_GET_DEVICE_INTERFACE_NAME)` 拿接口路径，SetupAPI 打开该接口的设备注册表键读 `EDID`，交 `edid_size_mm`；任何一步失败写入 `source`（如「EDID 读取失败：…」），mm 置 0。
- [ ] **Step 4: 运行确认通过** 同 Step 2 + `cargo clippy --target x86_64-pc-windows-gnu -p ms-platform-windows --all-targets -- -D warnings`
- [ ] **Step 5: 提交**  `feat(platform): read monitor sizes in millimetres (F-1067)`

### Task 4: 引擎接入、握手交换与配置开关

**Files:**
- Modify: `crates/core/src/engine.rs`、`crates/app/src/config.rs`、`crates/app/src/daemon.rs`、`crates/app/src/status.rs`

**Interfaces:**
- Consumes: Task 1 `Monitor`/`physical_entry_ratio`/`plausible_mm`，Task 2 `DisplayPhysical`/`Conn::display_physical`，Task 3 `monitors_physical`
- Produces:
  - `Engine::set_own_physical(&mut self, monitors: Vec<Monitor>)`、`Engine::set_peer_physical(&mut self, monitors: Vec<Monitor>)`、`Engine::set_physical_align(&mut self, on: bool)`、`Engine::crossing_mode(&self) -> CrossingMode`
  - `pub enum CrossingMode { Physical { own_inches: f32, peer_inches: f32 }, Ratio { reason: &'static str } }`（inches = 边上第一块显示器对角线 / 25.4；reason 取「对端版本较旧」「本机尺寸未知」「对端尺寸未知」「已在设置中关闭」之一）
  - `Config.physical_align: bool`（serde 缺省 true）；`LiveSettings.physical_align`
  - `ConnStatus::set_crossing_mode(Option<CrossingMode>)` / `crossing_mode()`（断开时置 None）

- [ ] **Step 1: 写失败测试**
  - engine：`物理换算开启时入口比例按毫米`（喂入 Task 1「小屏到大屏」数据，本端 y=0 穿出 → EnterScreen.ratio ≈ 69.5/336）；`关闭开关或缺对端信息时按比例`（同场景 ratio = 0.0）；`新会话未收到物理信息前按比例`（新建引擎只设本端 → `crossing_mode()` 为 Ratio「对端尺寸未知」）。
  - config：`缺失的 physical_align 默认 true`（仿 `swap_modifiers` 现有测试）。
- [ ] **Step 2: 运行确认失败**  Run: `cargo test -p ms-core engine && cargo test -p ms-app config`
- [ ] **Step 3: 实现**
  - 引擎：在 `detect_exit` 之后、现有 `display_offset` 分支之前，若开关开且 `physical_entry_ratio(...)` 返回 Some 则用它（不再走 offset 分支）；否则保持原逻辑。不可信尺寸（`plausible_mm` false）的显示器在 `set_*_physical` 时把 mm 置 0。
  - daemon：会话开始把 `monitors_physical()`（`spawn_blocking`）转成 `Monitor` 设给引擎，逐块打日志（rect、mm、source、可信与否）；`conn.display_physical()` 时在 PlatformInfo 之后发送 `DisplayPhysical`（截断到 16 块）；收到 `Msg::DisplayPhysical` 设给引擎；两次设置后与 `LiveSettings` 变化时更新 `status.set_crossing_mode` 并打一行 `穿屏换算 mode=… reason=… own=… peer=…`（只在变化时打）。
- [ ] **Step 4: 运行确认通过**  同 Step 2。
- [ ] **Step 5: 提交**  `feat: cross screens by physical size when both sides know it (F-1067)`

### Task 5: 界面状态与开关

**Files:**
- Modify: `crates/app/src/ui/views.rs`（布局设备卡片、设置开关）

**Interfaces:**
- Consumes: Task 4 `ConnStatus::crossing_mode()`、`Config.physical_align`

- [ ] **Step 1: 实现** 设备卡片在已连接时显示 `按物理尺寸对齐 · {peer_inches:.0} 英寸`，或 `尺寸未知 · 按比例`，悬停文字为 reason；在边缘推挤 / 交还推挤设置旁加 `setting_toggle_row(ui, "按显示器真实尺寸对齐光标", "两块屏幕大小不同时，光标从同一物理高度穿过；读不到尺寸时自动按比例。", &mut cfg.physical_align)`，改动置 `dirty`。
- [ ] **Step 2: 本机预览冒烟**  Run: `FESILENT_UI_PREVIEW=mac` 启动预览，日志无 `GL error` / `不可用`，卡片文字与开关可见（CLAUDE.md §6 R1）。
- [ ] **Step 3: 提交**  `feat(ui): show and toggle physical-size crossing (F-1067)`

### Task 6: 整体验证与交付

- [ ] **Step 1:** `bash scripts/verify.sh` 全绿，记录测试数。
- [ ] **Step 2:** 本机 `bash scripts/build-macos-app.sh 0.2.5-dev` + `bash scripts/install-local-mac.sh F-1067`；日志出现本机显示器毫米尺寸行。
- [ ] **Step 3:** 推送，CI 全绿后 `bash scripts/fetch-ci-windows.sh F-1067` 取包并核对 SHA256。
- [ ] **Step 4:** TASKS F-1067 行改 `待人工`，备注写真机验证步骤（设计稿 §9）与判读日志行；OPLOG 追加；提交推送。
