# Fesilent Mouse

[![构建](https://github.com/id399-dzx/fesilent-mouse/actions/workflows/build.yml/badge.svg)](https://github.com/id399-dzx/fesilent-mouse/actions/workflows/build.yml)
[![最新版本](https://img.shields.io/github/v/release/id399-dzx/fesilent-mouse?label=%E6%9C%80%E6%96%B0%E7%89%88%E6%9C%AC)](https://github.com/id399-dzx/fesilent-mouse/releases/latest)

一套键盘鼠标，同时用 Windows 和 Mac：鼠标推过屏幕边缘就到另一台电脑，剪贴板和文件跟着走。只在局域网内工作，原生 Rust 编写，不依赖网页界面。

基于 [Yujay-Z/MouseShare](https://github.com/Yujay-Z/MouseShare) 的 Fork，保留上游核心与作者历史。来源与权利说明见 [NOTICE.md](NOTICE.md)。

[![Fesilent Mouse 演示动画（点击观看带声音的完整视频）](docs/media/fesilent-mouse-promo.webp)](docs/media/fesilent-mouse-promo.mp4)

▶ [观看完整演示视频（42 秒，带声音）](docs/media/fesilent-mouse-promo.mp4)

## 功能

**键鼠共享**
- 鼠标推过屏幕边缘即切换到另一台电脑；在「空间排列」里拖动设备设定上下左右方位与沿边偏移。
- 支持 Windows ↔ Mac、Windows ↔ Windows、Mac ↔ Mac；跨系统时自动交换 Ctrl / ⌘，同系统时不交换。
- 键鼠走最高优先级通道，鼠标移动走低延迟数据报；Mac 端滚轮平滑滚动（可关闭）。
- 光标穿过屏幕边界时有液态提示动画；菜单栏 / 托盘图标用圆点显示当前控制的是哪台。
- 快捷键：默认 `Ctrl+Alt+空格` 切换 / 返回，`Ctrl+Alt+L` 临时锁定在本机，均可修改。

**剪贴板与文件**
- 文本、图片、HTML 跨机复制粘贴；复制文件后到另一台粘贴即传输。
- 跨屏拖放文件：Mac ↔ Windows 双向，拖动时光标旁显示文件图标，落地后自动选中。
- 文件走独立的低优先级连接，传大文件时键鼠不卡；支持速率显示、取消、大文件确认与完整性校验。

**连接与设备**
- 局域网自动发现附近设备；也可手动输入 IP（省略端口时补默认的 `53728`）。
- 首次连接两端核对六位配对码；QUIC + TLS 加密，设备指纹固定。
- 「我的设备」保存多台电脑的名称、方位与连接方式，每次连接其中一台。
- 开机自启、单实例（重复打开会唤回已有窗口）、关闭窗口后在托盘继续运行。

## 0.2.7 的变化

- **手机屏（Windows，试用）**：手机用 UU远程 连 Windows 时，可以多出一块和手机一样比例的屏幕。在主窗口的「手机屏」页打开，第一次要装一个显示驱动（[Virtual Display Driver](https://github.com/VirtualDrivers/Virtual-Display-Driver)，MIT），Windows 会问两次；不用了能在同一页卸载。目前要自己在手机上切到那块屏，点窗口铺满和手势还没有。只在虚拟机上测过，不是每台电脑都一定能出屏。
- 没连上另一台时，主窗口不再一直重画，占用明显降低；从 Windows 复制的大文件还没传完又复制一次时，不再收到两份。
- 和 0.2.6 能互相连接。0.2.5 及更早的版本连不上，要两台一起更新，已有的配对记录继续有效。

## 0.2.5 的新功能

- **按物理尺寸穿屏**：两台显示器尺寸不同时，光标按真实物理位置过渡，不再偏上偏下。在空间排列里点两台设备之间的「调整对齐」，按真实比例拖动对齐，两块屏幕上同时显示参考线。
- **快捷胶囊**：屏幕顶部（或底部，直接拖过去即可）的状态胶囊；左键点托盘 / 菜单栏图标打开它的「屏幕与外设」页，可调各显示器亮度、对比度、音量和信号源（外接屏走 DDC/CI，笔记本自带屏也支持），并查看本机与对端外设的电量。
- **手机屏（Mac）**：手机用远程软件连 Mac 时，自动多出一块和手机一样比例的屏幕：点一个窗口就铺满、文字放大，滑动、长按、按住选字都对得上；断开后窗口回到原处。支持 UU远程、CrossDesk、连连控、RustDesk、ToDesk，用哪家就按哪家的画面算比例；UU远程 会自动进手机屏，另外四家在手机上选一下。手机连着时 Mac 不会误穿到另一台。在主窗口的「手机屏」页打开，手机型号、文字大小、分辨率等也在那里改，需要 macOS 14。源自 [Snug](https://github.com/zephyr4123/snug)（MIT）。
- **单按 Shift 切换输入法**：用 Windows 键盘控制 Mac 时，单按 Shift 切换 Mac 的中英文输入法。
- **界面整理**：Windows 与 Mac 用同一套界面；首页顶部一条状态栏放暂停、锁定和外设电量；每件事只留一个入口；深色模式对比度修正。
- 修复：在 Windows 上点过本软件窗口后，键盘到 Mac 上失灵；Windows 开机自启不生效；浅色任务栏上托盘图标看不清。

## 下载与安装

到 [Releases](https://github.com/id399-dzx/fesilent-mouse/releases/latest) 下载最新版本：

| 系统 | 文件 | 安装 |
| --- | --- | --- |
| Windows x64 | `FesilentMouse-Setup-<版本>-x64.exe` | 双击安装，按当前用户安装，不需要管理员权限 |
| Mac（Apple 芯片） | `FesilentMouse-<版本>-macOS-arm64.dmg` | 打开后把 Fesilent Mouse 拖进「应用程序」 |

每个版本附 `SHA256SUMS` 用于核对下载完整性。

安装包暂未做 Windows 签名与 Apple 公证，首次打开会有提示：

- **Windows**：提示「Windows 已保护你的电脑」时，点「更多信息 → 仍要运行」。
- **Mac**：提示无法验证开发者时，到「系统设置 → 隐私与安全性」点「仍要打开」，再按提示在「辅助功能」里勾选本应用。

## 首次连接

1. 两台电脑接入同一个局域网，都打开 Fesilent Mouse。
2. 在「附近的设备」里选择另一台电脑；找不到时改为手动连接，填对方的局域网 IPv4（如 `192.168.1.20`）。只需在一端填写地址。
3. 两端会显示六位配对码，核对一致后分别确认。
4. 在「空间排列」里把另一台电脑拖到它实际所在的方位，然后把鼠标推向那一侧的屏幕边缘。

需要重新配对时，要在**两台电脑上都**先「忘记已配对设备」再连接；只忘记一端，另一端会沿用旧的信任记录，不再显示配对码。

Mac 默认只接收控制；要用 Mac 的键鼠控制另一台，在「使用偏好」里打开「允许这台 Mac 主动控制对端」。

## 设置与数据位置

| 内容 | Windows | macOS |
| --- | --- | --- |
| 配置与设备身份 | `%APPDATA%\FesilentMouse\` | `~/Library/Application Support/FesilentMouse/` |
| 日志 | `%LOCALAPPDATA%\FesilentMouse\logs\` | `~/Library/Logs/FesilentMouse/` |
| 接收的文件 | `~/Downloads/FesilentMouse/` | `~/Downloads/FesilentMouse/` |

卸载后配置与配对信息保留，重装不需要重新配对。遇到问题时附上两台电脑的日志最便于排查。

## 从源码构建

先装 [rustup](https://rustup.rs) 和对应平台的 C 工具链。Rust 版本写在 `rust-toolchain.toml` 里，第一次编译时会自动下载。

```bash
# Apple Silicon Mac：生成 .app
bash scripts/build-macos-app.sh

# Mac：生成 DMG
bash scripts/build-macos-dmg.sh
```

```powershell
# Windows：在 Visual Studio 开发者 PowerShell 中执行（需要 C++ Build Tools / Windows SDK）
.\scripts\build-windows.ps1
```

提交前的完整校验（格式、Clippy、Windows 平台层交叉检查、全部测试，与 CI 相同）：

```bash
bash scripts/verify.sh
```

开发时运行加 `--log-dir ./logs`，日志留在项目目录内。

## 项目结构

| 目录 | 内容 |
| --- | --- |
| `crates/core` | 控制状态机、边缘切换、输入映射 |
| `crates/proto` | 网络消息与编解码 |
| `crates/net` | QUIC 连接、发现、配对、文件传输 |
| `crates/platform` | 平台接口定义 |
| `crates/platform-windows` / `crates/platform-macos` | 键鼠捕获与注入、剪贴板、拖放、亮度、电量等平台实现 |
| `crates/app` | 应用入口与 egui 界面 |
| `site` | 官网 <https://mouse.fesilent.com>，见 [site/README.md](site/README.md) |

## 文档

- [REQUIREMENTS.md](REQUIREMENTS.md)：功能需求
- [SPEC.md](SPEC.md)：工程契约（端口、消息编号、路径、依赖基线）
- [DEVELOPMENT.md](DEVELOPMENT.md)：架构与平台实现要点
- [TECH-REVIEW.md](TECH-REVIEW.md)：踩过的坑与对策
- [TASKS.md](TASKS.md)：任务与进度
- [CHANGELOG.md](CHANGELOG.md)：更新日志（新版本的说明见 [Releases](https://github.com/id399-dzx/fesilent-mouse/releases)）
- [docs/WINDOWS-TESTING.md](docs/WINDOWS-TESTING.md)：Windows 测试说明
- [docs/FESILENT-MAC-PERMISSION-RECOVERY.md](docs/FESILENT-MAC-PERMISSION-RECOVERY.md)：Mac 辅助功能授权异常的恢复办法
- [docs/UPSTREAM-README.md](docs/UPSTREAM-README.md)：上游原说明

## 使用范围

- 只支持局域网，不支持公网远程控制或屏幕画面传输；手动连接目前只支持 IPv4。
- 同一时间连接一台电脑。
- 不能控制 Windows 的 UAC 安全桌面、登录界面和 Mac 锁屏。
- Mac 只提供 Apple 芯片版本，Windows 只提供 x64 版本；暂不支持 Linux。

## 来源与许可

本项目 Fork 自 [Yujay-Z/MouseShare](https://github.com/Yujay-Z/MouseShare)。上游仓库没有附开源许可证，本 Fork 也没有为上游代码追加许可证；再发布或商用前请向相应权利人取得授权。移植的第三方代码（[liquid-glass](https://github.com/bilalgursen/liquid-glass)、[PaneDuo](https://github.com/NEXT-GA/PaneDuo)，均为 MIT）及其许可声明见 [NOTICE.md](NOTICE.md)。
