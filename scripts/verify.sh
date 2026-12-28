#!/bin/bash
# 提交前唯一校验入口：与 CI（.github/workflows/build.yml）同命令、同一个 Rust 版本，任何一步失败即非零退出。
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

# Rust 版本写在 rust-toolchain.toml，本机和 CI 都按它安装。设了 RUSTUP_TOOLCHAIN、或 cargo 不是 rustup 装的，
# 这个文件就不起作用，查出来的结果会和 CI 对不上（F-1093 就是两边版本不同才只在 CI 报错）。
check_rust_version() {
  local want have
  want="$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)"
  have="$(rustc --version | awk '{print $2}')"
  if [[ -z "$want" || "$have" != "$want" ]]; then
    echo "error: 项目固定用 Rust ${want:-（rust-toolchain.toml 里没写）}，现在实际用的是 ${have:-（没找到 rustc）}"
    return 1
  fi
}

step "Rust 版本（与 CI 一致）" check_rust_version
step "官网（链接、文件、版本、字体）" python3 scripts/site.py check
step "手机屏组件（源码、补丁、文字）" python3 -B scripts/phone-screen.py check
step "格式（cargo fmt --check）" cargo fmt --all -- --check
step "严格 clippy（含测试代码）" cargo clippy --workspace --all-targets --keep-going --locked -- -D warnings

# Windows 目标：CI 的 Windows 作业会编译整个工作区（含 ms-app 与 ms-platform-macos）。
# 复盘 2026-12-21 R1 复发：只查平台层时，「模块没按平台门控」「Windows 专用代码不合 clippy」
# 连续 3 次只在 CI 暴露。装了 zig 就用它编 C 依赖，在本机查整个工作区（增量约 10 秒）。
if ! rustup target list --installed 2>/dev/null | grep -q '^x86_64-pc-windows-gnu$'; then
  echo "Windows 目标 clippy                跳过：先运行 rustup target add x86_64-pc-windows-gnu"
elif command -v zig >/dev/null 2>&1; then
  step "Windows 目标 clippy（整个工作区）" env \
    CC_x86_64_pc_windows_gnu="$PWD/scripts/lib/zig-cc-windows.sh" \
    AR_x86_64_pc_windows_gnu="$PWD/scripts/lib/zig-ar.sh" \
    cargo clippy --target x86_64-pc-windows-gnu --workspace --all-targets --locked -- -D warnings
else
  step "Windows 目标 clippy（平台层）" cargo clippy --target x86_64-pc-windows-gnu \
    -p ms-proto -p ms-platform -p ms-platform-windows --all-targets --locked -- -D warnings
  echo "  提示：未装 zig，ms-app 等含 C 依赖的 crate 的 Windows 代码只有 CI 能查。brew install zig 后自动启用全量检查。"
fi

step "任务编号（不重复、提交已登记）" python3 scripts/check-task-ids.py
step "上游代码（只减不增）" python3 scripts/upstream-lines.py check

if [[ "$QUICK" == 0 ]]; then
  step "全部测试（不提前停止）" cargo test --workspace --no-fail-fast --locked
  passed=$(grep -E "^test result" "$LOG_DIR/全部测试（不提前停止）.log" | awk '{s+=$4} END {print s+0}')
  echo "测试通过数：$passed"
fi
echo "校验全部通过。改动了着色器 / GL 窗口时，另须本机预览冒烟（TECH-REVIEW B-16）。"
