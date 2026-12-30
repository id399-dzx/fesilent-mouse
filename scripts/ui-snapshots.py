#!/usr/bin/env python3
"""界面截图回归（F-1072）：用预览模式截下各页面，与上一次的截图逐像素比较。

用法：
  python3 scripts/ui-snapshots.py capture 标签 [页名…]  # 截图到 dist/ui-snapshots/标签/，不写页名就截全部
  python3 scripts/ui-snapshots.py compare 旧标签 新标签  # 逐页报告变化像素比例，并输出差异图

只依赖 Python 标准库；需要在 macOS 本机运行（预览窗口要真的画出来），不进 CI。
截图时窗口缩在屏幕右下角，不抢焦点也点不到，不耽误别人用这台电脑。
改了界面以后：先在改动前 capture 一次作基线，改完再 capture，compare 看哪些页面变了、
变化是否符合预期。变化超过阈值的页面以「变化」标出，差异图把变化的像素涂成品红。
"""
import os, struct, subprocess, sys, time, zlib, signal

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "dist", "ui-snapshots")
BIN = os.path.join(ROOT, "target", "debug", "fesilent-mouse")
BASE = {"FESILENT_UI_PREVIEW": "mac", "FESILENT_UI_PREVIEW_STATE": "connected",
        "FESILENT_UI_PREVIEW_DEVICES": "1", "MS_UI_SIZE": "1180,820"}
