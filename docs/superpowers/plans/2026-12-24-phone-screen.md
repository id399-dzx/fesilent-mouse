# 手机屏（F-1095 第一步：打通）实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 装上新版 Mac 软件、打开「手机屏」开关后，手机用 UU远程 连入就能选到「手机屏」，只用已有的那一次辅助功能授权。

**Architecture:** Snug v2.16.5 的手机屏代码原样放进 `helpers/phone-screen/upstream/`，改动集中在一份补丁里，编译时在 `target/phone-screen/` 里打上；编出的组件作为嵌套 App 放进 `Contents/Helpers/`。主程序新增 `phone_screen.rs`：开关打开时启动组件，标准输入断开就是「收尾退出」，标准输出一行一条 JSON 状态。

**Tech Stack:** Swift 6（SwiftPM，macOS 14+），Rust（std::process + serde_json），egui。

**Spec:** `docs/superpowers/specs/2026-12-24-phone-screen-design.md`（本计划只做第 8 节的第 1 步，加上为了能试而必需的开关、状态和「Snug 正在运行」检测；第 2～4 步另写计划）

## Global Constraints

- 只有 `bash scripts/verify.sh` 算通过；不得用会吞退出码的写法拼校验（CLAUDE.md §4）。
- `upstream/` 里的文件与 Snug v2.16.5（提交 `969b978041df7b57d92825d77cbf88c2866d1da7`）逐字节相同，改动只写进 `snug.patch`。
- 组件要求 macOS 14；主程序仍是 `LSMinimumSystemVersion` 11.0，低版本上开关置灰。
- 开关默认关；关着时不启动组件。
- 组件的数据目录 `~/Library/Application Support/FesilentMouse/phone-screen/`，日志 `~/Library/Logs/FesilentMouse/phone-screen.log`；不写 Snug 的目录。
- 屏幕名字是「手机屏」，序列号用 `190_000_108 / 118 / 128`（Snug 用 `200_000_108` 起和 `200_100_000` 起，不能重）。
- 用户看得到的文字不出现「Snug」，只有「Snug 正在运行」这一处例外；版权声明保留。
- 不带：桌面模式、截图入口、设为主屏、更新、菜单栏图标、欢迎页、设置窗口。
- 本机没有 Xcode，用命令行工具配 `MacOSX26*.sdk`；CI 的 macos-15 用 `/Applications/Xcode_26.3.app`。
- `mouseshare.log*` 以外的文件会进同一个日志目录：凡是「取最新日志」的脚本必须只认 `mouseshare.log*`。

## Review Focus

1. 主程序被强制结束（管道断开）：组件要自己把窗口放回去、撤掉屏再退出，不能留下看不见的屏。→ Task 3 测试 `本软件退出时组件自己收尾`，Task 6 实测。
2. 旧组件还在收尾时新组件启动（更新本机、快速关开开关）：两份组件不能同时建屏。→ Task 2 `InstanceLock`，Task 6 实测连续关开。
3. Snug 正在运行：不建屏、不接管手势，等它退出后自动开始。→ Task 3 测试 `冲突和缺授权优先于连接状态`、`让位退出马上再启动一份等着`，Task 6 实测。
4. 组件反复崩溃：最多重启 3 次，之后停下并显示原因，不能无限重启。→ Task 3 测试 `反复退出就停下说明原因_关了再开重新来过`。
5. Snug 的设置文件缺失、损坏，或用的是平板、桌面模式、多块屏：导入不能失败，得到一块可用的触摸屏。→ Task 2 测试 `导入…`。

---

### Task 1: 源码、补丁与编译脚本

**Files:**
- Create: `helpers/phone-screen/upstream/`（`LICENSE`、`VERSION`、`Assets/device-models.json`、留用的 `Sources/**`、`Tests/**`）
- Create: `helpers/phone-screen/snug.patch`、`Package.swift`、`README.md`、`upstream.sha256`
- Create: `scripts/phone-screen.py`
- Modify: `scripts/verify.sh`（加 `python3 -B scripts/phone-screen.py check`）

**Interfaces:**
- Produces: `python3 -B scripts/phone-screen.py check|build|test|refresh`；`build` 把组件 App 放到 `target/phone-screen/PhoneScreen.app`，并在标准输出最后一行打印它的路径。

不带的上游文件：`Sources/Snug/{main,Debug/*,Desktop/*,Update/*}`、`Sources/Snug/App/{AppDelegate,LegacyApp}`、`Sources/Snug/UI/{AboutView,HelpLink,LegacyNotice,ResolutionWindow,ScreenSheets,SettingLabel,SettingsWindow,StatusBarController,UpdateViews,WelcomeWindow,WindowRouter,NSWindow+Hosting}`、`Sources/SnugRelease`、`Vendor`、`cli`、`design`、`docs`。

