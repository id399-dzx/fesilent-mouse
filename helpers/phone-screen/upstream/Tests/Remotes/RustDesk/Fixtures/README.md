# RustDesk 夹具

都是 Mac 端 RustDesk 的实测材料（文件名不带版本的是 1.5.3），只做格式清洗，没有插入、补齐或重排。

| 文件 | 是什么 | 出处 |
| :--- | :--- | :--- |
| `ios-touch-mode-20261201.log` | iPhone 触屏模式的鼠标事件，28 秒：18 次按下（10 次滑动、8 次点按），从一次拖动的中途录起 | PR #80 附带，`snug dev lab events --marker d` 只听不改地录（`d` 即 `eventSourceUserData=100`） |
| `android-emulator-touch-20261203.log` | 安卓模拟器触屏模式的鼠标事件，按手势分段：点按、长按、双击、慢滑、快滑、按住再拖、三指、双指 | `snug dev lab rec` 录制，模拟器上的手势由 `snug dev lab emu touch` 注入 |
| `rustdesk-log-20261203.log` | 被控端日志里 Snug 认的推流几行，及几行不认的（换屏、加屏、撤掉正在看的屏、断开、重连） | RustDesk 自己的日志，按句子筛出；对方地址所在的行不收 |
| `rustdesk-155-log-20261210.log` | 1.5.5 被控端日志里 Snug 认的几行：两次被控端起来、连入、换到 Snug 的屏、远程中重开 Snug、断开后 6 秒重连、断开 20 秒后新的一次远程、强杀 RustDesk（最后一路没打停推）、重开 | RustDesk 自己的日志，两份按时间接起来，只留认得出的行 |

事件一行一个：`秒 种类 (x,y) [clicks=N] ud=100`，秒从第一条事件算起（CGEvent 时间戳）；模拟器那份里 `# 名字` 是之后那段手势的名字，滚轮行不经过手势层，回放时跳过。坐标是 Mac 的全局坐标。
