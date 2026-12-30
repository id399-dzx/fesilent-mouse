#!/bin/sh
# 测试用的假手机屏组件（crates/app/src/phone_screen.rs）：到日志所在的目录里，照那里的 script 办。
# 所有测试共用这一个文件。macOS 对每个新的可执行文件都要先检查一遍，约 0.45 秒，而且排队做；
# 每个测试各写一个的话，二十来个同时跑，排在后面的要等十几秒，会偶发等不到。
# 等到有这个文件为止。测试一结束，目录就没了，自己也退出，不留在电脑里空转。
hold() { while [ ! -e "$1" ]; do [ -e script ] || exit 0; sleep 0.02; done; }
cd "${FESILENT_PHONE_LOG%/*}" && . ./script