- [x] **Step 1:** 从草稿目录的 v2.16.5 拷入留用文件，`upstream.sha256` 记下每个文件的校验和。
- [x] **Step 2:** 写 `phone-screen.py check`：校验和一致；补丁能干净地打上；打上补丁后，界面文字里不再有「Snug」。先故意改坏一个上游文件，确认 `check` 报错并指出文件名，再改回。
- [x] **Step 3:** 写 `build`：准备副本 → 打补丁 → `swift build -c release --arch arm64` → 组装嵌套 App → 去掉符号。选开发包的规则：`xcode-select -p` 指向命令行工具时用最新的 `MacOSX26*.sdk`，指向 Xcode 时用它自带的；找不到就停下并写明缺什么。
- [x] **Step 4:** `python3 -B scripts/phone-screen.py build`，Expected: 退出码 0，`target/phone-screen/PhoneScreen.app/Contents/MacOS/fesilent-phone-screen` 存在。
- [x] **Step 5:** `python3 -B scripts/phone-screen.py test`，Expected: 上游测试全部通过。

### Task 2: 组件的启动代码

**Files:**
- Create: `helpers/phone-screen/Sources/{main,HelperDelegate,Bridge,Conflicts,InstanceLock}.swift`
- Create: `helpers/phone-screen/Core/{PhoneScreenConfig,BridgeMessages}.swift`（纯逻辑，单独的目标 `PhoneScreenCore`，可测）
- Test: `helpers/phone-screen/Tests/PhoneScreenCoreTests/*.swift`

**Interfaces:**
- 环境变量：`FESILENT_PHONE_DATA`（数据目录）、`FESILENT_PHONE_LOG`（日志文件），缺省用 Global Constraints 里的路径。
- 参数：无（正常）、`--preview-screens`（不等远程就建屏）、`--check`（打印一行 JSON 后退出）、以及上游自己用的 `--set-mode / --restore-mode / --turn-on / --check-remote / --dump-remote`。
- 标准输出，一行一条：
  `{"kind":"state","trusted":true,"phase":"waiting|connected|reconnecting","device":"iPhone 17 Pro Max","zoom":4,"controllers":["…"],"remote":"UU远程","screen":"off|preparing|ready|failed","watching":false,"conflict":"Snug"|"UU远程伴侣"}`
  `remote`、`conflict` 没有时整个字段不出现；`watching` 是「手机此刻看的就是手机屏」。
- 退出码：0 正常；10 让位给刚启动的 Snug，主程序马上再启动一份等着，不算出错；4 上一份 30 秒没退出；3 设置写不进；2 参数不对。
- 标准输入，一行一条：`{"command":"quit"}`、`{"command":"quitConflict"}`。读到结尾等同 `quit`。
- `PhoneScreenConfig.prepare(_:importing:) throws -> Origin`：自己的设置没有时照搬 Snug 的，写好后总是恰好一块开着的触摸屏。

- [x] **Step 1:** 写测试：`导入沿用型号字号置顶`、`导入平板也能用`、`桌面模式改成触摸`、`多块屏只取一块`（优先开着的竖屏手机）、`没有文件用默认`、`损坏文件用默认`、`不带主屏截图程序坞设置`、`序列号不与Snug重复`、`状态消息往返`、`未知命令忽略`。
- [x] **Step 2:** 跑测试确认失败，再实现，再确认通过。
- [x] **Step 3:** 写 `main.swift` 与 `HelperDelegate.swift`（照上游 `AppDelegate`，去掉菜单栏、窗口、更新、登录项）。`--check` 打印 `{"kind":"check","trusted":…,"os":"26.x","conflict":…,"remotes":["UU远程"]}`。

### Task 3: 主程序启动、停止与重启

**Files:**
- Create: `crates/app/src/phone_screen.rs`（仅 macOS）
- Modify: `crates/app/src/{main,cli,config,ui}.rs`

**Interfaces:**
- `Config.phone_screen: bool`（serde default = false，不升 `config_ver`）
- `Spec { helper: Option<PathBuf>, data, log, os_major, timing }`，`Spec::current(log_dir)` 按本进程所在的 App 包定
- `PhoneScreen::new(spec: Spec, notify: impl Fn() + Send + 'static)`、`set_enabled(&self, bool)`、`quit_conflict(&self)`、`snapshot(&self) -> Snapshot`；丢下它就是让组件收尾
- `enum Phase { Off, Unsupported, Starting, NeedsPermission, Conflict(String), Waiting, Connected, Reconnecting, Failed(String) }`，`Snapshot { phase, device: Option<String>, remote: Option<String>, watching: bool }`
- `fn restart_after(exits: &[Instant], now: Instant, delays: &[Duration]) -> Option<Duration>`：2 分钟内第 1～3 次退出分别等 2、5、10 秒，第 4 次放弃
- `--phone-screen-check`：启动组件的 `--check`，把那行 JSON 原样打印，退出码 0 表示已授权
- `--phone-screen-preview`：不等手机连入，用组件的 `--preview-screens` 建屏约 10 秒再撤掉，退出码 0 表示屏建成了、组件也正常退出；设置放临时目录，不碰用户的

