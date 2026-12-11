#!/bin/bash
# 用 dist/fesilent-mouse.app 替换本机已安装的 /Applications/Fesilent Mouse.app（「更新本机」）。
# 安全顺序：等本机不处于被控（鼠标稳定停在本机 10 秒）→ 备份旧 App 与用户数据 → 正常结束
# 旧进程 → 替换 → 校验签名 → 启动 → 确认配对身份（cert/key/trust）未变。
# 用法：bash scripts/install-local-mac.sh 标签   （标签用于备份目录名，如 F-1056）
set -euo pipefail
cd "$(dirname "$0")/.."
LABEL="${1:?需要标签，如 F-1056}"
APP_NEW="dist/fesilent-mouse.app"
APP_DST="/Applications/Fesilent Mouse.app"
DATA="$HOME/Library/Application Support/FesilentMouse"
B="dist/install-backups/$(date +%Y-%m-%d)-before-${LABEL}"
[[ -d "$APP_NEW" ]] || { echo "先运行 scripts/build-macos-app.sh" >&2; exit 2; }
codesign -v --strict "$APP_NEW"

latest_log() { ls -t "$HOME/Library/Logs/FesilentMouse/"* 2>/dev/null | head -1; }
controlled_now() {
  local f; f="$(latest_log)"
  [[ -n "$f" ]] && tail -n 3000 "$f" | grep -E "进入 CONTROLLED|退出当前控制关系" | tail -1 | grep -q "进入 CONTROLLED"
}

echo "等待鼠标稳定停在本机 10 秒（被控中不替换，避免打断对端操作）…"
calm=0
for _ in $(seq 1 3600); do
  if controlled_now; then calm=0; else calm=$((calm + 1)); fi
  [[ $calm -ge 10 ]] && break
  sleep 1
done
[[ $calm -ge 10 ]] || { echo "一小时内本机一直被控，放弃替换" >&2; exit 1; }

mkdir -p "$B" && chmod 700 "$B"
[[ -e "$B/Fesilent Mouse.app" ]] || ditto "$APP_DST" "$B/Fesilent Mouse.app"
[[ -e "$B/ApplicationSupport-FesilentMouse" ]] || ditto "$DATA" "$B/ApplicationSupport-FesilentMouse"
ids_before="$(cd "$DATA" && shasum -a 256 cert.der key.der trust.json)"
controlled_now && { echo "备份期间本机进入被控，放弃替换" >&2; exit 1; }

PID="$(pgrep -f "$APP_DST/Contents/MacOS/fesilent-mouse" || true)"
if [[ -n "$PID" ]]; then
  kill -TERM $PID
  for _ in $(seq 1 50); do kill -0 $PID 2>/dev/null || break; sleep 0.1; done
  kill -0 $PID 2>/dev/null && { echo "旧进程未退出" >&2; exit 1; }
fi
rm -rf "$B/replaced-Fesilent Mouse.app"
mv "$APP_DST" "$B/replaced-Fesilent Mouse.app"
ditto "$APP_NEW" "$APP_DST"
codesign -v --strict "$APP_DST"
open "$APP_DST"
sleep 8
tail -n 150 "$(latest_log)" | grep -E "trusted=|已信任的对端|鼠标移动通道|对端操作系统|panicked|ERROR" | cut -c1-170 | tail -6 || true
ids_after="$(cd "$DATA" && shasum -a 256 cert.der key.der trust.json)"
[[ "$ids_before" == "$ids_after" ]] || { echo "配对身份文件发生变化！备份在 $B" >&2; exit 1; }
echo "安装完成，配对身份未变；备份：$B"
