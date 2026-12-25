#!/usr/bin/env python3
"""界面截图回归（F-1072）：用预览模式截下各页面，与上一次的截图逐像素比较。

用法：
  python3 scripts/ui-snapshots.py capture 标签      # 截图到 dist/ui-snapshots/标签/
  python3 scripts/ui-snapshots.py compare 旧标签 新标签  # 逐页报告变化像素比例，并输出差异图

只依赖 Python 标准库；需要在 macOS 本机运行（预览窗口要真的画出来），不进 CI。
改了界面以后：先在改动前 capture 一次作基线，改完再 capture，compare 看哪些页面变了、
变化是否符合预期。变化超过阈值的页面以「变化」标出，差异图把变化的像素涂成品红。
"""
import os, struct, subprocess, sys, time, zlib, signal

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "dist", "ui-snapshots")
BIN = os.path.join(ROOT, "target", "debug", "fesilent-mouse")
BASE = {"FESILENT_UI_PREVIEW": "mac", "FESILENT_UI_PREVIEW_STATE": "connected",
        "FESILENT_UI_PREVIEW_DEVICES": "1"}
PAGES = [
    ("workspace", {}),
    ("workspace-empty", {"FESILENT_UI_PREVIEW_STATE": "", "FESILENT_UI_PREVIEW_DEVICES": ""}),
    ("controls", {"FESILENT_UI_PREVIEW_SECTION": "controls"}),
    ("controls-phone", {"FESILENT_UI_PREVIEW_SECTION": "controls", "FESILENT_UI_PREVIEW_PHONE": "waiting"}),
    ("sharing", {"FESILENT_UI_PREVIEW_SECTION": "sharing"}),
    ("about", {"FESILENT_UI_PREVIEW_SECTION": "about"}),
    ("align-card", {"FESILENT_UI_PREVIEW_ALIGN_CARD": "1"}),
    ("workspace-dark", {"FESILENT_UI_PREVIEW_THEME": "dark"}),
    ("controls-dark", {"FESILENT_UI_PREVIEW_THEME": "dark", "FESILENT_UI_PREVIEW_SECTION": "controls"}),
    ("workspace-windows", {"FESILENT_UI_PREVIEW": "windows"}),
]
THRESHOLD = 0.002  # 变化像素超过 0.2% 才算「变化」（抗锯齿与动画残影会有零星差异）


def read_png(path):
    data = open(path, "rb").read()
    assert data[:8] == b"\x89PNG\r\n\x1a\n", path
    i, idat, w = 8, b"", 0
    while i < len(data):
        n = struct.unpack(">I", data[i:i + 4])[0]
        kind, body = data[i + 4:i + 8], data[i + 8:i + 8 + n]
        if kind == b"IHDR":
            w, h, depth, ctype = struct.unpack(">IIBB", body[:10])
            assert depth == 8 and ctype == 6, "只支持 8 位 RGBA"
        elif kind == b"IDAT":
            idat += body
        i += 12 + n
    raw, stride, rows, prev = zlib.decompress(idat), w * 4, [], bytearray(w * 4)
    for y in range(h):
        f, line = raw[y * (stride + 1)], bytearray(raw[y * (stride + 1) + 1:(y + 1) * (stride + 1)])
        for x in range(stride):
            a = line[x - 4] if x >= 4 else 0
            b, c = prev[x], prev[x - 4] if x >= 4 else 0
            if f == 1: line[x] = (line[x] + a) & 255
            elif f == 2: line[x] = (line[x] + b) & 255
            elif f == 3: line[x] = (line[x] + (a + b) // 2) & 255
            elif f == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                line[x] = (line[x] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        rows.append(bytes(line)); prev = line
    return w, h, rows


def write_png(path, w, h, rows):
    raw = b"".join(b"\x00" + r for r in rows)
    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body) & 0xFFFFFFFF)
    with open(path, "wb") as fh:
        fh.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
                 + chunk(b"IDAT", zlib.compress(raw, 6)) + chunk(b"IEND", b""))


def capture(label):
    if not os.path.exists(BIN):
        sys.exit("先 cargo build -p ms-app")
    out = os.path.join(OUT, label)
    os.makedirs(out, exist_ok=True)
    for name, extra in PAGES:
        env = dict(os.environ)
        env.update(BASE)
        env.update(extra)
        env.update(FESILENT_UI_CAPTURE_DIR=out, MS_UI_SIZE="1180,820")
        env = {k: v for k, v in env.items() if v != ""}
        log = open(os.path.join(out, name + ".log"), "w")
        proc = subprocess.Popen([BIN, "--log-dir", os.path.join(out, "logs")], env=env, stdout=log, stderr=log)
        time.sleep(7)
        open(os.path.join(out, "request"), "w").write(name + ".png")
        time.sleep(3)
        proc.send_signal(signal.SIGTERM)
        proc.wait(timeout=10)
        log.close()
        gl = "GL error" in open(os.path.join(out, name + ".log"), encoding="utf-8", errors="ignore").read()
        ok = os.path.exists(os.path.join(out, name + ".png"))
        print(f"{name:20s} {'已截图' if ok else '截图失败'}{'  ⚠ 日志有 GL error' if gl else ''}")


def compare(a, b):
    changed_pages = 0
    for name, _ in PAGES:
        pa, pb = (os.path.join(OUT, x, name + ".png") for x in (a, b))
        if not (os.path.exists(pa) and os.path.exists(pb)):
            print(f"{name:20s} 缺截图"); continue
        wa, ha, ra = read_png(pa); wb, hb, rb = read_png(pb)
        if (wa, ha) != (wb, hb):
            print(f"{name:20s} 尺寸不同 {wa}x{ha} → {wb}x{hb}"); changed_pages += 1; continue
        diff_rows, changed = [], 0
        for y in range(ha):
            row_a, row_b, out = ra[y], rb[y], bytearray(rb[y])
            for x in range(0, wa * 4, 4):
                if max(abs(row_a[x + k] - row_b[x + k]) for k in range(3)) > 24:
                    changed += 1; out[x:x + 4] = b"\xff\x00\xff\xff"
            diff_rows.append(bytes(out))
        ratio = changed / (wa * ha)
        mark = "变化" if ratio > THRESHOLD else "一致"
        if ratio > THRESHOLD:
            changed_pages += 1
            write_png(os.path.join(OUT, b, name + ".diff.png"), wa, ha, diff_rows)
        print(f"{name:20s} {mark}  {ratio * 100:.2f}% 像素不同")
    print(f"共 {changed_pages} 页有变化；差异图在 {os.path.join(OUT, b)}/*.diff.png")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "capture":
        capture(sys.argv[2])
    elif len(sys.argv) == 4 and sys.argv[1] == "compare":
        compare(sys.argv[2], sys.argv[3])
    else:
        sys.exit(__doc__)
