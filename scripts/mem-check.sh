#!/usr/bin/env bash
# 长时间运行的内存检查（F-1078）：对正在运行的 Fesilent Mouse 取两次样，
# 比较物理内存与各线程自动释放池里堆积的对象数，增长超过阈值则失败。
# 用法：bash scripts/mem-check.sh [间隔秒数，默认 600]
set -euo pipefail
interval="${1:-600}"
pid="$(pgrep -f 'Fesilent Mouse.app/Contents/MacOS/fesilent-mouse' | head -1 || true)"
if [[ -z "$pid" ]]; then
  echo "没有找到正在运行的 Fesilent Mouse" >&2
  exit 2
fi

sample() {
  local fp pool
  # leaks 发现泄漏时退出码为 1、footprint 偶尔也非零：只取输出，不让退出码中断脚本。
  fp="$( (footprint "$pid" 2>/dev/null || true) | awk '/phys_footprint:/{print $2; exit}')"
  pool="$( (leaks -autoreleasePools "$pid" 2>/dev/null || true) | awk '/Total entries in autoreleasepools:/{print $NF; exit}')"
  echo "${fp:-0} ${pool:-0}"
}

read -r fp1 pool1 < <(sample)
echo "第一次取样：内存 ${fp1} MB，自动释放池对象 ${pool1} 个；等待 ${interval} 秒…"
sleep "$interval"
read -r fp2 pool2 < <(sample)
echo "第二次取样：内存 ${fp2} MB，自动释放池对象 ${pool2} 个"

grow_pool=$(( pool2 - pool1 ))
grow_mb=$(( fp2 - fp1 ))
# 修复前每秒约堆 5 个对象；允许的上限是每秒 0.2 个，另加 200 个余量。
limit=$(( interval / 5 + 200 ))
echo "增长：内存 ${grow_mb} MB，自动释放池对象 ${grow_pool} 个（上限 ${limit}）"
if (( grow_pool > limit )); then
  echo "失败：自动释放池对象持续增长，后台线程有未回收的临时对象" >&2
  exit 1
fi
if (( grow_mb > 20 )); then
  echo "失败：${interval} 秒内内存增长超过 20 MB" >&2
  exit 1
fi
echo "通过"
