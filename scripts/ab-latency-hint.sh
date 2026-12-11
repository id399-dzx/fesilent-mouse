#!/bin/bash
# P4 开关对比（docs/PERF-10X-PLAN.md）：按段交替「关闭 / 开启」延迟敏感声明，每段重启一次本机程序。
# 顺序为 关、开、关、开…，交替以抵消时段差异；每次切换前等鼠标停在本机 10 秒，不打断对端操作。
# 每段的开关状态以日志里的「延迟敏感声明 enabled=…」为准，分析用 scripts/ab-latency-report.py。
# 结束（含被中断）时恢复为默认开启。
# 用法：bash scripts/ab-latency-hint.sh [每段分钟，默认 15] [段数，默认 4]
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib/mac-session.sh
MINUTES="${1:-15}"
BLOCKS="${2:-4}"
state=""

launch() { # $1 = off | on
  wait_calm || { echo "一小时内本机一直被控，放弃切换" >&2; return 1; }
  stop_app
  if [[ "$1" == off ]]; then
    open --env FESILENT_LATENCY_HINT=0 "$APP_DST"
  else
    open "$APP_DST"
  fi
  state="$1"
  sleep 8
  local line; line="$(tail -n 200 "$(latest_log)" | grep "延迟敏感声明" | tail -1 || true)"
  echo "$(date -u +%FT%TZ) 段状态=$1 日志：${line:60:80}"
  [[ "$line" == *"enabled=$([[ $1 == off ]] && echo false || echo true)"* ]] || echo "警告：日志未确认状态（可能尚未连上对端）" >&2
}

restore() { [[ "$state" == off ]] && launch on || true; }
trap restore EXIT

for i in $(seq 1 "$BLOCKS"); do
  if (( i % 2 == 1 )); then launch off; else launch on; fi
  sleep $((MINUTES * 60))
done
echo "$(date -u +%FT%TZ) 对比结束，当前为默认开启"
