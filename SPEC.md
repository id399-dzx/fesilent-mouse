# Fesilent Mouse 工程契约（SPEC）

> **Fork 修订（2026-10-19，用户要求更名与 UI 优化）**：下文保留上游历史契约便于溯源。当前显示名为 `Fesilent Mouse`，可执行文件名为 `fesilent-mouse`，版本 `0.2.4-dev`（本地候选；GitHub仍为0.2.3），macOS bundle id 为 `com.fesilent.mouse`。配置、设备身份、日志、接收文件与开机自启标识使用 `FesilentMouse`，不覆盖上游目录。Windows 默认用户安装位置为 `%LOCALAPPDATA%\Programs\FesilentMouse\`，也可直接运行免安装 EXE。crate 名、协议版本、UDP 53728、mDNS 类型和消息格式沿用上游。手动连接只接受局域网 IPv4 或 `IPv4:端口`，裸 IPv4 自动补 53728；非法地址在启动前拒绝。当前目录与 UI 设计详见 `docs/FESILENT-UI.md`。

> 本文件固化所有跨会话必须一致的命名、常量与接口契约。
>
> **Fork 交互与可靠性修订（2026-10-19，用户授权按 Deskflow 对比建议1–4推进）**：Linux按用户选择暂缓。配置仍为 `config_ver:1`，新增字段均有serde默认：`mac_control`默认false保留旧Mac从属行为；`shortcuts_enabled`、`switch_shortcut`、`lock_shortcut`；`onboarding_done`；`display_offset`默认0保留比例映射、非零为沿边物理像素；`devices`保存完整SHA256身份、名称、可选监听地址、四向位置和活动目标。记录不等同信任，trust.json仍独立pinning；单次一个活动会话，切换必须结束旧会话。无新依赖、协议版本/编号/端口不变。当前运行中的键鼠、控制、心跳共用持久可靠QUIC流。**2026-12-09（F-1035，用户要求继续全部优化）**：新增 ALPN `mouseshare/2`（本端偏好 v2、兼容 v1），线路格式、消息编号、端口均不变；两端协商到 v2 时，未按住鼠标键的 MouseMove 按本表走 Datagram，拖动与其余消息仍走可靠流，移动静止 40ms 后经可靠流补发最后一帧；v2 下控制端序号跨轮次连续、被控端不随 EnterScreen 清空序号门。任一端为旧版即协商为 v1，保持原全可靠流行为。**2026-12-09（F-1041，用户确认扩展协议）**：新增 ALPN `mouseshare/3`（偏好 v3→v2→v1），v3 = v2 + 消息 0x0C DeviceInfo `{form:u8, model:String}`：握手发完 ScreenInfo 后各发一次，供界面按真实机型绘制；form 0 未知/显示器、1 笔记本、2 一体机、3 小主机、4 塔式，未知编号按 0 处理；model ≤64 字符。只在协商到 v3 时发送，v1/v2 对端不会收到；端口与既有编号不变。**2026-12-10（F-1048，用户确认名称互通方案）**：新增 ALPN `mouseshare/4`（偏好 v4→v3→v2→v1），v4 = v3 + 消息 0x0D DeviceName `{name:String, yours:bool}`：`yours=false` 表示「我的名字」，连接后及本机改名时发送；`yours=true` 表示「我把你改名为」，接收端采用为本机名后以 `yours=false` 回报。离线改名在设备记录上记 `name_pending`（serde 默认 false），下次连接先推送，收到一致回报前不让对端旧名覆盖。name 清洗为 ≤40 字符。只在协商到 v4 时发送，v1–v3 对端不会收到；配置新增 `device_name`（serde 默认空，回落电脑名）。临时文件只自动清理带内部前缀和UUID的过期暂存，不再按扩展名删除任意文件。**2026-12-10（F-1053，用户确认「先隔离文件流量再做拖拽」）**：新增 ALPN `mouseshare/5`（偏好 v5→v4→…→v1），v5 = v4 + 声明本端主端点接受文件专用连接 ALPN `mouseshare-files/1`。两端协商到 v5 时，发送方从独立 UDP socket（DSCP CS1=8；Windows 经 qWAVE `QOSTrafficTypeBackground`）拨向对端主端点地址建立文件专用连接，只承载文件流（FileOffer/FileChunk/FileDone/FileCancel，线路格式与编号不变），对端只接受与本次会话主连接证书指纹一致的文件连接；拨号失败或对端 v1–v4 时文件仍走主连接。跨机键鼠在最近 400ms 内有收发时，文件发送限速 8 MiB/s 并改用 256 KiB 分块（接收端按偏移校验，不依赖块长）。端口与消息编号不变。**2026-12-10（T-508 拖放一期，同一授权）**：新增 ALPN `mouseshare/6`（偏好 v6→…→v1），v6 = v5 + 消息 0x0E DragDrop `{files: Vec<Uuid>}`：源端拖着文件穿过屏幕边缘、在对端松开左键后，经键鼠可靠流紧跟左键抬起发送，`files` 为随后文件流 FileOffer 的 id；接收端立即登记、在阻塞线程求光标下文件夹（资源管理器当前目录 / 桌面，解析不到落默认接收目录），这些文件落到该处且不写回剪贴板。对端 v1–v5 时不发 DragDrop，文件按粘贴式落到接收目录。**2026-12-10（T-508 双向，用户真机回报「物理鼠标接 Windows 时两向都拖不动」）**：新增 ALPN `mouseshare/7`（偏好 v7→…→v1），v7 = v6 + 消息 0x35 DragHold `{files: Vec<Uuid>}` 与 0x36 DragPull `{files: Vec<Uuid>}`，覆盖「拖放源是被控端」：被控端在对端注入左键按下时记拖放板序号，对端收回控制（ReleaseAll/LeaveScreen 先到）时若左键仍按着且开始了新的文件拖放，先注入 Esc 取消本机拖放（必须早于注入的左键抬起），暂存文件并发 DragHold；控制端在本机松开左键时登记并解析落点、回 DragPull，被控端再按 id 发文件。Windows 无全局拖放板：左键按下且拖动超过 8px（按下点不在屏幕边缘 24px 内）后，在虚拟屏幕四边放 2px、alpha 1 的置顶 OLE 拖放接收条，`DragEnter` 读 `CF_HDROP` 并递增代数作为「拖放板序号」，松手/穿越即收起；macOS 目标端经 CGWindowList 判断光标下窗口，Finder 窗口经 osascript 取目录（需 Finder 自动化授权）、无窗口即桌面。**2026-12-10（T-508 拖动反馈，真机回报「拖到对端后看不出带着文件，就移回去了」）**：新增 ALPN `mouseshare/8`（偏好 v8→…→v1），v8 = v7 + 消息 0x37 DragCarry `{files: u32}`：控制端带着文件进入被控端屏幕时发送，被控端在光标右下方显示跟随的文件图标（多个文件叠层并标数量），收到 DragDrop 或控制权离开时收起；「被控端为源」时控制端收到 DragHold 后在本机光标旁显示同样的图标，直到本机松手或回到源端。图标为独立透明 GL 浮层（与穿越提示共用窗口创建代码）。**2026-12-10（T-508 拖拽体验优化，用户真机回报「源端弹回、松手无反馈、跟随不顺、落点不准」，协议不变）**：①源端不再用 Esc 取消拖放：Windows 把光标临时移回边缘接收条并注入左键抬起，接收条 Drop 报 DROPEFFECT_COPY（不做文件操作），期间捕获钩子暂停拉回中心；macOS 由 UI 线程的近透明接收窗口（winit，接受文件拖放）移到光标下并注入拖动+抬起接住，被控端时先让注入器忘掉该左键，超时（Win 500ms / Mac 700ms）退回 Esc；②落地：图标停在落点，接收中显示进度环，完成后收缩淡出；落地后 Windows 经 `IFolderView::SelectAndPositionItems` 选中（桌面按松手处摆放），macOS 经 osascript 让 Finder 选中（桌面设 desktop position）；③图标窗口启动时预建、跟随 120 Hz；④落点：松手在子文件夹图标上时落进该子文件夹（Windows UI 自动化 / macOS AX 命中），落点结构 `DropTarget{folder, kind, point, window}`。**2026-12-11（F-1055，用户确认适配同系统组合）**：新增 ALPN `mouseshare/9`（偏好 v9→…→v1），v9 = v8 + 消息 0x0F PlatformInfo `{os: u8}`（0 未知、1 Windows、2 macOS、3 Linux，未知编号按 0 处理），握手时紧随 DeviceInfo 发送。两端系统相同时：不交换 Ctrl/Command（`swap_modifiers` 仅跨系统生效）；两台 Mac 互连时 Mac 不再默认从属，可从屏幕边缘发起控制、界面可编辑方位与连接方式（`mac_control` 仍用于 Mac+Windows 组合）。对端 v1–v8（未报告系统）时行为与旧版一致。**2026-12-11（F-1059，用户确认「能在移动消息里加时间戳」）**：新增 ALPN `mouseshare/10`（偏好 v10→…→v1），v10 = v9 + 消息 0x19 MouseMoveStamped `{seq:u32, x:f32, y:f32, sent_us:u32}`：语义与 0x18 MouseMove 完全相同（同一序号门、同样走 Datagram 或拖动时走可靠流），只多发送端本会话单调时钟的微秒数（u32 回绕）。两端协商到 v10 时控制端的移动一律以 0x19 发出（40ms 静止后经可靠流补发的兜底帧仍为 0x18、不带时间戳）；接收端在入口还原为 MouseMove 后交引擎，时间戳只用于统计单程延迟比窗口最小值多出的部分（两端时钟不同步，不做绝对相减）。对端 v1–v9 时仍发 0x18。**2026-12-13（F-1067，用户确认方案 C 并同意 v11）**：新增 ALPN `mouseshare/11`（偏好 v11→…→v1），v11 = v10 + 消息 0x1A DisplayPhysical `{monitors: Vec<MonitorPhysical{rect: Rect, width_mm: f32, height_mm: f32}>}`：握手发完 PlatformInfo 后各发一次（最多 16 块，多余截断），`rect` 与 ScreenInfo.virtual_rect 同一坐标系，毫米为 0 表示未知。发起穿屏的一端据双方尺寸按毫米换算 EnterScreen.ratio（默认沿边居中对齐，非零布局偏移按离开显示器密度换成毫米，落在对端边外贴最近端点）；接收端处理 EnterScreen 的方式不变。尺寸不可信（任一边不在 100–2000 mm 或毫米/像素宽高比相差超 15%）视为未知。任一端未知、对端 v1–v10 或配置 `physical_align`（serde 默认 true）关闭时按原比例 / 像素偏移换算。**2026-12-13（F-1067 二期，用户确认 A+B 并同意 v12）**：新增 ALPN `mouseshare/12`（偏好 v12→…→v1），v12 = v11 + 消息 0x1B AlignGuide `{edge: Edge, ratio: f32, on: bool}`：主控端在空间排列里拖动对端屏幕时发送（经守护 50ms 轮询，只发最新一条），对端在入口边 `edge` 的 `ratio` 处（语义同 EnterScreen）显示对齐参考线，`on=false` 收起，接收端 3 秒无更新自动收起。对端 v1–v11 时不发送，参考线只在本机显示。配置 `physical_align_pos`（serde 默认 0.5）范围放宽为 −0.5～1.5。**2026-12-16（F-1076，用户确认「走连接同步」）**：新增 ALPN `mouseshare/13`（偏好 v13→…→v1），v13 = v12 + 消息 0x1C PeripheralBattery `{own: Option<BatteryLevel{percent:u8, charging:bool}>, items: Vec<PeripheralLevel{name:String, percent:Option<u8>, estimated:bool, wired:bool}>}`：握手发完 DisplayPhysical 后各发一次，之后发送端每 5 秒对比本机缓存，读数变化才再发（经键鼠可靠流）；外设最多 12 个、名字 ≤40 字符，百分比夹到 100。原因：局域网组播被防火墙或路由器拦住时 mDNS TXT 里的电量到不了对端。接收端以连接报告优先于 mDNS 广播显示对端电量，新连接开始时清空上一次的报告；对端 v1–v12 时不发送，仍用 mDNS 广播。
> **修改本文件中任何条目须经人确认**（见 CLAUDE.md §2），修改后需全仓搜索同步引用处。

> **启动与连接修订（2026-10-20，用户要求重复启动统一窗口及自动地址/端口）**：当前开发候选版本 `0.2.2`。同一用户普通GUI启动使用应用目录内独占文件锁与鉴权loopback通知，重复启动恢复已有工作台；显式headless/回环、录制、自检和隔离预览不进入此实例范围。`config_ver:1`新增可选`port`字段，默认空表示监听UDP53728；自动显示本机物理网卡IPv4和监听端口；裸IPv4及IPv4后空冒号自动补53728，显式非零端口保留。配置路径、网络协议与已保存设备单活动会话规则不变。使用标准库文件锁，最低Rust声明1.89，无新增依赖。

> **正式分发门禁（2026-11-09，用户授权Oink对比后的优化）**：正式macOS构建显式使用`FESILENT_MACOS_RELEASE=1`，仅接受Developer ID Application，启用runtime/timestamp；可固定Team ID与证书hash。分发打ZIP前须通过版本/签名/公证票据/Gatekeeper检查，已公证App用`--macos-app`复用以免重建丢票据；上传公证仅显式命令执行。开发模式保留本机Apple Development构建，不能标为正式分发。本轮候选保留0.2.2元数据，未发布或替换已安装应用。

> **设备布局方案（2026-11-09，同批用户授权）**：`config_ver:1`新增默认空的`layout_profiles`，每项保存名称、完整已认证设备指纹及可选方位/偏移、可选连接目标；不保存地址、名称别名、信任或在线状态。名称1–40字符，最多20项。恢复只匹配当前设备清单，跳过已移除身份，保留新增设备及最新地址，验证整体方向冲突后一次提交，不自动复活设备/授予信任。应用时请求停止旧会话，原先启用且目标仍存在时等待旧会话完整退出后重连，传输中禁用。仍为单活动连接，不改协议或端口；真正多连接设计见`docs/FESILENT-MULTIPEER-DESIGN.md`，尚未实现。

> **精密滚动修复（2026-11-09，同批用户授权）**：既有`Scroll{dx,dy,precise}`消息不变。精密滚动在核心保留小数至平台API整数边界，每轴余量在换向、模式切换或`release_all`时清空；普通滚轮沿用原有整格倍率和四舍五入。此修复不引入多指手势、惯性阶段或新消息。

> **v0.2.3预览分发与本机更新（2026-11-09，用户明确要求更新GitHub及本地）**：当前版本更新为`0.2.3`。公开Windows包未作Authenticode签名，公开Mac包继续使用ad-hoc且未公证，不称正式签名发行；正式Developer ID/公证门禁保持启用条件不变。本机安装同源代码的独立包，固定当前已授权安装的签名证书，并验证满足旧designated requirement，避免换成公开ad-hoc包导致本机授权身份变化。保留旧包备份、用户配置/身份和旧GitHub资产；不自动重置TCC或代授予权限。

## 1. 命名与标识

> **Mac鼠标跟手修复候选（2026-11-09，用户报告Mac移动卡顿并授权优化）**：当前本地版本`0.2.4-dev`，GitHub公开版仍为0.2.3。普通移动与切屏/返回定位分为内部`Inject::MoveTo`和`WarpTo`，平台新增有默认实现的`mouse_warp_to`，不改任何wire消息。Mac普通移动只post，显式定位及拖动保留原post→warp；保留屏内最后像素钳制。可靠接收流只在被控且无鼠标按住时合并已到达、有限坐标、严格连续序号的绝对移动，首序号须与引擎门相接（首次无基准除外），每批至多64帧；按键/点击/控制/异常/EOF是边界，不等待凑帧，不合并原始捕获delta。只记录本机单调时钟阶段耗时的分桶上界和合并计数，不宣称完整跨机延迟。本机安装固定旧签名，用户配置/身份和旧包备份保留，不自动重置TCC；用户已确认本机明显更顺滑、点击和拖动正常，本轮H-5通过，不扩展为其它平台/场景验收。

| 项 | 值 |
|---|---|
| 产品名 | MouseShare |
| 可执行文件名 | `mouseshare`（macOS .app 内同名） |
| macOS bundle id | `com.mouseshare.app`（日常/发布版）；测试版用 `com.mouseshare.dev`、显示名 `MouseShare Dev`，与日常版身份隔离避免抢辅助功能授权（脚本 build-macos-app.sh 产出测试版，2026-06-30 起） |
| Windows 安装目录 | `%ProgramFiles%\MouseShare\` |
| Cargo workspace 根包名 | 无根包，纯 virtual workspace |
| crate 命名 | `ms-core` `ms-proto` `ms-net` `ms-platform` `ms-platform-windows` `ms-platform-macos` `ms-app`（目录名见 DEVELOPMENT.md §6.1，目录用短名 core/proto/…，包名带 `ms-` 前缀防 crates.io 冲突） |
| 设备 ID | UUID v4，首次启动生成并持久化 |

## 2. 网络常量

| 项 | 值 | 说明 |
|---|---|---|
| QUIC 监听端口（默认） | **UDP 53728** | 可在配置中改；避开常用端口与 Synergy 的 24800 |
| mDNS 服务类型 | `_mouseshare._udp.local.` | |
| mDNS TXT 字段 | `ver`（协议版本）、`id`（device_id）、`name`（电脑名）；可选 `model`（机型名）、`form`（外观编号，同 DeviceInfo）、`os`（`macos`/`windows`）、`busy`（`1` 正在会话） | 可选字段 2026-12-09 F-1042 经用户确认新增：旧版忽略未知字段、缺省按未知/空闲处理；文本 ≤63 字符。发现广播只用于展示与选址，不授予信任 |
| 协议版本 `proto_ver` | 从 `1` 起，u16 | 不兼容变更 +1 |
| 心跳间隔 / 判死 | 1s / 连续 3 次无 Pong（3s） | FR-601 |
| QUIC idle timeout | 8s | DEVELOPMENT.md §4.4 |
| QUIC DSCP 标记 | **EF（DSCP 46 / IP_TOS 0xB8）** | NFR-08 QoS 优先级；macOS/Linux 经 `socket2::set_tos`，Windows 经 qWAVE `QOSTrafficTypeVoice`（自动 EF）。常量 `ms-net::qos::DSCP_EF` |
| 文件专用连接 DSCP | **CS1（DSCP 8 / IP_TOS 0x20）** | F-1053：大文件在网络拥塞时让路给键鼠（EF）；Windows 经 qWAVE `QOSTrafficTypeBackground`。常量 `ms-net::qos::DSCP_CS1` |
| 重连退避 | 0.5, 1, 2, 4, 8, 10, 10, …（秒，封顶 10） | FR-602 |
| 剪贴板单次上限 | 10 MiB（压缩前） | FR-403 |
| 剪贴板分块大小 | 256 KiB | |
| 文件传输分块大小 | 1 MiB | |

## 3. 消息类型编号（`[u8 类型][u32 长度 LE][bincode 载荷]`，载荷上限 2 MiB）

> 修订（2026-06-13，待人追认）：长度字段原为 u16，与 §2 的 256KiB/1MiB 分块上限矛盾（u16 最大 64KiB），实现 T-101 时改为 u32 并增加 2 MiB 载荷上限。

编号一经发布不得复用；废弃的编号永久保留注释占位。

| 编号 | 消息 | 通道 |
|---|---|---|
| 0x01 | Hello | Stream 0 |
| 0x02 | PairRequest | Stream 0 |
| 0x03 | PairConfirm | Stream 0 |
| 0x04 | ScreenInfo | Stream 0 |
| 0x05 | LayoutUpdate | Stream 0 |
| 0x06 | EnterScreen | Stream 0 |
| 0x07 | LeaveScreen | Stream 0 |
| 0x08 | Ping | Stream 0 |
| 0x09 | Pong | Stream 0 |
| 0x0A | ReleaseAll | Stream 0 |
| 0x0B | Suspend（睡眠预告） | Stream 0 |
| 0x0C | DeviceInfo（本机机型，ALPN v3+） | Stream 0 |
| 0x0D | DeviceName（设备名称同步，ALPN v4+） | Stream 0 |
| 0x0E | DragDrop（跨屏拖放落点，ALPN v6+） | Stream 1 |
| 0x0F | PlatformInfo（本机操作系统，ALPN v9+） | Stream 0 |
| 0x35 | DragHold（被控端暂存拖放文件，ALPN v7+） | Stream 1 |
| 0x36 | DragPull（控制端松手，请求暂存文件，ALPN v7+） | Stream 1 |
| 0x37 | DragCarry（控制端带着文件进入，被控端显示图标，ALPN v8+） | Stream 1 |
| 0x10 | KeyEvent | Stream 1 |
| 0x11 | MouseButton | Stream 1 |
| 0x12 | Scroll | Stream 1 |
| 0x18 | MouseMove | Datagram |
| 0x19 | MouseMoveStamped（带发送时刻的移动，ALPN v10+） | Datagram |
| 0x1A | DisplayPhysical（各显示器像素矩形与毫米尺寸，ALPN v11+） | 可靠流 |
| 0x1B | AlignGuide（对齐参考线，ALPN v12+） | 可靠流 |
| 0x1C | PeripheralBattery（本机与无线外设电量，ALPN v13+） | 可靠流 |
| 0x20 | ClipboardData | Stream 2 |
| 0x30 | FileOffer | Stream 3+ |
| 0x31 | FileAccept | Stream 3+ |
| 0x32 | FileChunk | Stream 3+ |
| 0x33 | FileDone | Stream 3+ |
| 0x34 | FileCancel | Stream 3+ |

字段定义以 `ms-proto` 中的 Rust enum 为准（初稿见 DEVELOPMENT.md §4.2）；本表只锁定编号与通道。

## 4. 文件路径与持久化

| 项 | Windows | macOS |
|---|---|---|
| 配置 | `%APPDATA%\MouseShare\config.json` | `~/Library/Application Support/MouseShare/config.json` |
| 日志 | `%LOCALAPPDATA%\MouseShare\logs\` | `~/Library/Logs/MouseShare/` |
| 私钥/信任列表 | 配置目录文件 `cert.der`/`key.der`/`trust.json` | 同左（`~/Library/Application Support/MouseShare/`） |
| 文件接收目录（默认） | `%USERPROFILE%\Downloads\MouseShare\` | `~/Downloads/MouseShare/` |
| 手机屏组件（F-1095） | 无 | 设置在 `~/Library/Application Support/FesilentMouse/phone-screen/`，日志是主程序日志目录里的 `phone-screen.log` |

配置 schema：`config.json` 顶层带 `"config_ver": 1`；新增字段必须有默认值（serde default），保证旧配置可读。

> 私钥存储变更（2026-06-14，经用户确认）：原计划私钥存 Keychain/DPAPI 加密，但
> 开发期未签名二进制每次读 Keychain 会弹密码授权窗，体验差。改为存配置目录文件
> 并设 `0600` 权限（仅当前用户可读）。安全性略低于钥匙串加密，但对个人 LAN 工具
> 可接受；正式签名发布版可再评估切回 Keychain（届时不弹窗）。

## 5. 断连/回退 reason code（tracing 日志与 UI 共用）

```rust
pub enum DisconnectReason {
    HeartbeatTimeout,   // 心跳 3 次无响应
    QuicIdle,           // QUIC idle timeout
    QuicError,          // 传输层错误
    PeerSuspend,        // 对端睡眠预告
    PeerShutdown,       // 对端正常退出
    LocalShutdown,      // 本端退出
    AuthRejected,       // 指纹不在信任列表
    PermissionRevoked,  // macOS 权限被撤销（TECH-REVIEW A-1）
    HookLost,           // Windows 钩子被摘除且重装失败（A-3）
    TapDisabledLoop,    // macOS tap 频繁被禁用熔断（A-2）
    VersionMismatch,    // 协议版本不兼容
}
```

新增原因码只增不改；UI 文案映射表与该枚举同步维护于 `ms-core`。

## 6. 依赖基线（AI 可自由使用，版本只锁主版本）

tokio 1、quinn 0.11+、rustls 0.23+、bincode 2、serde/serde_json 1、mdns-sd 0.13+、
windows 0.6x（windows-rs）、objc2 0.6+、core-graphics 0.25+、core-foundation 0.10+/core-foundation-sys 0.8+、
tray-icon 0.23+/tao 0.35+/muda 0.19+（系统托盘，替代 tauri——见下），
tracing/tracing-subscriber/tracing-appender 0.x、crossbeam 0.8、uuid 1、thiserror 2、
anyhow 1（仅 app 层）、proptest 1（dev）、zstd 0.13、ed25519-dalek 2、rcgen 0.13、
sha2 0.10、bytes 1（quinn datagram API）、rustls-pki-types 1、futures-util 0.3、crossbeam-queue 0.3、
socket2 0.5（QUIC DSCP socket，与 tokio 同版复用）、
security-framework 3（macOS Keychain）、windows 0.59（DPAPI 等 Win32；qWAVE 需 feature `Win32_NetworkManagement_QoS`/`Win32_Networking_WinSock`）。

- Rust：版本固定在 `rust-toolchain.toml`，本机与 CI 共用，主动升级（2026-12-24 用户确认，F-1094；原为「stable 最新」）；edition 2024；MSRV 不刻意维护（v1.0 前）。
- 内置的 Swift 组件 `helpers/phone-screen`：源自 Snug v2.16.5（MIT），只在打 macOS 包时编译，不依赖别的第三方包（2026-12-24 用户确认，F-1095）。换上游版本按该目录的 README。
- 基线之外的依赖：先问人（CLAUDE.md §2）。

> 托盘技术变更（2026-06-14，经用户确认）：原定 tauri 2 做托盘+设置窗口，但 tauri
> 含 WebView2，**无法从 mac 交叉编译到 Windows**（Windows 托盘版需真机编译）。改用
> tauri 底层同款的 tray-icon + tao + muda（纯托盘+事件循环，无 webview），mac/Windows
> **都能 zigbuild**，实现两端对称的任务栏托盘。设置走原生菜单项（不再用 webview 窗口）。
- `Cargo.lock` 提交入库。

## 7. Git 与代码规范

- 分支：直接在 `main` 开发（单 AI 工作流，无 PR 流程）；发布打 tag `v0.x.y`。
- Commit 格式：`<type>(<scope>): <中文摘要>`；type ∈ feat/fix/refactor/test/docs/chore/ci；scope 用 crate 短名（core/proto/net/platform/win/mac/app/ui）。每个 commit 末尾带任务号，如 `(T-103)`。
- 注释与日志文案：中文；标识符与 tracing 字段名：英文。
- 错误处理：库 crate 用 `thiserror` 定义错误，`ms-app` 才允许 `anyhow`；禁止 `unwrap`/`expect` 出现在非测试代码（平台层 FFI 边界确有不变量时允许 `expect` + 注释）。
- `unsafe`：仅 platform-* crate **及 ms-app 的 ui.rs（GUI 的 GL 上下文创建经 glutin 必须 unsafe，集中隔离在 `GlutinWindowContext`）**，必须 `// SAFETY:` 注释；clippy 开 `undocumented_unsafe_blocks` lint。ms-app 因此单独配 lints（unsafe_code=allow + 上述 clippy deny），不继承 workspace 的 unsafe_code=deny（2026-06-16 winit UI 重构引入，CLAUDE.md §5 红线相应放宽）。
- CLI 调试参数（`ms-app`）：`--loopback`、`--port <u16>`、`--record <path>`、`--replay <path>`、`--no-tray`（headless 测试用）、`--no-clipboard`（关闭剪贴板同步**与文件传输**，二者同走"切换时读剪贴板"机制，FR-404）。
- 日志开关：`RUST_LOG=mouseshare=debug`（所有 crate 的 tracing target 统一以 `mouseshare::<crate>` 为前缀）。
- **文件传输（T-504）**：实现位于 `ms-net::transfer`（开源核心），默认构建即可用，无需 feature/license。**注**：付费/分发模型（曾试验的闭源 `premium/ms-premium` + license 门控）已**暂缓**——按用户决定先把软件做到完全可用，发布与商业化模式留待后续。`premium/` 目录保留但当前**不参与**开源构建，`crates/premium-api` 暂为未接线的预留 crate。

## 8. 坐标与单位约定

- 内部坐标系：**左上原点，y 向下，f64 物理像素**；macOS 的 y 翻转只发生在 `ms-platform-macos` 内部（DEVELOPMENT.md §3.2）。
- `ratio`：边缘归一化位置 0.0–1.0，沿该边从左→右 / 上→下方向。
- 键码：内部统一 USB HID Usage ID（u16，Keyboard/Keypad page 0x07）；映射表放 `ms-platform` 共享。
- 时间戳：消息内用 `u64` 毫秒（本端单调时钟），不做跨机时钟同步假设。
