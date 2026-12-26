# 手机屏组件

手机用远控软件（UU远程、CrossDesk、连连控、RustDesk、ToDesk）连入这台 Mac 时，建一块和手机一样大的虚拟屏，把点开的窗口铺满它，并把手机上的滑动、长按翻译成顺手的操作。画面由远控软件传输。

代码源自 [Snug](https://github.com/zephyr4123/snug) v2.16.5（提交 `969b978041df7b57d92825d77cbf88c2866d1da7`，MIT）。设计见 `docs/superpowers/specs/2026-12-24-phone-screen-design.md`。

| 位置 | 内容 |
|---|---|
| `upstream/` | 上游原样的源码和测试，只留用得到的文件。**不要直接改** |
| `upstream.sha256` | 上游文件的校验和，`check` 据此发现误改 |
| `snug.patch` | 我们对上游文件的全部改动 |
| `Sources/` | 我们的启动代码：和主程序来往、自动关掉 Snug、同一时间只跑一份、手机连上后自动进手机屏（`PhoneEntry`、`ScreenMirror`） |
| `Core/` | 我们的纯逻辑：照搬设置、把设置报给主程序、消息格式、什么时候自动进手机屏、等 Snug 退出等多久、手机会从哪家远控连进来（`RemoteChoice`）。测试在 `Tests/` |
| `LICENSES.txt` | 随 App 分发的许可证声明 |

## 常用命令（在项目根目录）

```bash
python3 scripts/phone-screen.py check     # 核对源码和补丁，不编译（verify.sh 会跑）
python3 scripts/phone-screen.py build     # 编出 target/phone-screen/PhoneScreen.app
python3 scripts/phone-screen.py test      # 跑组件和上游的测试
```

需要 Swift 6 和 macOS 26 的开发包：命令行工具或 Xcode 26 都行。命令行工具自带的 27.0 开发包编不了界面（缺宏插件），脚本会自动选 26.x。装了好几套 Xcode 时，用 `FESILENT_PHONE_DEVELOPER_DIR` 指定给组件用哪一套（CI 就是这样，主程序不受影响）。

## 在真机上自检

要用 `open` 启动 App 包，系统才会把授权算在我们的软件头上；直接在终端里运行，查的是终端的权限。

```bash
open -n -W --stdout /tmp/phone.txt "/Applications/Fesilent Mouse.app" --args --phone-screen-check     # 有没有授权、装了哪些远控
open -n -W --stdout /tmp/phone.txt "/Applications/Fesilent Mouse.app" --args --phone-screen-preview   # 不等手机，把屏建出来约 10 秒再撤掉
```

想连「自动进手机屏」一起走一遍，在第二条的 `-W` 后面加 `--env FESILENT_PHONE_REHEARSE=1`：显示器会显示手机屏约 1 秒再恢复。先确认没人在用这台 Mac，包括从另一台电脑控制它的时候。

开关关着时组件没在运行，主程序用 `--settings` 要一行现在的设置（只读不写）；后面跟一条命令，就是改一项、存好再报。改的地方在 `Core/PhoneSettings.swift` 的 `Command.change`，要和运行时（`HelperDelegate.run`）改出来的一样。也可以直接跑来看：

```bash
target/phone-screen/PhoneScreen.app/Contents/MacOS/fesilent-phone-screen --settings
```

手机上看不到屏时先跑第二条：屏建得出来，问题就在「没认出手机连入」，看 `~/Library/Logs/FesilentMouse/phone-screen.log`。

## 改上游的文件

1. 跑一次 `check`，它会在 `target/phone-screen/pkg/` 生成打过补丁的副本。
2. 改副本里 `upstream/` 下的文件。
3. 跑 `refresh`，把改动写回 `snug.patch`，再跑 `check`。

`Sources/`、`Core/`、`Tests/` 直接在这里改，不走补丁。

## 换上游版本

1. 用新版的同名文件覆盖 `upstream/`，更新本文件里的版本和提交号。
2. 跑 `checksum` 重写校验和，再跑 `check`：补丁打不上的地方会指出来，按「改上游的文件」处理。
3. 跑 `test` 和 `build`，用手机实测一次。
