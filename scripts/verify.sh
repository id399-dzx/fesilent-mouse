#!/bin/bash
# 提交前唯一校验入口：与 CI（.github/workflows/build.yml）同命令，任何一步失败即非零退出。
# 复盘 R1（docs/RETRO-2026-12.md）：本地 clippy 曾缺 --all-targets、管道曾吞退出码，
# Windows 目标代码曾只等 CI。本脚本把这三类差异一次补齐。
#
# 用法：bash scripts/verify.sh            # 全量
#       bash scripts/verify.sh --quick    # 跳过测试（只做格式与静态检查）
set -euo pipefail
cd "$(dirname "$0")/.."

QUICK=0
[[ "${1:-}" == "--quick" ]] && QUICK=1
LOG_DIR="${TMPDIR:-/tmp}/fesilent-verify"
mkdir -p "$LOG_DIR"

step() {
  local name="$1"; shift
  local log="$LOG_DIR/$(echo "$name" | tr ' /' '__').log"
  printf '%-34s' "$name"
  if "$@" >"$log" 2>&1; then
    echo "通过"
  else
    echo "失败（日志：$log）"
    grep -E "^(error|warning)" -A8 "$log" | head -60 || tail -40 "$log"
    exit 1
  fi
}

step "格式（cargo fmt --check）" cargo fmt --all -- --check
step "严格 clippy（含测试代码）" cargo clippy --workspace --all-targets --keep-going --locked -- -D warnings

# Windows 目标：不依赖 C 工具链的 crate 可在 macOS 上直接检查（含 unsafe FFI 的平台层）。
if rustup target list --installed 2>/dev/null | grep -q '^x86_64-pc-windows-gnu$'; then
  step "Windows 目标 clippy（平台层）" cargo clippy --target x86_64-pc-windows-gnu \
    -p ms-proto -p ms-platform -p ms-platform-windows --all-targets --locked -- -D warnings
else
  echo "Windows 目标 clippy（平台层）     跳过：先运行 rustup target add x86_64-pc-windows-gnu"
fi

if [[ "$QUICK" == 0 ]]; then
  step "全部测试（不提前停止）" cargo test --workspace --no-fail-fast --locked
  passed=$(grep -E "^test result" "$LOG_DIR/全部测试（不提前停止）.log" | awk '{s+=$4} END {print s+0}')
  echo "测试通过数：$passed"
fi
echo "校验全部通过。改动了着色器 / GL 窗口时，另须本机预览冒烟（TECH-REVIEW B-16）。"
