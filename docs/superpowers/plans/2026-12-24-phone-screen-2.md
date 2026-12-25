# 手机屏（F-1096、F-1097：接进软件，和穿屏配合）实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 型号和文字大小能在「使用偏好」里改，胶囊看得到手机正在用；手机连着时 Mac 不会误穿到 Windows，也不再因为分辨率接连变化反复断线。

**Architecture:** 组件多认两条命令（改型号、改字号），型号名单由主程序直接读组件包里的 `device-models.json`。组件报来的状态由后台线程写进 `ConnStatus.phone_remote`，互控会话每 50 毫秒看一次：它为真就收回控制权并按「自动锁定」处理。自动锁定的判断收进一个纯状态机，屏幕变化的等待也是一个纯状态机，都能用现场日志的时间线回放。

**Tech Stack:** Swift 6、Rust、egui。

**Spec:** `docs/superpowers/specs/2026-12-24-phone-screen-design.md` 第 4、6、8、9 节（本计划做第 8 节的第 2、3、4 步）

## Global Constraints

- 只有 `bash scripts/verify.sh` 算通过；组件改动另跑 `python3 -B scripts/phone-screen.py test`。
- 不改两台电脑之间的协议；Windows 端不用更新。
- 不新增依赖；`helpers/phone-screen/upstream/` 不动。
- 卡片文字照设计稿第 4 节：「手机型号 / 文字大小 / 状态」，字号写「放大 4 级」，按钮「更改」「−」「+」；胶囊写「手机屏：iPhone 17 Pro Max 正在使用」。
- 穿屏规则照设计稿第 6 节的表；提示文字「手机正在远程，暂不穿屏」。
- 连入、断开各最多重连 2 次（现在各 4 次）。
- 改穿屏行为先在 `crates/core/tests/crossing_matrix.rs` 加格并看它失败；做完撤掉修复，确认对应格会失败。
- 每个只能真机确认的步骤都有自己的日志行，和 F-1088、F-1089 的日志分得开。

## Review Focus

1. 用户解了锁，手机还连着：不能过 50 毫秒又锁上；中途重连也不能又锁上。→ Task 5 测试 `用户解锁后同一原因消失前不再锁`、`会话_手机连着时用户解锁_重连后仍不锁`。
2. 组件崩溃或被关掉时手机还连着：不能一直锁着穿不出去。→ Task 5 测试 `组件退出后不再算手机连着`。
3. 手机在主屏左边的手机屏上往左滑：不穿屏，也不能每 6 秒弹一次「暂不穿屏」。→ Task 4 场景格 10。
4. 分辨率变了又变回来：不重连。→ Task 6 测试 `变回原样就不用重连`。
5. 型号库缺失或格式变了：卡片照常能用，只是写明换不了型号。→ Task 2 测试 `型号库读不出来时说明原因`。

---

### Task 1: 组件多认两条命令（F-1096）

**Files:** Modify `helpers/phone-screen/Core/BridgeMessages.swift`、`helpers/phone-screen/Sources/HelperDelegate.swift`；Test `helpers/phone-screen/Tests/PhoneScreenCoreTests/BridgeMessageTests.swift`

**Interfaces:**
- `{"command":"setZoom","value":3}` → `Command.setZoom(3)`，越界由上游 `setZoomSteps` 收进 0…4
- `{"command":"setDevice","model":"Apple iPhone 17 Pro"}` → `Command.setDevice("Apple iPhone 17 Pro")`，`model` 是型号库里的全名（品牌 + 空格 + 型号）
- 缺 `value` / `model`、类型不对的一律忽略

- [x] **Step 1:** 测试 `认得的命令` 加上面两条，`不认识的命令忽略` 加 `{"command":"setZoom"}`、`{"command":"setZoom","value":"3"}`、`{"command":"setDevice"}`。
- [x] **Step 2:** `python3 -B scripts/phone-screen.py test`，Expected: 编译不过或新用例失败。实现后全部通过。
- [x] **Step 3:** `HelperDelegate.run`：字号按当前型号的类别记（`device.kind.zoomGroup`）；型号库里没有这个名字就记一行警告，不改。

