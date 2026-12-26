# 本机 Fesilent Mouse 会话的共用函数（install-local-mac.sh 复用）。
# 用法：source "$(dirname "$0")/lib/mac-session.sh"

APP_DST="/Applications/Fesilent Mouse.app"

# 只认主程序的日志：手机屏组件的 phone-screen.log 也在这个目录里，常常比它更新。
latest_log() { ls -t "$HOME/Library/Logs/FesilentMouse/"mouseshare.log* 2>/dev/null | head -1; }

# 本机此刻是否被对端控制（看最近一次进入/退出被控的日志）。
controlled_now() {
  local f; f="$(latest_log)"
  [[ -n "$f" ]] && tail -n 3000 "$f" | grep -E "进入 CONTROLLED|退出当前控制关系" | tail -1 | grep -q "进入 CONTROLLED"
}

# 等鼠标稳定停在本机 10 秒，避免在对端操作中途重启；最多等一小时。
wait_calm() {
  local calm=0
  for _ in $(seq 1 3600); do
    if controlled_now; then calm=0; else calm=$((calm + 1)); fi
    [[ $calm -ge 10 ]] && return 0
    sleep 1
  done
  return 1
}

# 正常结束本机进程（SIGTERM，最多等 5 秒）。
stop_app() {
  local pid; pid="$(pgrep -f "$APP_DST/Contents/MacOS/fesilent-mouse" || true)"
  [[ -z "$pid" ]] && return 0
  kill -TERM $pid
  for _ in $(seq 1 50); do kill -0 $pid 2>/dev/null || return 0; sleep 0.1; done
  echo "进程未退出" >&2
  return 1
}