- [x] **Step 1:** 写测试（用 `/bin/sh` 假组件）：状态行更新快照、坏行不影响后续、关开关后进程结束、不肯走的就结束掉、关了马上又打开、让位不算出错、反复退出就停、间隔够久重新计数、旧系统不启动、缺组件给出原因。写完故意改坏实现，确认各自会失败。
- [x] **Step 2:** 跑测试确认失败，实现，确认通过。
- [x] **Step 3:** `ui.rs` 持有 `PhoneScreen`，启动时按配置打开；预览模式不启动组件。

### Task 4: 「使用偏好」里的「手机屏」卡片

**Files:**
- Create: `crates/app/src/ui/page_phone.rs`（仅 macOS）
- Modify: `crates/app/src/ui/page_controls.rs`、`scripts/ui-snapshots.py`（加一页 `controls-phone`）、`docs/FESILENT-UI.md`（入口清单的「使用偏好」一行补上手机屏）

- [x] **Step 1:** 改前 `python3 scripts/ui-snapshots.py capture before-1095`。
- [x] **Step 2:** 卡片放在「屏幕与外设」之后，只在 macOS 显示。标题「手机屏」，说明「手机用 UU远程 连入这台 Mac 时，自动多出一块和手机一样大的屏幕。」，开关「开启手机屏」，状态一行。各阶段的文字：
  - 等待：`等待手机连入 · iPhone 17 Pro Max`
  - 连着：`手机正在使用 · iPhone 17 Pro Max`；看的还是主屏时：`手机已连入，在 UU远程 的屏幕列表里选「手机屏」`
  - 断开重连：`连接断开，等手机重新连入`
  - 冲突：`Snug 正在运行，先退出它才能开启`，按钮「退出 Snug」
  - 缺授权：`需要辅助功能授权`，按钮「前往授权」
  - 失败：原因原文；旧系统：`需要 macOS 14 或更新`，开关置灰
- [x] **Step 3:** 预览变量 `FESILENT_UI_PREVIEW_PHONE=waiting|picking|connected|reconnecting|conflict|permission|failed|unsupported`，逐个截图检查；再与改前对比，只允许这一页变化。

### Task 5: 打包与 CI

**Files:**
- Modify: `scripts/build-macos-app.sh`、`scripts/verify-package.py`、`scripts/lib/mac-session.sh`、`.github/workflows/build.yml`、`NOTICE.md`、`SPEC.md` §4 与 §6、`REQUIREMENTS.md`

- [x] **Step 1:** `build-macos-app.sh` 先编组件，放进 `Contents/Helpers/PhoneScreen.app`，先签组件、再签外层；正式包两层都要 Hardened Runtime 和时间戳。
- [x] **Step 2:** `verify-package.py` 要求组件存在、签名有效、带 `LICENSES.txt` 和机型库、版本与主程序一致。先拿不带组件的旧包跑一次，确认会报错。
- [x] **Step 3:** `latest_log` 只认 `mouseshare.log*`；先造一个更新的 `phone-screen.log` 确认旧写法会取错。
- [x] **Step 4:** CI 的 Mac 作业设 `FESILENT_PHONE_DEVELOPER_DIR=/Applications/Xcode_26.3.app/Contents/Developer`（只管组件，主程序照用默认的 Xcode），编组件并跑它的测试。

### Task 6: 真机验证与安装

- [x] **Step 1:** 用 `open` 启动 `dist` 里的新包跑 `--phone-screen-check`，Expected: `"trusted":true`（证明只需授权一次）。为假就停下，改走「再授权一次」的方案并告诉用户。
  - 结果：`"trusted":true`；同一份包直接在终端里运行是 `false`，说明系统确实把组件的权限算在本软件头上。
- [x] **Step 2:** 同样方式跑 `--phone-screen-preview`，看手机屏上线、撤掉；量组件的内存和 CPU。
  - 结果：从启动到屏建好约 1.5 秒（540×950 点、2 倍，对应 iPhone 17 Pro Max），撤掉后屏幕列表恢复原样，主屏一直没变。内存约 40 MB，建好后 CPU 约 0.1%。
  - 从外置盘运行时，系统会多问一次「可移除宗卷」；装在「应用程序」里没有这个问题。
- [x] **Step 3:** 屏建好时强制结束主程序，确认组件自己收尾退出；两份组件前后脚启动，确认不会同时管屏。
  - 结果：主程序没了之后 0.4 秒撤屏、1.4 秒退出；后启动的一份等到前一份退出才开始。
  - 没测到：运行中又打开 Snug 时让位（退出码 10）。用户的 Snug 一直开着，不去关它；假组件的测试覆盖了主程序那一侧。
- [ ] **Step 4:** `bash scripts/verify.sh`，提交，`bash scripts/install-local-mac.sh F-1095`。
- [ ] **Step 5:** 请用户退出 Snug、打开开关、用手机试一次。