WINDOWS_PHONE = {"FESILENT_UI_PREVIEW": "windows", "FESILENT_UI_PREVIEW_SECTION": "phone"}
PAGES = [
    ("workspace", {}),
    ("workspace-empty", {"FESILENT_UI_PREVIEW_STATE": "", "FESILENT_UI_PREVIEW_DEVICES": ""}),
    ("controls", {"FESILENT_UI_PREVIEW_SECTION": "controls"}),
    ("sharing", {"FESILENT_UI_PREVIEW_SECTION": "sharing"}),
    ("about", {"FESILENT_UI_PREVIEW_SECTION": "about"}),
    ("phone", {"FESILENT_UI_PREVIEW_SECTION": "phone", "FESILENT_UI_PREVIEW_PHONE": "waiting"}),
    ("phone-off", {"FESILENT_UI_PREVIEW_SECTION": "phone", "FESILENT_UI_PREVIEW_PHONE": "off"}),
    ("phone-todo", {"FESILENT_UI_PREVIEW_SECTION": "phone", "FESILENT_UI_PREVIEW_PHONE": "conflict"}),
    ("phone-clearing", {"FESILENT_UI_PREVIEW_SECTION": "phone", "FESILENT_UI_PREVIEW_PHONE": "clearing"}),
    ("phone-quitting", {"FESILENT_UI_PREVIEW_SECTION": "phone", "FESILENT_UI_PREVIEW_PHONE": "quitting"}),
    ("phone-other-remote", {"FESILENT_UI_PREVIEW_SECTION": "phone", "FESILENT_UI_PREVIEW_PHONE": "waiting:CrossDesk"}),
    ("phone-models", {"FESILENT_UI_PREVIEW_SECTION": "phone", "FESILENT_UI_PREVIEW_PHONE": "models"}),
    ("phone-default-size", {"FESILENT_UI_PREVIEW_SECTION": "phone", "FESILENT_UI_PREVIEW_PHONE": "conflict",
                            "MS_UI_SIZE": "920,700"}),
    ("phone-smallest", {"FESILENT_UI_PREVIEW_SECTION": "phone", "FESILENT_UI_PREVIEW_PHONE": "conflict",
                        "MS_UI_SIZE": "640,540"}),
    ("align-card", {"FESILENT_UI_PREVIEW_ALIGN_CARD": "1"}),
    ("workspace-dark", {"FESILENT_UI_PREVIEW_THEME": "dark"}),
    ("controls-dark", {"FESILENT_UI_PREVIEW_THEME": "dark", "FESILENT_UI_PREVIEW_SECTION": "controls"}),
    ("workspace-windows", {"FESILENT_UI_PREVIEW": "windows"}),
    ("phone-windows", {**WINDOWS_PHONE, "FESILENT_UI_PREVIEW_PHONE": "waiting"}),
    ("phone-windows-off", {**WINDOWS_PHONE, "FESILENT_UI_PREVIEW_PHONE": "off"}),
    ("phone-windows-install", {**WINDOWS_PHONE, "FESILENT_UI_PREVIEW_PHONE": "permission"}),
    ("phone-windows-installing", {**WINDOWS_PHONE, "FESILENT_UI_PREVIEW_PHONE": "installing"}),
    ("phone-windows-smallest", {**WINDOWS_PHONE, "FESILENT_UI_PREVIEW_PHONE": "permission",
                                "MS_UI_SIZE": "640,540"}),
    ("capsule", {"FESILENT_UI_PREVIEW_CAPSULE": "compact"}),
    ("capsule-locked", {"FESILENT_UI_PREVIEW_CAPSULE": "compact", "FESILENT_UI_PREVIEW_PHONE": "connected"}),
    ("capsule-clipboard", {"FESILENT_UI_PREVIEW_CAPSULE": "expanded"}),
    ("capsule-screen-locked", {"FESILENT_UI_PREVIEW_CAPSULE": "screen", "FESILENT_UI_PREVIEW_PHONE": "connected"}),
    ("capsule-toast", {"FESILENT_UI_PREVIEW_CAPSULE": "toast-phone"}),
    ("capsule-phone", {"FESILENT_UI_PREVIEW_CAPSULE": "phone", "FESILENT_UI_PREVIEW_PHONE": "waiting"}),
    ("capsule-phone-off", {"FESILENT_UI_PREVIEW_CAPSULE": "phone", "FESILENT_UI_PREVIEW_PHONE": "off"}),
    ("capsule-phone-todo", {"FESILENT_UI_PREVIEW_CAPSULE": "phone", "FESILENT_UI_PREVIEW_PHONE": "closed"}),
    ("capsule-phone-clearing", {"FESILENT_UI_PREVIEW_CAPSULE": "phone", "FESILENT_UI_PREVIEW_PHONE": "clearing"}),
    ("capsule-phone-opening", {"FESILENT_UI_PREVIEW_CAPSULE": "phone", "FESILENT_UI_PREVIEW_PHONE": "opening"}),
    ("capsule-phone-missing", {"FESILENT_UI_PREVIEW_CAPSULE": "phone", "FESILENT_UI_PREVIEW_PHONE": "missing"}),
    ("capsule-phone-other", {"FESILENT_UI_PREVIEW_CAPSULE": "phone", "FESILENT_UI_PREVIEW_PHONE": "waiting:CrossDesk"}),
    ("capsule-phone-picking", {"FESILENT_UI_PREVIEW_CAPSULE": "phone", "FESILENT_UI_PREVIEW_PHONE": "picking:CrossDesk"}),
    ("capsule-phone-unseen", {"FESILENT_UI_PREVIEW_CAPSULE": "phone", "FESILENT_UI_PREVIEW_PHONE": "unseen"}),
    ("capsule-phone-models", {"FESILENT_UI_PREVIEW_CAPSULE": "phone", "FESILENT_UI_PREVIEW_PHONE": "models"}),
    ("capsule-phone-dark", {"FESILENT_UI_PREVIEW_CAPSULE": "phone", "FESILENT_UI_PREVIEW_PHONE": "waiting",
                            "FESILENT_UI_PREVIEW_THEME": "dark"}),
    ("capsule-phone-windows", {"FESILENT_UI_PREVIEW": "windows", "FESILENT_UI_PREVIEW_CAPSULE": "phone",
                               "FESILENT_UI_PREVIEW_PHONE": "waiting"}),
    ("capsule-phone-windows-install", {"FESILENT_UI_PREVIEW": "windows", "FESILENT_UI_PREVIEW_CAPSULE": "phone",
                                       "FESILENT_UI_PREVIEW_PHONE": "permission"}),
]
BATCH = 5  # 同时开几个预览：再多会抢显卡，画面还没稳定就截了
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


