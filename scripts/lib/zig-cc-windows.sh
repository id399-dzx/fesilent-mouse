#!/bin/bash
# verify.sh 用：让 cargo 在 macOS 上用 zig 编译 Windows 目标的 C 依赖（ring、zstd-sys）。
# cc crate 会传 --target=x86_64-pc-windows-gnu，zig 不认 Rust 三元组，去掉后改用 zig 的目标名。
args=()
for a in "$@"; do
  case "$a" in --target=*) ;; *) args+=("$a") ;; esac
done
exec zig cc -target x86_64-windows-gnu "${args[@]}"
