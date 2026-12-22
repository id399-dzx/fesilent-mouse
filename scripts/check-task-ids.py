#!/usr/bin/env python3
"""任务编号检查（2026-12-21 复盘 R9）。

两个会话 / 工具各自起编号，曾让 F-1063、F-1064、F-1065 各指两件事，F-1069、F-1070
根本没登记，复盘和对账时只能靠猜。本脚本在 verify.sh 里检查：

1. TASKS.md 表格里的任务编号不重复；
2. 本分支相对 origin/main 的新提交里，标题提到的 F-/T- 编号都已在 TASKS.md 登记。

用法：python3 scripts/check-task-ids.py [基准分支，默认 origin/main]
"""

import re
import subprocess
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ROW = re.compile(r"^\|\s*((?:F|T)-\d{3,4}[a-z]?)\s*\|")
REF = re.compile(r"\b((?:F|T)-\d{3,4}[a-z]?)\b")


def task_ids(text: str) -> list[str]:
    return [m.group(1) for line in text.splitlines() if (m := ROW.match(line))]


def branch_subjects(base: str) -> list[str]:
    try:
        out = subprocess.run(
            ["git", "log", "--format=%s", f"{base}..HEAD"],
            cwd=ROOT, capture_output=True, text=True, check=True,
        ).stdout
    except (subprocess.CalledProcessError, FileNotFoundError):
        return []  # 没有基准分支（如离线新克隆）时只做第 1 项
    return [s for s in out.splitlines() if not s.startswith("Merge ")]


def problems(tasks_text: str, subjects: list[str]) -> list[str]:
    ids = task_ids(tasks_text)
    found = []
    for tid, n in sorted(Counter(ids).items()):
        if n > 1:
            found.append(f"TASKS.md 里 {tid} 出现 {n} 次：编号必须唯一")
    known = set(ids)
    for subject in subjects:
        for tid in REF.findall(subject):
            if tid not in known:
                found.append(f"提交「{subject}」引用的 {tid} 未在 TASKS.md 登记")
    return found


def main() -> int:
    base = sys.argv[1] if len(sys.argv) > 1 else "origin/main"
    found = problems((ROOT / "TASKS.md").read_text(encoding="utf-8"), branch_subjects(base))
    for p in found:
        print(p)
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