def start(name, work, extra):
    """开一个预览；胶囊由程序自己存图，主窗口等 request 文件来了才存。"""
    os.makedirs(work, exist_ok=True)
    shot = os.path.join(work, "shot.png")
    if os.path.exists(shot):
        os.remove(shot)
    env = {**os.environ, **BASE, **extra, "FESILENT_UI_CAPTURE_DIR": work}
    if "FESILENT_UI_PREVIEW_CAPSULE" in extra:
        env["FESILENT_CAPSULE_CAPTURE_PATH"] = shot
    env = {k: v for k, v in env.items() if v != ""}
    log = open(os.path.join(work, "log"), "w")
    return subprocess.Popen([BIN, "--log-dir", os.path.join(work, "logs")], env=env, stdout=log, stderr=log)


def capture(label, only=()):
    if not os.path.exists(BIN):
        sys.exit("先 cargo build -p ms-app")
    unknown = set(only) - {name for name, _ in PAGES}
    if unknown:
        sys.exit(f"没有这些页：{'、'.join(sorted(unknown))}")
    pages = [page for page in PAGES if not only or page[0] in only]
    out = os.path.join(OUT, label)
    failed = 0
    for i in range(0, len(pages), BATCH):
        # 每页各用各的目录收截图请求，几个预览才不会抢同一个
        jobs = [(name, os.path.join(out, "work", name), extra) for name, extra in pages[i:i + BATCH]]
        procs = [start(*job) for job in jobs]
        time.sleep(7)
        for name, work, extra in jobs:
            if "FESILENT_UI_PREVIEW_CAPSULE" not in extra:
                open(os.path.join(work, "request"), "w").write("shot.png")
        time.sleep(3)
        for (name, work, _), proc in zip(jobs, procs):
            proc.send_signal(signal.SIGTERM)
            proc.wait(timeout=10)
            shot, page = os.path.join(work, "shot.png"), os.path.join(out, name + ".png")
            ok = os.path.exists(shot)
            if ok:
                os.replace(shot, page)
            elif os.path.exists(page):
                os.remove(page)  # 别把上一次的旧图当成这一次的
            failed += not ok
            gl = "GL error" in open(os.path.join(work, "log"), encoding="utf-8", errors="ignore").read()
            print(f"{name:22s} {'已截图' if ok else '截图失败'}{'  ⚠ 日志有 GL error' if gl else ''}")
    if failed:
        sys.exit(f"{failed} 页没截到，日志在 {os.path.join(out, 'work')}/*/log")


def compare(a, b):
    changed_pages = 0
    for name, _ in PAGES:
        pa, pb = (os.path.join(OUT, x, name + ".png") for x in (a, b))
        if not (os.path.exists(pa) and os.path.exists(pb)):
            print(f"{name:22s} 缺截图"); continue
        wa, ha, ra = read_png(pa); wb, hb, rb = read_png(pb)
        if (wa, ha) != (wb, hb):
            print(f"{name:22s} 尺寸不同 {wa}x{ha} → {wb}x{hb}"); changed_pages += 1; continue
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
        print(f"{name:22s} {mark}  {ratio * 100:.2f}% 像素不同")
    print(f"共 {changed_pages} 页有变化；差异图在 {os.path.join(OUT, b)}/*.diff.png")


if __name__ == "__main__":
    if len(sys.argv) >= 3 and sys.argv[1] == "capture":
        capture(sys.argv[2], sys.argv[3:])
    elif len(sys.argv) == 4 and sys.argv[1] == "compare":
        compare(sys.argv[2], sys.argv[3])
    else:
        sys.exit(__doc__)
