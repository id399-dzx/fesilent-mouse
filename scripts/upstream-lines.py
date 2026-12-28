#!/usr/bin/env python3
"""还有多少代码和上游 MouseShare 相同（F-1113：把上游代码换成自己写的）。

  python3 scripts/upstream-lines.py            按文件列出还剩多少行
  python3 scripts/upstream-lines.py check      比 scripts/upstream-lines.json 记的多就报错
  python3 scripts/upstream-lines.py record     换掉一批以后，把新的（更小的）数记下来

怎么算「相同」：去掉空行、注释和只有括号的行，连续 3 行和上游最后一次提交里的某处一样，这 3 行就都算。
只比内容，不看提交历史，所以把旧代码搬进新文件也会算进来。上游提交不在本机时（例如 CI 的浅克隆）跳过。
"""
import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
RECORD = ROOT / "scripts/upstream-lines.json"
UPSTREAM = "aad6259d767859a8399088b3253cee623b5e8cff"  # 上游作者的最后一次提交，之后都是我们自己的
RUN = 3
SKIP = re.compile(r"^(//|/\*|\*|#\[|#!|$)|^[\W_]*(else)?[\W_]*$")


def git(*args):
    return subprocess.run(["git", "-C", str(ROOT), *args], capture_output=True, text=True)


def lines(text):
    """[(行号, 去掉空白的内容)]，不含注释、空行和只有括号的行。"""
    found = ((n, re.sub(r"\s+", "", line)) for n, line in enumerate(text.splitlines(), 1))
    return [(n, line) for n, line in found if not SKIP.match(line)]


def runs(code):
    return zip(*(code[i:] for i in range(RUN)))


def count():
    names = git("ls-tree", "-r", "--name-only", UPSTREAM).stdout.split("\n")
    theirs = set()
    for name in names:
        if name.endswith(".rs"):
            code = lines(git("show", f"{UPSTREAM}:{name}").stdout)
            theirs.update(tuple(line for _, line in run) for run in runs(code))
    left = {}
    for path in sorted(ROOT.glob("crates/**/*.rs")):
        same = set()
        for run in runs(lines(path.read_text(encoding="utf-8"))):
            if tuple(line for _, line in run) in theirs:
                same.update(n for n, _ in run)
        if same:
            left[path.relative_to(ROOT).as_posix()] = len(same)
    return left


def main():
    what = sys.argv[1] if len(sys.argv) > 1 else "list"
    if git("cat-file", "-e", f"{UPSTREAM}^{{commit}}").returncode:
        print("跳过：本机没有上游的提交记录，没法比对")
        return 0
    now = count()
    total = sum(now.values())
    if what == "record":
        RECORD.write_text(json.dumps(now, indent=1, sort_keys=True) + "\n", encoding="utf-8")
        print(f"已记下：{len(now)} 个文件，{total} 行")
    elif what == "check":
        before = json.loads(RECORD.read_text(encoding="utf-8"))
        more = [f"{name}：{before.get(name, 0)} → {n} 行" for name, n in now.items() if n > before.get(name, 0)]
        if more:
            print("和上游相同的代码变多了（只能减少，见 F-1113）：", *more, sep="\n  ")
            return 1
        print(f"和上游相同的代码：{len(now)} 个文件，{total} 行，没有变多")
    elif what == "list":
        for name, n in sorted(now.items(), key=lambda item: -item[1]):
            print(f"{n:5} {name}")
        print(f"{total:5} 合计（{len(now)} 个文件）")
    else:
        sys.exit(__doc__)
    return 0


if __name__ == "__main__":
    sys.exit(main())
