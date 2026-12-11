#!/usr/bin/env python3
"""P4 开关对比汇总：按日志里的「延迟敏感声明 enabled=…」把每个 5 秒窗口归入开 / 关两组再比较。

用法：python3 scripts/ab-latency-report.py 起始时间(UTC，如 2026-12-11T08:10:00) [日志目录]
只统计有移动或注入的窗口；分位数是直方图桶上界（与日志一致），仅用于两组对比，不当精确值。
"""
import glob
import os
import re
import sys

SNAP = r"{}=LatencySnapshot \{{ count: (\d+), p50_upper_us: (\d+), p95_upper_us: (\d+), p99_upper_us: (\d+), max_us: (\d+)"


def snap(name, line):
    m = re.search(SNAP.format(name), line)
    return tuple(map(int, m.groups())) if m else None


def num(name, line):
    m = re.search(name + r"=(\d+)", line)
    return int(m.group(1)) if m else 0


def pct(values, q):
    values = sorted(values)
    return values[min(len(values) - 1, int(len(values) * q))] if values else 0


def main():
    start = sys.argv[1] if len(sys.argv) > 1 else ""
    log_dir = sys.argv[2] if len(sys.argv) > 2 else os.path.expanduser("~/Library/Logs/FesilentMouse")
    lines = []
    for path in sorted(glob.glob(os.path.join(log_dir, "mouseshare.log*"))):
        with open(path, encoding="utf-8", errors="replace") as f:
            lines += [l for l in f if l[:26] >= start]
    lines.sort(key=lambda l: l[:27])
    groups = {True: {"inject": [], "link": []}, False: {"inject": [], "link": []}}
    state = None
    for line in lines:
        if "延迟敏感声明" in line:
            state = "enabled=true" in line
        elif state is None:
            continue
        elif "mouseshare::input_perf" in line:
            p = snap("platform", line)
            if p and p[0]:
                groups[state]["inject"].append(p)
        elif "mouseshare::link_perf" in line:
            groups[state]["link"].append(line)
    print(f"起始 {start or '（全部）'}；分组依据：日志中的延迟敏感声明\n")
    header = f"{'指标':<28}{'关闭(=0)':>14}{'开启':>14}"
    print(header)
    print("-" * len(header))
    rows = []
    for enabled in (False, True):
        inj = groups[enabled]["inject"]
        link = groups[enabled]["link"]
        moving = [l for l in link if (snap("one_way_excess", l) or (0,))[0]]
        dense = sum((snap("motion_gaps", l) or (0,))[0] for l in link)
        rows.append({
            "有注入的窗口数": len(inj),
            "注入 p50（窗口中位，µs）": pct([p[1] for p in inj], 0.5),
            "注入 p99（窗口中位，µs）": pct([p[3] for p in inj], 0.5),
            "注入 max（窗口中位，µs）": pct([p[4] for p in inj], 0.5),
            "注入 max（窗口 p90，µs）": pct([p[4] for p in inj], 0.9),
            "注入 max>8ms 窗口占比%": round(100 * sum(p[4] > 8000 for p in inj) / max(len(inj), 1), 2),
            "有移动的链路窗口数": len(moving),
            "单程额外 p99（窗口中位，µs）": pct([snap("one_way_excess", l)[3] for l in moving], 0.5),
            "单程额外 p99（窗口 p90，µs）": pct([snap("one_way_excess", l)[3] for l in moving], 0.9),
            "卡顿率%": round(100 * sum(num("hitches", l) for l in link) / max(dense, 1), 2),
            "丢包率%": round(100 * sum(num("packets_lost", l) for l in link)
                          / max(sum(num("packets_sent", l) for l in link), 1), 2),
            "RTT（窗口中位，µs）": pct([snap("rtt", l)[4] for l in link if snap("rtt", l)[0]], 0.5),
        })
    for key in rows[0]:
        print(f"{key:<28}{rows[0][key]:>14}{rows[1][key]:>14}")
    if min(rows[0]["有注入的窗口数"], rows[1]["有注入的窗口数"]) < 60:
        print("\n注意：某组有注入的窗口不足 60 个（约 5 分钟实际移动），结论可能不稳定。")


if __name__ == "__main__":
    main()