### Task 2: 主程序这边的命令与型号名单（F-1096）

**Files:** Create `crates/app/src/phone_models.rs`（仅 macOS）；Modify `crates/app/src/phone_screen.rs`、`main.rs`

**Interfaces:**
- `Snapshot.zoom: Option<u8>`；`PhoneScreen::set_zoom(&self, u8)`、`set_model(&self, &str)`
- `Spec::models(&self) -> Option<PathBuf>`：组件包里的 `Contents/Resources/device-models.json`
- `phone_models::Models::load(&Path) -> Result<Models, String>`；`Models::search(&self, query: &str) -> Vec<Row>`；`enum Row { Brand(String), Model { full: String, name: String } }`；`fn title(full: &str) -> &str`（去掉「Apple 」，和组件报来的 `device` 一致）

- [x] **Step 1:** 测试：`改字号和型号写成命令`（用假组件收下原文）、`状态里带字号`、`按品牌别名和型号搜_不看空格和大小写`（`17promax`、`huawei mate 70`、`苹果 17`）、`品牌整个命中就列出全部`、`只列手机`、`型号库读不出来时说明原因`、`随包的型号库读得出来`（读仓库里的上游文件）、`名字和组件报来的一致`。
- [x] **Step 2:** 看它们失败，再实现。

### Task 3: 卡片与胶囊（F-1096）

**Files:** Modify `crates/app/src/ui/page_phone.rs`、`app_capsule.rs`、`status_capsule.rs`、`capsule_screen.rs`、`ui.rs`、`scripts/ui-snapshots.py`、`docs/FESILENT-UI.md`、`README.md`

- [x] **Step 1:** 改前 `python3 scripts/ui-snapshots.py capture before-1096`。
- [x] **Step 2:** 开着且组件能听命令时（等待、连着、重连中）三行都在；其余状态只留「状态」一行和它的按钮，让用户只看到该做的那一件事。「更改」就地展开搜索框和名单：打字筛选，回车选第一个，Esc 或「收起」关上，选中即生效并收起。字号 0 写「不放大」，到 0 和 4 时对应按钮不能点。
- [x] **Step 3:** 胶囊「屏幕与外设」页加一行，文字由纯函数 `capsule_line(&Snapshot) -> Option<String>` 给出：正在看手机屏「手机屏：iPhone 17 Pro Max 正在使用」；连入了但看的是主屏「手机已连入，还没选「手机屏」」；其余 `None`。
- [x] **Step 4:** 预览状态加 `models`（名单展开）；明暗两套、窄窗口各看一遍；再与改前对比，只允许「使用偏好」变。
- [x] **Step 5:** `bash scripts/verify.sh`，提交 F-1096。

### Task 4: 引擎：手机连着时怎么穿（F-1097）

**Files:** Modify `crates/core/src/engine.rs`；Test `crates/core/tests/crossing_matrix.rs`

**Interfaces:**
- `Engine::lock_for_phone(&mut self) -> EngineOut`：正在控制对端就先收回来，然后同自动锁定；手动锁定时不动。解除仍用 `set_auto_lock(false)`。
- `Engine::set_phone_here(&mut self, here: bool)`：手机连着时，光标在主屏之外（手机屏上）往外推不算「穿不过去」。Windows 的钩子给的坐标本来就可能越界，不能只看坐标（格 14）。
- `Engine::auto_locked(&self) -> bool`：区分自动锁上的和用户自己锁的。

- [x] **Step 1:** 场景格：
  - 9 手机连入时 Mac 正控制 Windows → 两边都回本机，Windows 收到抬起全部按键
  - 10 手机在主屏左边的手机屏上连续往左滑 → 不穿，也不报「穿不过去」
  - 11 手机连着，Windows 推过来 → 进得来；手机连入时 Windows 正控制 Mac → 不打断
  - 12 手机连着，人在 Mac 主屏左边缘往外推 → 不穿，报 `Locked`
  - 13 手机断开后 → Mac 又能穿出去
  - 14 Windows 锁定时顶着边推，坐标越界 → 照样说明原因（实现时补的）
