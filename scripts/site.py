#!/usr/bin/env python3
"""官网（site/）的检查与字体生成。

python3 scripts/site.py check
    verify.sh 会跑：页内链接有落点、引用的文件都在、分享图是完整网址、下载链接同一个版本、页面上的字都在字体里、
    assets/ 里的文件带着和内容对得上的 ?v=。

python3 scripts/site.py stamp
    换了 assets/ 里的文件、check 报「版本号」时重跑：按文件内容改写页面和样式里的 ?v=。
    浏览器会把这些文件存很久，网址不变就继续用旧的（2026-12-25 上线后，新加的字因此缺字）。

python3 scripts/site.py fonts <NotoSansSC 可变字体.ttf> <Archivo 可变字体.ttf/woff2>
    改了页面文字、check 报「缺字」时重跑：只留页面用到的字，生成 site/assets/fonts/。
    需要 pip install fonttools brotli。两套字体都是 SIL OFL 1.1，许可见同目录 OFL.txt。
"""

import hashlib
import re
import sys
from html.parser import HTMLParser
from pathlib import Path

SITE = Path(__file__).resolve().parent.parent / "site"
FONTS = SITE / "assets" / "fonts"
# 官网网址。页面里以它开头的地址指向自己的文件，按本地文件检查。
HOME = "https://mouse.fesilent.com/"
RELEASE = "https://github.com/id399-dzx/fesilent-mouse/releases/download/"
ASCII = {chr(c) for c in range(0x20, 0x7F)}


class Page(HTMLParser):
    """收集正文文字、id 与引用地址。"""

    def __init__(self, html: str):
        super().__init__()
        self.text, self.ids, self.refs, self.thens, self.skip = [], [], [], [], 0
        self.share = ""
        self.feed(html)

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if tag in ("title", "script", "style"):
            self.skip += 1
        if "id" in a:
            self.ids.append(a["id"])
        if "data-then" in a:
            self.thens.append(a["data-then"])
        self.refs += [a[k] for k in ("href", "src") if a.get(k)]
        if a.get("property") == "og:image":
            self.share = a["content"]
            self.refs.append(self.share)

    def handle_endtag(self, tag):
        if tag in ("title", "script", "style"):
            self.skip -= 1

    def handle_data(self, data):
        if not self.skip:
            self.text.append(data)


ASSET = re.compile(r"(assets/[\w./-]+\.\w+)(?:\?v=(\w*))?")


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()[:8]


def drawn(page: Page) -> set[str]:
    return {c for c in "".join(page.text) if not c.isspace()}


def problems(html: str, css: str, charset: str, exists, version) -> list[str]:
    page, found = Page(html), []
    for dup in sorted({i for i in page.ids if page.ids.count(i) > 1}):
        found.append(f"id「{dup}」重复")
    for ref in sorted({r for r in page.refs if r.startswith("#")} | {f"#{t}" for t in page.thens}):
        if ref[1:] not in page.ids:
            found.append(f"页内链接 {ref} 没有落点")
    refs = [r.removeprefix(HOME) or "index.html" for r in page.refs]
    local = [r for r in refs if not re.match(r"[a-z]+:|#|//", r)]
    local += re.findall(r"url\(([^)]+)\)", css)
    files = {r.partition("?")[0] for r in local}
    found += [f"引用的文件不存在：site/{r}" for r in sorted(files) if not exists(r)]
    for name, v in sorted(set(ASSET.findall(html + css))):
        if exists(name) and v != version(name):
            found.append(f"版本号和文件内容对不上：{name}（重跑 python3 scripts/site.py stamp）")

    if not page.share.startswith(HOME):
        found.append(f"分享预览图要写 {HOME} 开头的完整网址，否则微信等平台读不到图")

    downloads = [r for r in page.refs if r.startswith(RELEASE)]
    versions = {v for r in downloads for v in re.findall(r"v?(\d+\.\d+\.\d+)", r)}
    if not downloads:
        found.append("页面上没有下载链接")
    elif len(versions) != 1:
        found.append(f"下载链接的版本不一致：{'、'.join(sorted(versions))}")

    missing = sorted(drawn(page) - set(charset))
    if missing:
        found.append(f"字体里缺字：{''.join(missing)}（重跑 python3 scripts/site.py fonts …）")
    return found


def check() -> int:
    found = problems(
        (SITE / "index.html").read_text(encoding="utf-8"),
        (SITE / "style.css").read_text(encoding="utf-8"),
        (FONTS / "charset.txt").read_text(encoding="utf-8"),
        lambda ref: (SITE / ref).is_file(),
        lambda ref: digest(SITE / ref),
    )
    print("\n".join(found) or "官网检查通过")
    return 1 if found else 0


def stamp() -> int:
    for name in ("index.html", "style.css"):
        text = (SITE / name).read_text(encoding="utf-8")
        (SITE / name).write_text(
            ASSET.sub(lambda m: f"{m[1]}?v={digest(SITE / m[1])}", text), encoding="utf-8"
        )
    return check()


def fonts(noto: str, archivo: str) -> int:
    from fontTools import subset
    from fontTools.ttLib import TTFont
    from fontTools.varLib import instancer

    wanted = drawn(Page((SITE / "index.html").read_text(encoding="utf-8"))) | ASCII
    FONTS.mkdir(parents=True, exist_ok=True)
    covered: set[str] = set()
    for source, name, chars, weights in (
        (archivo, "archivo.woff2", ASCII, None),
        (noto, "noto-sans-sc.woff2", wanted - ASCII, (400, 900)),
    ):
        font = TTFont(source)
        have = {c for c in chars if ord(c) in font.getBestCmap()}
        options = subset.Options()
        options.layout_features = ["kern", "liga", "tnum", "mark", "locl", "halt", "chws", "palt"]
        options.name_IDs = [0, 1, 2, 5, 13, 14]
        options.hinting = False
        options.notdef_outline = True
        tool = subset.Subsetter(options)
        tool.populate(text="".join(sorted(have)))
        tool.subset(font)
        if weights:
            font = instancer.instantiateVariableFont(font, {"wght": weights})
        font.flavor = "woff2"
        font.save(FONTS / name)
        covered |= have
        print(f"{name}：{len(have)} 个字，{(FONTS / name).stat().st_size / 1024:.0f} KB")
    (FONTS / "charset.txt").write_text("".join(sorted(covered)) + "\n", encoding="utf-8")
    return stamp()


if __name__ == "__main__":
    if sys.argv[1:] == ["check"]:
        sys.exit(check())
    if sys.argv[1:] == ["stamp"]:
        sys.exit(stamp())
    if len(sys.argv) == 4 and sys.argv[1] == "fonts":
        sys.exit(fonts(sys.argv[2], sys.argv[3]))
    sys.exit(__doc__)
