#!/bin/bash
# 等某次提交的 CI「Windows x64」作业完成，下载 Windows 产物到 dist/windows-<标签>/ 并核对校验和。
# 只看 Windows 作业：macOS runner 排队超时不影响 Windows 包可用（复盘事件 18）。
# 用法：bash scripts/fetch-ci-windows.sh 标签 [提交，默认 HEAD]
set -euo pipefail
cd "$(dirname "$0")/.."
LABEL="${1:?需要标签，如 F-1056}"
SHA="$(git rev-parse "${2:-HEAD}")"
BRANCH="$(git rev-parse --abbrev-ref HEAD)"
RUN=""
for _ in $(seq 1 20); do
  RUN="$(gh run list --workflow build.yml --branch "$BRANCH" --limit 20 --json databaseId,headSha \
    --jq ".[] | select(.headSha == \"$SHA\") | .databaseId" | head -1)" || true
  [[ -n "$RUN" ]] && break
  sleep 15
done
[[ -n "$RUN" ]] || { echo "找不到提交 ${SHA:0:7} 的 CI 运行（推送了吗？）" >&2; exit 1; }
echo "CI 运行 $RUN，等待 Windows x64 作业…"
state=""
for _ in $(seq 1 120); do
  # 网络偶尔会超时；查不到就下一轮再查，不能当成编译失败。
  state="$(gh run view "$RUN" --json jobs --jq '.jobs[] | select(.name=="Windows x64") | "\(.status) \(.conclusion)"')" || state="查询失败"
  [[ "$state" == completed* ]] && break
  sleep 30
done
echo "Windows x64：$state"
[[ "$state" == "completed success" ]] || { gh run view "$RUN" --json jobs --jq '.jobs[] | select(.name=="Windows x64") | .steps[] | "\(.name): \(.conclusion)"'; exit 1; }
D="dist/windows-${LABEL}"
rm -rf "$D" && mkdir -p "$D"
gh run download "$RUN" -n fesilent-mouse-Windows-x64 -D "$D"
# Windows 写出的 SHA256SUMS 是 CRLF 行尾，去掉 \r 再核对，否则文件名带 \r 找不到。
(cd "$D" && tr -d '\r' < SHA256SUMS | shasum -a 256 -c -)
ls -la "$D"
