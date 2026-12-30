# MouseShare 技术自检报告

| 项目 | 内容 |
|---|---|
| 文档版本 | v1.0 |
| 日期 | 2026-06-12 |
| 性质 | 对 REQUIREMENTS.md / DEVELOPMENT.md v1.0 的联网调研自检；所列修正已同步回两份文档 |

本报告逐项列出：**问题描述 → 证据来源 → 影响 → 修正措施**。按严重程度排序。

---

## A. 高危问题（不修正会导致产品不可用或损坏用户系统体验）

### A-1 macOS 权限被运行时撤销 → 整机键鼠冻结

- **问题**：原文档只处理"首次授权引导"，未处理运行中权限被撤销的场景。Deskflow 实测（[issue #9562](https://github.com/deskflow/deskflow/issues/9562)）：若用户在 grab 生效期间于系统设置中撤销"辅助功能"权限，event tap 注入失效但 grab 仍在拦截本机输入，导致 **Mac 本机键鼠完全失灵**，用户只能强制重启。
- **影响**：最严重的故障模式——软件把用户的电脑"锁死"。
- **修正**：平台层增加**权限看门狗**：每 2s 调用 `AXIsProcessTrusted()` 检测；一旦变为 false，立即按固定顺序执行 ①停止 grab ②`release_all()` ③禁用 tap ④弹系统通知。该顺序与断连回退（FR-605）共用同一段"安全回退"代码路径，并列入浸泡测试必测项。已写入 DEVELOPMENT.md §3.2。

### A-2 macOS event tap 被系统禁用的触发条件不止 timeout

- **问题**：原文档只提到 `kCGEventTapDisabledByTimeout`。调研证实睡眠/唤醒会触发 `kCGEventTapDisabledByUserInput`（Deskflow 日志 "quartz event tap was disabled by user input"，[issue #8249](https://github.com/deskflow/deskflow/issues/8249)），不处理则唤醒后无法再切换屏幕。
- **修正**：tap 回调中对**两种**禁用事件均调用 `CGEventTapEnable` 重启，并打日志计数；连续频繁禁用（>3 次/分钟）说明回调阻塞，需上报错误而非死循环重启。已写入 DEVELOPMENT.md §3.2。

### A-3 Windows 低级钩子被静默移除且**无任何通知**

- **问题**：原文档写"监测钩子存活"，但未给出可行方法。微软文档确认：回调超时（Win10 1709+ 上限固定 1000ms）后钩子被**静默移除，应用无从得知**（[LowLevelKeyboardProc 文档](https://learn.microsoft.com/en-us/windows/win32/winmsg/lowlevelkeyboardproc)）。"检测存活"本身不可实现。
- **修正**：改为**主动重装策略**——看门狗线程对比"Raw Input 收到事件的时间戳"与"钩子收到事件的时间戳"，若 Raw Input 持续有事件而钩子超过 2s 无事件，判定钩子已被摘除，执行 Unhook+重装。Raw Input 注册（`RIDEV_INPUTSINK`）不会被系统移除，天然适合做参照源。已写入 DEVELOPMENT.md §3.1。
- **落地状态**：2026-06 写明对策后**未实现**（T-107 标题含「看门狗」却已标完成），直到 2026-12-11 用户回报「键盘时有时无」才由 F-1054 落地（Raw Input 物理按下与钩子对账，连续漏 2 个即重装 + 捕获线程 TIME_CRITICAL）。教训见 docs/RETRO-2026-12.md R4：对策必须对应到任务号并跟踪到落地。
- **2026-12-12 复发（F-1063）**：看门狗反复重装仍收不到按键，而 Raw Input 照常收到——钩子并未被摘除，「漏键 = 被摘除」的假设不完整。疑为前台窗口属管理员权限程序（UIPI：普通权限进程的低级钩子收不到发往高完整性窗口的输入）。已改为重装一次无效即停止重装并记录前台窗口与权限，待真机日志确认。

### A-4 鼠标移动用"相对位移 + 不可靠 Datagram"会产生位置漂移

- **问题**：原协议 `MouseMove{dx,dy}` 走 QUIC Datagram。丢包 = 丢位移，累计误差使控制端"影子位置"与被控端实际光标位置逐渐失配；且 Datagram 乱序会造成轨迹抖动。
- **修正**：协议改为**绝对影子坐标**：控制端维护影子光标 `(x,y)`（被控端虚拟屏幕坐标系），Datagram 发送 `MouseMove{seq,x,y}`；被控端丢弃 seq 旧于已处理值的帧。丢包只丢中间轨迹点，最终位置永远正确，无累积误差。按键事件（可靠流）中冗余携带当前影子坐标，注入按键前先校正位置，杜绝"还没移动到位就点击"。已重写 DEVELOPMENT.md §4.2/§4.3。

---

## B. 中危问题（功能缺陷或体验损伤）

### B-1 macOS 光标 warp 后系统抑制输入 0.25s

- **问题**：原文档提到"warp 后系统会抑制一次 delta，需补偿"，不准确。实际行为：`CGWarpMouseCursorPosition` 后系统**抑制硬件事件约 0.25 秒**（[参考](https://www.colincornaby.me/2023/02/mac-games-and-cursor-warping-weirdness/)），表现为控制对端时鼠标周期性卡顿。
- **修正**：创建专用 `CGEventSource` 并调用 `CGEventSourceSetLocalEventsSuppressionInterval(src, 0)`，或 warp 后立即 `CGAssociateMouseAndMouseCursorPosition(true)`。已写入 DEVELOPMENT.md §3.2。

### B-2 切换瞬间光标跳变（Deskflow 现行 bug 的教训）

- **问题**：Deskflow [issue #9779](https://github.com/deskflow/deskflow/issues/9779)：macOS 端 leave 时未把光标 warp 回屏幕中心、未重置位置参考点，导致切回时光标跳变一段向量。
- **修正**：在控制权状态机中把"进入/退出 REMOTE"的平台动作定义为**固定顺序的事务**（见 DEVELOPMENT.md §2.3 修订）：进入 = warp 中心 → 记录参考点 → grab → 隐藏光标；退出 = 解除 grab → warp 到返回位置 → 显示光标 → 双端 release_all。热键切换与边缘切换共用同一事务代码。

### B-3 键盘布局不一致时按位置转发会输出错字

- **问题**：HID/scancode 按物理位置转发，在两端布局一致（如都是 QWERTY+简中）时正确；若一端 AZERTY/Dvorak/西语死键布局，同一物理键在两端字符含义不同（Barrier [issue #134](https://github.com/debauchee/barrier/issues/134) 即此类问题）。死键组字也依赖被控端布局。
- **修正**：v1.0 明确声明**要求两端键盘布局一致**（写入需求文档 §5 边界），设置页检测两端布局并在不一致时警告；布局感知映射（控制端 keycode→字符→被控端反查 keycode）列入 v1.1。风险表已更新。

### B-4 UAC 安全桌面"做不到"的表述不准确

- **问题**：需求文档原写"UAC 安全桌面无法接收注入输入（操作系统安全机制）"。调研发现 Synergy 通过 **"Elevate: Always"（以服务方式提权运行）** 可在 UAC 提示期间继续控制（[Synergy 官方说明](https://symless.com/synergy/help/how-to-make-synergy-work-with-uac-prompts)）。即：普通用户进程做不到，Windows 服务（SYSTEM 上下文 + `SetThreadDesktop` 切到 Secure Desktop）可以做到。
- **修正**：v1.0 维持不支持（服务架构复杂度高、安全面扩大），但需求文档 §5 改为"v1.0 不支持，可经 Windows 服务实现，列入 Roadmap v1.2 评估"，避免误导后续开发者"技术上不可能"。

### B-5 mDNS 在 Windows 上常被防火墙拦截

- **问题**：原文档未考虑 Windows 防火墙默认可能拦截 UDP 5353 入站及应用自身监听端口，导致"自动发现"在相当比例用户机器上静默失败。
- **修正**：①MSI 安装器添加防火墙入站规则（mDNS UDP 5353 + 应用 QUIC 端口）；②发现失败 10s 后 UI 主动提示切换"手动输入 IP"并给出防火墙排查指引。另注明 [mdns-sd crate](https://github.com/keepsimple1/mdns-sd) 仍标记为 beta，集成测试需覆盖。已写入 DEVELOPMENT.md §3.1/§7。

### B-6 剪贴板 HTML/图片格式互转需要明确算法

- **问题**：原文档只写了格式对应关系。实际上 Windows 的 `CF_HTML` 是带 `Version/StartHTML/EndHTML/StartFragment/EndFragment` 头部的特殊封装格式（[微软文档](https://learn.microsoft.com/en-us/windows/win32/dataxchg/html-clipboard-format)），与 macOS `public.html`（纯 HTML）不能直接互拷。
- **修正**：协议统一传**纯 HTML fragment（UTF-8）**：Windows→发送前按字节偏移剥离 CF_HTML 头部取 fragment；←接收时生成头部封装写回。图片统一传 PNG：Windows 端 `CF_DIB(V5)`↔PNG 双向转码（注意 DIB 自上而下/自下而上行序与 BITMAPV5 alpha），macOS 端原生支持 `public.png`。已写入 DEVELOPMENT.md §5.2。

### B-7 macOS 开发期间 TCC 权限反复失效

- **问题**：辅助功能/输入监控授权与代码签名绑定。开发中每次重新编译的 ad-hoc 签名都不同，TCC 会认为是"新程序"，导致权限反复失效甚至出现"已勾选但实际无效"的假授权状态（[参考](https://danielraffel.me/til/2026/02/19/cgevent-taps-and-code-signing-the-silent-disable-race/)）。
- **修正**：开发规范要求：本地构建统一用稳定的 Developer ID 证书（或自建开发证书）签名；权限异常时用 `tccutil reset Accessibility <bundle-id>` 重置。已写入 DEVELOPMENT.md §12 上手指南。

### B-8 macOS 合成鼠标事件不会被自动识别为双击

- **问题**：被控端用 `CGEventPost` 注入鼠标按键时，macOS **不会**像 Windows（SendInput）那样按时序自动合成双击。若不显式设置 `kCGMouseEventClickState` 字段（1=单击 / 2=双击 / 3=三击），应用只收到两次独立单击 → "双击打开文件/文件夹"等行为失效。
- **修正**：注入端（`platform-macos/inject.rs`）按"与上次同键点击的时间间隔（≤500ms）+ 位移（≤5px）"推导连击计数，在按下与对应抬起事件上设 `kCGMouseEventClickState`。因协议 `MouseButton` 未携带 clickCount，故在注入侧重新推导（捕获侧 LAN 低延迟，inter-arrival ≈ 真实间隔）。`derive_click_count` 抽为纯函数单测覆盖。

### B-9 macOS 强制退出(⌘⌥⎋)等系统符号热键不响应合成事件

- **问题**：被控 mac 用 `CGEventPost` 注入 ⌘⌥⎋ 不会弹出「强制退出应用程序」窗。普通快捷键（⌘C/⌘W，由前台 App 读事件 flags）注入有效；但 Force Quit 是系统级"符号热键"，macOS 对合成事件过滤（安全行为），不触发。
- **修正**：注入端（`platform-macos/inject.rs`）检测到 Esc 按下且按住 ⌘⌥ 时（`is_force_quit`），改经 `osascript`「tell System Events to key code 53 using {command down, option down}」触发——System Events 注入走系统认可路径，实测可弹窗。首次触发弹一次「控制"系统事件"」自动化授权(TCC Automation)，允许后长期生效（属 H-1 类一次性授权）。`is_force_quit` 抽纯函数单测覆盖。

### B-10 macOS Finder 复制文件的 `public.file-url` 是文件引用(/.file/id=)而非真实路径

- **问题**：Finder Cmd+C 复制文件时，`NSPasteboard` 的 `public.file-url`（含 `NSPasteboardItem.stringForType(NSPasteboardTypeFileURL)`）返回的是**文件引用 URL** `file:///.file/id=NNN.MMM`，**不是可直接打开的路径**。直接当路径用会：① 文件名变成 `id=NNN.MMM`（错）；② 打开该引用路径失败/读到错误数据 → 跨机传文件后**文件名与内容全错、二进制(exe)直接传不过去**。osascript 设置的 file-url 恰是真实路径形式，故早期单测未暴露。
- **修正**：`MacClipboard::read_files()` 改为**优先读 `NSFilenamesPboardType`** 属性列表——Finder 同时提供的**真实绝对路径**数组；`public.file-url` 仅作非 Finder 来源的回退。本机真实 Finder Cmd+C 实测 read_files 返回真实路径 `/Users/.../x.txt`。

### B-11 macOS WindowServer 对越界坐标的合成事件不做边缘判定（差一即失效）

- **问题**：屏幕高 H 的合法光标坐标是 `[0, H-1]`；硬件光标被系统钳在 H-1，但合成事件可携带 y=H 的越界坐标。WindowServer 会移动光标，却**不对越界坐标做「边缘唤出」判定**——自动隐藏的程序坞/全屏菜单栏等永远不出现，且无任何报错。影子光标若钳在 `[0, H]` 闭区间（差一），贴边注入即恒为 y=H → Dock「时好时坏」（偶发成功是穿越途中 H-1 过渡事件驻留凑成）。delta 字段、CGWarpMouseCursorPosition 均与此无关（T-610 两轮盲改方向全错的教训）。
- **定位方法（可复用）**：三步隔离——① 独立小工具 `CGEventPost` 贴边合成事件做变体矩阵（delta/warp/频率组合）；② listen-only CGEventTap 抓真实注入流对比（注意 macOS 15 下 CGWindowList 的 Dock owner 名是本地化的「程序坞」、bounds 被打码但 layer=20 窗口的 `kCGWindowIsOnscreen` 真实可用作 Dock 可见性判定）；③ 用差异变量做判别实验。y=900 恒失败、y=899 恒成功，一次定位（T-616）。
- **修正**：`core/layout.rs clamp_to_rect` 上界改 `w-1`/`h-1`（发端根治）；`platform-macos/inject.rs mouse_move_to` 注入前防御性钳回 `[bounds, bounds+size-1]`（对端旧版本也不复发）。

### B-12 Windows 隐藏窗口收不到 WM_PAINT（「画完首帧再显示」永远不显示）

- **问题**：winit `request_redraw` 在 Windows 上依赖 WM_PAINT，而隐藏窗口不会收到 WM_PAINT。拖放图标按「先画首帧、画完再显示」实现，在 Windows 上永远停在隐藏态；macOS 不受影响，所以本机看不出（T-508，2026-12-10 真机回报）。
- **修正**：浮层一律**先显示再重绘**（穿越浮层早已如此，新代码没复用）。新加的透明浮层先照抄 `ui/crossing_overlay.rs` 的显示顺序。

### B-13 winit 0.30 分层窗口与 WGL 透明检测（F-1044 / F-1045）

- **问题**：WGL 不报告 `supports_transparency()`，按它过滤会把唯一可用的 alpha 配置拦掉；`set_cursor_hittest(false)` 给窗口加了 WS_EX_LAYERED 却不调用 SetLayeredWindowAttributes，分层窗口完全不显示。
- **修正**：按透明能力排序选配置（有 8 位 alpha 即可，DWM 按 alpha 合成）；浮层配置时补调 SetLayeredWindowAttributes。新浮层统一走 `create_gl_window`。

### B-14 平台回调里持锁调用会同步回调本线程的 API → 重入死锁

- **问题**：Windows 窗口过程持有 `Mutex` 时调用 `SetWindowPos`，后者同步向本线程窗口发消息、重入同一窗口过程再次加锁 → 死锁（drag_source，出包前自查拦下）。OLE `IDropTarget` 回调、钩子回调同理。
- **修正**：锁内只做决定（产出动作枚举），**释放锁后**再操作窗口；COM 回调里不操作窗口，改投递消息。

### B-15 macOS 拖放会话只在「指针移动进入」时更新落点窗口

- **问题**：把接收窗口移到静止光标下再注入左键抬起，拖放会话仍以旧落点结算，不会调用新窗口的 draggingEntered → 接不住（T-508，日志「接收窗口未接住拖放」）。
- **修正**：窗口就位后在窗口内注入几次轻微拖动，收到 winit HoveredFile 后再原地抬起；未进入则先 Esc 再抬起，绝不让文件落到下面的窗口/桌面。

### B-16 GLSL 运行期才暴露的错误

- **问题**：负底数 `pow` 结果未定义（部分驱动 NaN，F-1051）；`half` 是保留字（图标着色器编译失败）。静态检查与单测都看不到。
- **修正**：改动着色器或 GL 窗口后，必须本机跑一次预览冒烟（`FESILENT_UI_PREVIEW=mac` + 相应演示变量）并检查日志无「GL error / 不可用」。

### B-19 新浮层在请求处当场绘制会让主窗口报 GL_INVALID_OPERATION

- **问题**（F-1067 二期参考线浮层，2026-12-13 预览冒烟）：在处理显示请求的函数里直接调用浮层 `draw`（其中首次 `show_native`），随后主窗口那一帧 egui 报 `vao.rs bind_vertex_array: GL_INVALID_OPERATION`，6/6 复现；改成请求处只置「待画」标记、在 `about_to_wait` 里统一 `draw` 并紧接着记 `current_overlay` 后，6/6 无报错。拖动图标本来就是这种写法，所以没出过问题。
- **规则**：新浮层照拖动图标：创建前确认主窗口 GL 已初始化；显示请求只改状态，绘制放在事件循环统一位置，画完立即更新 `current_overlay`。改浮层后必须跑预览冒烟并 grep `GL error`。

### B-17 NSIS 版本资源只接受纯数字四段

- **问题**：`VIProductVersion "0.2.4-dev.0"` 编译失败。
- **修正**：安装脚本分别传 `VERSION`（展示用）与 `VERSION_NUM`（去掉后缀的 x.y.z）。
- **另一个坑**：makensis 默认把工作目录切到 .nsi 所在目录，脚本里的相对路径与命令行传入的相对路径都以它为基准（首次 CI 把图标解析成 `scripts\scripts\..`）。脚本内路径写成相对 `scripts\`，命令行的 EXE / OUTFILE 传绝对路径。本机无 NSIS 时这类错误只能等 CI 暴露——要改安装脚本，先在本机装 makensis 编一次。

### B-18 推送 `.github/workflows` 需令牌带 `workflow` 权限；gh 设备授权需在终端完成轮询

- **问题**：OAuth 令牌只有 `repo` 时推送工作流改动被拒；`gh auth refresh -s workflow` 显示验证码后要在终端按回车才开始轮询，关掉终端或没回车即授权无效，三轮往返才成功。
- **修正**：改工作流前先 `gh auth status` 确认 scopes；需要授权时在后台运行 `echo | gh auth refresh -h github.com -s workflow` 并把验证码交给用户在浏览器输入，进程自行等待结果。

### B-21 逐帧改窗口尺寸时要自己同步 GL 画布

- **问题**（胶囊展开 / 收起形变，2026-12-16 逐帧存图）：每帧 `request_inner_size` 后窗口当场变大，但 macOS 上 winit 既不返回新尺寸、也不在本帧发 `Resized`，GL 画布仍是上一帧大小，画出来的外壳只占窗口左下角一块，每帧都慢半拍。
- **规则**：同一帧里改了窗口尺寸又要立刻绘制的，按缩放比例自己算出像素尺寸并 `gl_surface.resize`，不能等 `Resized`。托盘面板（F-1068）踩过同一类坑。验证动画用预览逐帧存图（`FESILENT_UI_PREVIEW_CAPSULE=morph` + `FESILENT_CAPSULE_FRAMES_DIR`），逐帧看外壳是否填满窗口。

### B-20 Windows CI 也会编译 ms-platform-macos（含测试）

- **问题**：CI 的 Windows 作业跑 `cargo test --workspace --target x86_64-pc-windows-msvc`，会编译 `ms-platform-macos` 和它的测试。只在 macOS 有实现的模块若没在 `lib.rs` 门控，Windows 上要么报「函数从未使用」（2026-12-14 电量去重），要么测试找不到函数（2026-12-16 文件映射）。本机 `verify.sh` 只对 `ms-platform-windows` 做 Windows 检查，查不出来。
- **规则**：在 `platform-macos` 新增模块时，`lib.rs` 里写 `#[cfg(target_os = "macos")]`（纯逻辑想在别的平台跑测试的写 `#[cfg(any(target_os = "macos", test))]` 并保证测试本身不依赖 macOS 实现）；`platform-windows` 同理。

### B-22 Windows 真机实测三项硬件与资源坑（2026-12-17）

- **竖屏副屏 EDID 宽高未随旋转对调**：EDID 始终记录面板原生横屏毫米值，90°/270° 旋转副屏（如 `1600×2560` 对应 `354×199 mm`）会触发 `plausible=false`。修正：`edid::orient_edid_mm` 按当前像素朝向校正物理宽高并补单测。
- **现代笔记本内建 OLED/eDP 屏误判为外接 DDC/CI**：独显直连 / MUX 笔记本（如 ROG Zephyrus G14 `ATNA40CU05-0`）的 `outputTechnology` 上报 `DISPLAYPORT_EMBEDDED (0xB)` 而非 `INTERNAL`。修正：`brightness.rs` 同时识别 `INTERNAL | DISPLAYPORT_EMBEDDED | LVDS | UDI_EMBEDDED`。
- **多 GL 上下文常驻内存与最小权限**：Windows 托盘常驻时不预先创建主窗口/拖放角标 GL 上下文，主窗口隐藏 15 秒 / 穿越浮层空闲 60 秒后释放并 `SetProcessWorkingSetSize(-1, -1)` 裁剪工作集；主窗口按 WGL `alpha_size >= 8` + `DwmExtendFrameIntoClientArea(-1)` 开启 Windows 11 原生 Mica；同时启动时检查 `is_running_elevated()`，提权运行打警告日志（后续拿到正式 Authenticode 签名证书后可改用 `uiAccess="true"` 替代整进程管理员权限）。


### B-23 本机物理移动的位移契约：光标被夹住时仍要算出真实位移（F-1087 / F-1088）

- **问题**：Windows 低级鼠标钩子里 `MSLLHOOKSTRUCT.pt` 是「当前光标 + 本次位移」，回调时光标还没动。旧实现非 grab 时用「上一次 `pt`」当基准：①光标顶在屏幕边上往外推，`pt` 每次越界一点而光标被夹住，算出的位移互相抵消（≈0），推不满穿屏蓄力、被控时推不出「收回」；②被控时对端注入挪动了光标、基准没跟着走，本机轻碰一下鼠标就算出整段位移，误判「人在本机」立即收回。两处互相掩盖：修好②（F-1087）后①才暴露（F-1088）。macOS 用事件里的 `kCGMouseEventDeltaX/Y`，天然满足契约。
- **契约**：送进引擎的本机 `MouseMove` 里，`dx/dy` 必须是设备真实位移（光标被夹在边上时仍非零，不含对端注入造成的光标位移），`ax/ay` 是光标真实位置。Windows 非 grab 时按 `pt − GetCursorPos()` 计算（`move_baseline.rs`，与 grab 分支同一原理）。
- **规则**：改动任一平台的移动事件计算，或引擎里消费 `dx/dy` 的逻辑（蓄力、背离清零、收回、方位建议），必须跑通 `crates/core/tests/crossing_matrix.rs`；新增一种「谁在控制 × 物理鼠标在哪 × 光标在边 / 角」的情形就加一格。

### B-24 macOS 对每个新的可执行文件都要先检查一遍，而且排队做（2026-12-24，F-1096，已落地）

- **问题**：手机屏的测试各自写一个 shell 脚本冒充组件，24 个测试并行时偶发「等 8 秒没等到」。实测这台 Mac：18 个内容不同的新脚本同时起，最慢一个 11.3 秒；同一个脚本同时起 18 次只要 0.9 秒；检查过的文件再起约 7 毫秒。也就是每个新文件约 0.45 秒，一个一个排队，跟机器忙不忙无关。
- **规则**：测试里要起外部程序的，把可执行文件固定成仓库里的一个（`crates/app/tests/fixtures/phone-helper.sh`），每个测试只写它要读的数据，不要每次生成新的可执行文件。改后这组测试从 8～12 秒降到不到 1 秒，连续 5 次都通过。
- **对用户的影响**：刚装好的新版第一次启动手机屏组件会多等约半秒，属正常。

### B-25 只装命令行工具时，Swift 6.4 偶尔找不到测试宏插件（2026-12-24，F-1098，已落地）

- **问题**：`swift test` 偶发编译失败，几十处「plugin for module 'TestingMacros' not found」，重跑一次又好。同一份代码从零编译：不写插件目录 5 次失败 2 次，明写目录 5 次都成功。装了完整 Xcode 的 CI 没有这个问题。
- **规则**：测试一律走 `python3 -B scripts/phone-screen.py test`，它会带上 `-Xswiftc -plugin-path`；不要直接敲 `swift test`。

### B-26 屏幕改分辨率时，macOS 会挪走我们的浮层，winit 又没有事件（2026-12-24，F-1099，已落地）

- **问题**：胶囊停在一块 2560×1440 的虚拟屏上，改成 1280×720 后窗口到了屏幕上沿之外（y = -692），改回 2560×1440 又落到了主屏上。winit 0.30 在 macOS 上不报「屏幕变了」，胶囊又只在自己变样时才摆放，于是一直停在错的地方。
- **规则**：常驻的浮层要自己核对位置。胶囊每秒算一次该在哪，和 `outer_position()` 差 2 个点以上就摆回去；日志「胶囊被挪走了，摆回原位」。临时浮层每次显示都重新摆，不受影响。
- **怎么验证**：自动测试量不到系统挪窗口。用 `CGVirtualDisplay` 建一块独立的虚拟屏（切它的分辨率要在另一个进程里做），让预览里的胶囊停上去，用 `CGWindowListCopyWindowInfo` 看真实位置，不用动用户的主屏。

### B-27 只在菜单栏的应用启动、退出时，系统不发通知（2026-12-25，F-1100，已落地）

- **问题**：手机屏组件靠 `NSWorkspace` 的 `didLaunchApplicationNotification` / `didTerminateApplicationNotification` 得知 Snug 走了。真机上 Snug 2 秒就退了，组件等了 21 秒没动。苹果文档写明：纯后台应用和 Info.plist 里有 `LSUIElement` 的应用，这两个通知都不发。同一个空应用实测：普通的启动、退出都收到，菜单栏的一次都没有。
- **规则**：要知道别的应用启动、退出，用 `AppWatch`（对 `NSWorkspace.runningApplications` 做键值观察），两种应用都收得到，退出后 0.05 秒内就知道。上游盯 UU远程 也是这么做的；它的 `AppActivityWatch` 用通知，只管有窗口的普通应用，不受影响。
- **怎么验证**：`AppWatchTests` 真的启动、退出一个菜单栏应用（测试自带的 `MenuBarStub`），撤掉修复就失败。

### B-28 远控只在连上那一刻选主屏，要它换屏得让正在传的那块消失（2026-12-25，F-1101，已实现，待真机确认）

- **问题**：手机用 UU远程 连上后先看到 Mac 主屏，要在它的「屏幕」菜单里手动选「手机屏」。有画面记录的 10 次 iPhone 连接里只有 1 次进了手机屏（9 次用 Snug、1 次用我们的），那次是显示器正好掉线 2.2 秒：掉线 0.4 秒后 UU 改传当时的主屏（手机屏），又过 0.2 秒定下来，显示器回来后也没跳回去。其余 9 次显示器都没掉线，画面一直在主屏。
- **怎么看它在传哪块屏**：系统一侧是 WindowServer 日志的 `WSDisplayStreamGetDisplay … displayID = N`（默认级别，隔天还查得到）。UU 一侧的 `SCDisplay initWithDict:` 单独一行只说明它列出了这块屏，开推（`startCaptureWithCompletionHandler`）前最后列出的那块才是在传的；组件按这个认，用 4 次真实连接的日志回放，和系统一侧一致。
- **藏屏的两种办法**：`SLSConfigureDisplayEnabled(false)` 关屏，程序退出后屏**不会**回来，不能用在用户的显示器上；`CGConfigureDisplayMirrorOfDisplay` 配 `kCGConfigureForAppOnly` 镜像，程序退出或被强杀后屏自己恢复。
- **对策（F-1101）**：手机屏建好、连上满 2 秒后，由短命的帮手进程（`ScreenMirror`）把别的屏镜像到手机屏，UU 改传后再留 1 秒就让它退出。不能由组件自己改屏幕配置：它要一直活着，而且管着虚拟屏的进程改过配置后，撤屏会拖几十秒。什么时候动手见 `AutoEnter`。
- **已实测**：两块虚拟测试屏上到点退出、叫停、强制结束三种都恢复。真显示器上走了两遍，一遍是平时的 3840x2160 60Hz，一遍是 UU 连上时改成的 2560x1440 50Hz（只对本次登录）：镜像 0.4～0.7 秒生效，叫停后约 0.2 秒恢复，分辨率由系统自己还原，4 个窗口都回到原位，显示器没有掉线，两台电脑没有因为镜像重连。
- **还不知道的**：镜像时 UU 会不会像掉线那次一样改传手机屏，只能用手机连一次确认。日志 `phone-screen.log` 里「自动进手机屏：成了 / 没成」之前有每一步的时间。

---

### B-29 虚拟显示器的尺寸列得太多，Windows 就不收这块屏，也不报错（2026-12-29，F-1124，已落地）
- **现象**：驱动装好了、状态正常，`\\.\DISPLAY2` 也在，可是屏一直不出现，接上时返回 −1（Windows Server 2025）或 −2（2022）。驱动自己的日志里没有错误。
- **原因**：GitHub 的两种 Windows 机器上，换不同个数的尺寸表各重启一次驱动：1、60、100 个都在 50 毫秒内出现，120 到 420 个都不出现；把 449 个拆成八组、每组 60 个，每组都行。所以是个数的事，和具体尺寸、我们自己的 EDID 都无关。
- **对策**：`phone_display::modes()` 每种高宽比只列一个，共 51 个，测试限定不超过 60 个。文字大小改用 Windows 的缩放：`scale_steps` 换算；缩放以后短边至少 600 点、长边至少 800 点，再大 Windows 不让选，所以宽至少 1200、高至少 1600 像素。

## C. 低危问题与确认项

### 2026-11-09 Mac普通移动与过渡定位的区分（F-1027）

旧Mac注入每个移动先CGEventPost再CGWarpMouseCursorPosition。0.2.4-dev只对普通移动省去额外warp；拖动保持旧路径，切屏入口/返回改用明确的内部WarpTo/mouse_warp_to，避免全局替换MoveTo时连带破坏过渡定位。屏内w-1/h-1钳制、delta、合成事件标记与拖动类型保留。纯回调回归可证明调用次数/顺序，但不能证明主观卡顿已消失；Dock/全屏菜单、点击、拖动仍须H-5。

内存CGEvent实验中，小数delta经setter后两个getter都读到整数，不能用它证明换Double getter就能改善鼠标精度，因此本批未改捕获getter。未向用户桌面发送该试验事件。

| 编号 | 内容 | 处理 |
|---|---|---|
| C-1 | 技术选型表列了 tray-icon crate，实际 [Tauri 2 已内建跨平台托盘 API](https://v2.tauri.app/learn/system-tray/)，无需额外依赖 | 已修正选型表 |
| C-2 | Windows 绝对注入须用 `MOUSEEVENTF_ABSOLUTE\|VIRTUALDESK` + 0–65535 归一化到**虚拟桌面**（`SM_XVIRTUALSCREEN` 系列），且进程必须声明 PMv2 DPI aware，否则混合缩放下坐标错位（[参考](https://filipvalentin.github.io/blog/2024/08/how-to-simulate-moving-the-mouse-cursor-through-winapi-multimonitor-setup)） | 原文档方向正确，已补齐公式与细节 |
| C-3 | macOS 权限澄清：`defaultTap`（可拦截）触发**辅助功能**授权；`listenOnly` 触发**输入监控**；辅助功能权限涵盖输入监控（[Apple 论坛](https://developer.apple.com/forums/thread/122492)）。我们用 defaultTap，故实际只需引导一个权限 | 已简化 §3.2 与 FR-803 表述 |
| C-4 | [lan-mouse](https://github.com/feschber/lan-mouse)（Rust 同类项目）的 capture/emulation 后端解耦设计与我们的 trait 设计一致，可放心参考；其 macOS 修复记录（修饰键捕获、双击判定、滚轮捕获、重复 key-release）直接转化为我们的测试用例 | 已纳入测试清单 |
| C-5 | lan-mouse 已知怪问题："Windows 端无物理鼠标连接时注入的光标不可见"——Windows 在无指针设备时默认隐藏光标 | 列入已知限制与 FAQ；可经注册表/模拟设备规避，v1.x 处理 |
| C-6 | 同类软件睡眠/唤醒断连是普遍痛点（Deskflow [#8263](https://github.com/deskflow/deskflow/issues/8263)），验证了 FR-604 的必要性 | 浸泡测试已覆盖 |
| C-7 | QUIC Datagram（RFC 9221）与连接迁移在 quinn 中均受支持，选型成立 | 无需修改 |

---

## D. 仍存在的开放风险（无法靠文档消除，需原型验证）

1. **QUIC 在用户实际路由器上的表现**：部分家用路由器对 UDP 限速/丢包严重。M2 里程碑结束前必须在真实 Wi-Fi 环境做延迟分布实测，决定是否启用 TCP 回退。
2. **macOS 后续版本收紧**：Apple 每年都可能调整 TCC/事件注入行为，无法提前规避，只能在 beta 周期回归。
3. **全屏游戏/专业软件**（使用 Raw Input 或 DirectInput 的程序）对注入事件的兼容性参差，v1.0 以"暂停共享"规避，不承诺兼容。

---

## 来源汇总

- Deskflow issues: [#9562](https://github.com/deskflow/deskflow/issues/9562), [#9779](https://github.com/deskflow/deskflow/issues/9779), [#8249](https://github.com/deskflow/deskflow/issues/8249), [#8263](https://github.com/deskflow/deskflow/issues/8263)
- 微软文档: [LowLevelKeyboardProc](https://learn.microsoft.com/en-us/windows/win32/winmsg/lowlevelkeyboardproc), [CF_HTML](https://learn.microsoft.com/en-us/windows/win32/dataxchg/html-clipboard-format), [MOUSEINPUT](https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-mouseinput)
- Apple 开发者论坛: [输入权限差异](https://developer.apple.com/forums/thread/122492)
- Synergy: [UAC Elevate 模式](https://symless.com/synergy/help/how-to-make-synergy-work-with-uac-prompts)
- Barrier: [布局不一致 issue #134](https://github.com/debauchee/barrier/issues/134)
- 其他: [cursor warp 抑制](https://www.colincornaby.me/2023/02/mac-games-and-cursor-warping-weirdness/), [TCC 签名竞态](https://danielraffel.me/til/2026/02/19/cgevent-taps-and-code-signing-the-silent-disable-race/), [多显示器 SendInput](https://filipvalentin.github.io/blog/2024/08/how-to-simulate-moving-the-mouse-cursor-through-winapi-multimonitor-setup), [Tauri 2 托盘](https://v2.tauri.app/learn/system-tray/), [lan-mouse](https://github.com/feschber/lan-mouse), [mdns-sd](https://github.com/keepsimple1/mdns-sd)