- [x] **Step 2:** 看它们失败，实现，通过；再逐项撤掉修复确认 9、10 会失败。

### Task 5: 会话里用起来（F-1097）

**Files:** Create `crates/app/src/auto_lock.rs`；Modify `status.rs`、`daemon.rs`、`phone_screen.rs`、`ui.rs`、`ui/{page_phone,app_capsule,status_capsule}.rs`；Test 同文件与 `runtime_tests.rs`

**Interfaces:**
- `enum Cause { Phone, Rule(String) }`，`Cause::text(&self) -> &str`
- `AutoLock::update(&mut self, phone: bool, rule: Option<&str>) -> Option<Change>`，`struct Change { from, to: Option<Cause> }`；手机优先于规则
- `AutoLock::dismiss(&mut self)`：此刻在的原因全部作罢，直到它消失；`restart(&mut self)`：新会话的引擎没上锁，重新来过但作罢的仍算数
- `ConnStatus::{set_phone_remote, phone_remote, auto_lock_cause}`；`Snapshot.occupied: bool`（手机连着，或手机屏还没撤掉）

- [x] **Step 1:** 状态机与会话测试（Review Focus 1、2 的用例，加 `手机连入时收回控制并暂停穿屏_断开后恢复`），看它们失败，再实现。
- [x] **Step 2:** 日志：`手机连入：暂停向外穿屏`（带是否收回了控制权）、`手机已断开：恢复穿屏`。
- [x] **Step 3:** 提示文字：徽标「暂不穿屏」，说明「手机正在远程，按 {快捷键} 解锁」（提示条只画这两处，标题要悬停才看得到）；手机引起的上锁、解锁不弹胶囊提示。
- [x] **Step 4:**（实现时补的）胶囊锁着时只写短标签，手机连着写「手机远程中」；原来把整句原因塞在延迟的位置，会压到电量和页签。截图回归加上胶囊的 5 种状态。

### Task 6: 屏幕接连变化时等稳定再重连（F-1097）

**Files:** Create `crates/app/src/screen_settle.rs`；Modify `daemon_input.rs`、`status.rs`；Test 同文件与 `runtime_tests.rs`

**Interfaces:**
- `ScreenSettle::new(own: Rect, last_change: Option<Instant>)`、`observe(&mut self, now: Instant, current: Rect) -> Settle`，`enum Settle { Same, Moved, Waiting, Reverted, Changed { waited } }`
- 平时等 2 秒不再变；30 秒内变过就等 5 秒。上次变化的时刻放在 `ConnStatus`，重连后接着用。

- [x] **Step 1:** 测试：`现场连入断开的变化各最多重连两次`（回放 2026-12-24 14:02 与 14:17 的时间线；同一回放用旧规则得到各 4 次，证明回放是真的）、`变回原样就不用重连`、`只变一次两秒后重连`、`重连后仍记得刚变过`。
- [x] **Step 2:** 看它们失败，实现；`会话_显示器变化时退出旧坐标会话并释放输入` 放宽等待时间后通过。
- [x] **Step 3:** 日志：`屏幕有变化，等它稳定` 、`屏幕变回原样，不用重连`、重连时写明等了多久。
- [x] **Step 4:** `bash scripts/verify.sh`，提交 F-1097。

### Task 7: 收尾

- [ ] **Step 1:** 设计稿第 6、9、10 节补实测结果；REQUIREMENTS FR-1103、FR-1105 改成已做的样子。
- [ ] **Step 2:** `bash scripts/install-local-mac.sh F-1097`；再跑一次 `--phone-screen-preview` 和 `bash scripts/mem-check.sh 600`。
- [ ] **Step 3:** 推分支，看 CI；给用户一份合在一起的手机测试步骤。
