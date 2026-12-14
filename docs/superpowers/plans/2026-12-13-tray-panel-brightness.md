# 托盘快捷面板 + 显示器亮度（F-1068 一期）实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax.

**Goal:** 左键托盘图标弹出小面板，每块显示器一个亮度滑块（Windows 外接 DDC/CI、Windows 自带屏、Mac 外接 DDC、Mac 自带屏），读写在后台线程、拖动节流。

**Spec:** `docs/superpowers/specs/2026-12-13-tray-panel-brightness-battery-design.md`

## Global Constraints

- 只认 `bash scripts/verify.sh`；`unsafe` 只在 platform-* 与既有 GL 窗口代码处，均有 `// SAFETY:`。
- 只读写 VCP 0x10；拖动中最多每 150 ms 写一次最新值，松手必写最终值；同一显示器写入串行。
- 不新增依赖；Mac 私有符号一律运行时 `dlsym` 取（缺失即「不支持」，不链接期失败）。
- 枚举逐块记日志（名称、方式、当前值或不支持原因）；写入失败记原因，松手成功记一行。
- 面板窗口照 TECH-REVIEW B-19：主窗口 GL 初始化后再建；绘制在事件循环统一位置，维护当前 GL 上下文。

## Ruling（相对设计稿）

- Windows 自带屏改用电源方案亮度（`powrprof`：`PowerRead/WriteACValueIndex` 与 DC 同写 + `PowerSetActiveScheme` 生效），不用 WMI：效果相同、代码量小、无 COM。显示器是否为自带屏、显示名称用 `QueryDisplayConfig` + `DisplayConfigGetDeviceInfo`（输出技术 INTERNAL / 友好名称）。代价：极少数机型电源方案亮度不驱动背光时显示「不支持」，日志可判读。

## Review Focus

1. 显示器 DDC 不响应（未开 DDC/CI）：列表里灰色 + 原因，不卡面板（读在后台，超时即放弃）。→ Task 4 测试「枚举失败不阻塞」由 worker 结构保证，Task 1 文案测试。
2. 快速连续拖动：写入节流只发最新值、间隔 ≥150 ms、松手必写。→ Task 1 `Throttle` 测试。
3. 任务栏在四边 / 图标贴屏幕角：面板完全落在工作区内。→ Task 1 `panel_origin` 测试。
4. Mac DDC 读回的字节偏移不固定：按模式解析，失败用上次写入值并标「估计」。→ Task 3 `parse_vcp_reply` 测试。
5. 面板失焦收起后再点托盘：重新读一次亮度（显示器可能被物理按键改过）。→ Task 5 打开即刷新。

---

### Task 1: 共用类型与纯逻辑
- `ms_platform`：`DisplayBrightness { id: String, name: String, percent: Option<u8>, estimated: bool, unsupported: Option<String> }`；`trait Brightness: Send { fn list(&mut self) -> Vec<DisplayBrightness>; fn set(&mut self, id: &str, percent: u8) -> Result<()>; }`；`Platform::brightness(&self) -> Option<Box<dyn Brightness>>` 默认 None；`pub fn percent_from_vcp(cur: u32, max: u32) -> u8`、`pub fn vcp_from_percent(percent: u8, max: u32) -> u32`（max=0 时按 100）。
- app `brightness.rs`：`Throttle`（`fn offer(&mut self, now, percent) -> Option<u8>`、`fn release(&mut self, percent) -> u8`，间隔 150 ms）；`panel_origin(icon: Rect, work: Rect, size: Vec2) -> Pos2`（任务栏方向由图标相对工作区判断，结果夹在工作区内）。
- 测试：换算往返与边界；节流序列；四边定位与贴角。

### Task 2: Windows 实现（platform-windows/src/brightness.rs）
- `QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS)` → 每条路径取源 GDI 名（`\\.\DISPLAYn`）、目标友好名、是否 INTERNAL；`EnumDisplayMonitors` 按 GDI 名对应 HMONITOR。
- 外接：`GetPhysicalMonitorsFromHMONITOR` → `GetVCPFeatureAndVCPFeatureReply(0x10)`；失败记原因、标不支持；`set` 用 `SetVCPFeature(0x10)`；用完 `DestroyPhysicalMonitor`。
- 自带屏：电源方案 `GUID_VIDEO_SUBGROUP` / `VIDEO_NORMALLEVEL` 读 AC 值；写 AC+DC 后 `PowerSetActiveScheme`。
- 本机 windows-gnu clippy。

### Task 3: Mac 实现（platform-macos/src/brightness.rs）
- 外接：IORegistry 匹配 `DCPAVServiceProxy` 且 `Location` = `External`；`dlsym` 取 `IOAVServiceCreateWithService`、`IOAVServiceReadI2C`、`IOAVServiceWriteI2C`；DDC 写包 `[0x84, 0x03, 0x10, hi, lo, chk]`（chk = 0x6E^0x51^…），读请求 `[0x82, 0x01, 0x10, chk]` 后等 40 ms 读 12 字节，`parse_vcp_reply(&[u8]) -> Option<(u16 cur, u16 max)>` 按 `0x02 .. 0x10` 模式定位。
- 自带屏：`dlopen` DisplayServices，`DisplayServicesGetBrightness/SetBrightness`（CGMainDisplay 为内建屏时）。
- 测试：校验和与写包；回复解析（正常、前置噪声、截断）。

### Task 4: 亮度服务（app）
- 后台线程持有 `Box<dyn Brightness>`；命令 `Refresh` / `Set { id, percent, final_value }`；结果写共享 `Mutex<Vec<DisplayBrightness>>` 并请求面板重画；`Set` 经 `Throttle`，同一显示器串行。
- 日志按 Global Constraints。

### Task 5: 面板窗口与托盘接线（app/ui）
- `GlutinWindowContext` 构造改为接收窗口属性；面板：无边框、置顶、不可调大小、透明（Mac 原生材质）、Windows 不进任务栏；自有 `EguiGlow`（字体、主题同主窗口）。
- 托盘：`with_menu_on_left_click(false)`，`TrayIconEvent::Click { button: Left, button_state: Up, rect }` → 切换面板；打开时 `Refresh` 并按 `panel_origin` 定位；`Focused(false)` / Esc 收起。
- 面板 UI：标题「显示器亮度」，每行名字 + `glass_slider` + 百分比；不支持行灰色 + 原因；空列表「没有找到可调节的显示器」。
- 预览：`FESILENT_UI_PREVIEW` 时用假数据（两块屏，一块不支持）；`FESILENT_UI_PREVIEW_PANEL=1` 启动即打开，截图检查，无 GL 报错。

### Task 6: 交付
- verify.sh；REQUIREMENTS 新增 FR-1001（托盘快捷面板与亮度）；TASKS / OPLOG；本机安装；CI 出 Windows 包。
