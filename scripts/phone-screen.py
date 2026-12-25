#!/usr/bin/env python3
"""手机屏组件（helpers/phone-screen）：核对源码、编译、跑测试。

  check     上游源码与 Snug 原版一致、补丁能打上、手机上看得到的文字里没有「Snug」（verify.sh 会跑，不编译）
  build     编出 target/phone-screen/PhoneScreen.app，最后一行打印它的路径
  test      跑组件自己的和上游自带的测试
  refresh   把 target/phone-screen/pkg 里对上游文件的改动重新写成 snug.patch
  checksum  换上游版本后重写 upstream.sha256

上游文件原样放在 helpers/phone-screen/upstream，改动只写在 snug.patch 里；编译用的是打过补丁的副本
target/phone-screen/pkg，内容没变的文件不动它的修改时间，这样只重编改过的部分。
"""

import argparse
import difflib
import hashlib
import os
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "helpers/phone-screen"
UPSTREAM = SRC / "upstream"
PATCH = SRC / "snug.patch"
SUMS = SRC / "upstream.sha256"
OUT = ROOT / "target/phone-screen"
PKG = OUT / "pkg"
APP = OUT / "PhoneScreen.app"
PRODUCT = "fesilent-phone-screen"
# 手机上看得到文字的地方：这些文件里除了日志，字符串不能再出现原来的名字
VISIBLE = ("upstream/Sources/Snug/Screens", "upstream/Sources/Snug/UI")


class Failure(Exception):
    """能直接给人看的失败原因。"""


def run(command, **kwargs):
    result = subprocess.run([str(part) for part in command], **kwargs)
    if result.returncode != 0:
        output = (result.stdout or b"") + (result.stderr or b"")
        if isinstance(output, bytes):
            output = output.decode("utf-8", "replace")
        raise Failure(f"{command[0]} 失败（退出码 {result.returncode}）\n{output[-4000:]}".rstrip())
    return result


def upstream_files():
    return sorted(
        path.relative_to(UPSTREAM).as_posix()
        for path in UPSTREAM.rglob("*")
        if path.is_file() and path.name != ".DS_Store"
    )


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def verify_checksums():
    if not SUMS.is_file():
        raise Failure(f"缺少 {SUMS.relative_to(ROOT)}")
    expected = {}
    for line in SUMS.read_text(encoding="utf-8").splitlines():
        if line and not line.startswith("#"):
            value, name = line.split("  ", 1)
            expected[name] = value
    actual = upstream_files()
    missing = sorted(set(expected) - set(actual))
    extra = sorted(set(actual) - set(expected))
    changed = [name for name in actual if name in expected and digest(UPSTREAM / name) != expected[name]]
    problems = (
        [f"少了 {name}" for name in missing]
        + [f"多了 {name}" for name in extra]
        + [f"被改过 {name}" for name in changed]
    )
    if problems:
        raise Failure(
            "helpers/phone-screen/upstream 与 Snug 原版不一致（改动应写进 snug.patch，见 README）：\n  "
            + "\n  ".join(problems[:20])
        )
    verify_committable()
    return len(actual)


def verify_committable():
    """文件在本机、却被 .gitignore 挡住的，提交后别处就没有：本机样样正常，到 CI 才报「少了」。"""
    ignored = subprocess.run(
        ["git", "ls-files", "--others", "--ignored", "--exclude-standard", "--", SRC],
        cwd=ROOT, capture_output=True, text=True,
    )
    names = [name for name in ignored.stdout.splitlines() if not name.endswith(".DS_Store")]
    if ignored.returncode == 0 and names:
        raise Failure("这些文件被 .gitignore 挡住了，提交不上去：\n  " + "\n  ".join(names))


def patched_copy(target):
    """把 helpers/phone-screen 拷到 target 并打上补丁；打不干净就报错。"""
    if target.exists():
        shutil.rmtree(target)
    shutil.copytree(SRC, target, ignore=shutil.ignore_patterns(".DS_Store", "snug.patch", "upstream.sha256"))
    result = subprocess.run(
        ["patch", "-p1", "-s", "-F", "0", "-i", str(PATCH), "-d", str(target / "upstream")],
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
    )
    leftovers = [path.name for path in target.rglob("*") if path.suffix in (".rej", ".orig")]
    if result.returncode != 0 or leftovers:
        raise Failure(f"snug.patch 打不干净：{(result.stdout + result.stderr).strip()} {leftovers}")


def visible_leftovers(package):
    """手机上看得到的文字里还剩哪些原来的名字。"""
    found = []
    for folder in VISIBLE:
        for path in sorted((package / folder).rglob("*.swift")):
            for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
                code = re.sub(r"(^|\s)//.*", "", line)
                if "Log." in code:
                    continue
                for text in re.findall(r'"((?:[^"\\]|\\.)*)"', code):
                    if "Snug" in text:
                        found.append(f"{path.relative_to(package)}:{number} {text}")
    return found


def sync(source, target):
    """让 target 和 source 内容一致；内容相同的文件不碰，保住修改时间。"""
    wanted = {path.relative_to(source) for path in source.rglob("*") if path.is_file()}
    if target.exists():
        for path in [path for path in target.rglob("*") if path.is_file()]:
            if path.relative_to(target) not in wanted:
                path.unlink()
    for name in wanted:
        old, new = target / name, source / name
        if old.is_file() and old.read_bytes() == new.read_bytes():
            continue
        old.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(new, old)


def verified_copy(target):
    """核对过的源码拷到 target 并打上补丁，返回上游有多少个文件。"""
    count = verify_checksums()
    patched_copy(target)
    leftovers = visible_leftovers(target)
    if leftovers:
        raise Failure("手机上看得到的文字里还有「Snug」：\n  " + "\n  ".join(leftovers))
    return count


def check():
    """只核对。用自己的临时目录，不碰编译用的副本：校验和编译常常同时在跑。"""
    OUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="check-", dir=OUT) as folder:
        return verified_copy(Path(folder) / "pkg")


def prepare():
    fresh = OUT / "next"
    verified_copy(fresh)
    sync(fresh, PKG)
    shutil.rmtree(fresh)


def developer_dir():
    """用哪套 Swift 工具。FESILENT_PHONE_DEVELOPER_DIR 只管这个组件，主程序照用系统默认的那套（CI 上两者不同）。"""
    if override := os.environ.get("FESILENT_PHONE_DEVELOPER_DIR"):
        if not Path(override).is_dir():
            raise Failure(f"FESILENT_PHONE_DEVELOPER_DIR 指向的工具不存在：{override}")
        return override
    found = os.environ.get("DEVELOPER_DIR") or subprocess.run(
        ["xcode-select", "-p"], capture_output=True, text=True
    ).stdout.strip()
    if not found:
        raise Failure("没有 Swift 工具：先运行 xcode-select --install")
    return found


def sdk_arguments():
    """选开发包。命令行工具自带的 27.0 开发包要一个只有 Xcode 才有的宏插件，编不了界面，所以固定用 26.x。"""
    if override := os.environ.get("FESILENT_PHONE_SDK"):
        if not Path(override).is_dir():
            raise Failure(f"FESILENT_PHONE_SDK 指向的开发包不存在：{override}")
        return ["--sdk", override]
    developer = developer_dir()
    if not developer.rstrip("/").endswith("CommandLineTools"):
        return []
    versions = []
    for path in (Path(developer) / "SDKs").glob("MacOSX26*.sdk"):
        if match := re.fullmatch(r"MacOSX(26(?:\.\d+)?)\.sdk", path.name):
            versions.append((tuple(int(part) for part in match[1].split(".")), path))
    if not versions:
        raise Failure(f"{developer}/SDKs 里没有 macOS 26 的开发包；装 Xcode 26 或更新命令行工具")
    return ["--sdk", str(max(versions)[1])]


def swift(action, *extra, **kwargs):
    command = ["swift", action, "--package-path", PKG, "--scratch-path", OUT / "build", *sdk_arguments(), *extra]
    return run(command, env={**os.environ, "DEVELOPER_DIR": developer_dir()}, **kwargs)


def testing_macros():
    """明写测试宏插件的目录。只装了命令行工具时，Swift 6.4 自己找，偶尔会漏，报「plugin for module
    'TestingMacros' not found」：从零编译各 5 次，不写失败 2 次，明写都成功（F-1098）。Xcode 里没有这个目录。"""
    folder = Path(developer_dir()) / "usr/lib/swift/host/plugins/testing"
    return ("-Xswiftc", "-plugin-path", "-Xswiftc", folder) if folder.is_dir() else ()


def build(version):
    prepare()
    options = ("-c", "release", "--arch", "arm64")
    swift("build", *options, "--product", PRODUCT)
    folder = swift("build", *options, "--show-bin-path", capture_output=True).stdout.decode().strip()
    if APP.exists():
        shutil.rmtree(APP)
    (APP / "Contents/MacOS").mkdir(parents=True)
    (APP / "Contents/Resources").mkdir()
    binary = APP / "Contents/MacOS" / PRODUCT
    shutil.copy(Path(folder) / PRODUCT, binary)
    run(["strip", "-x", binary], capture_output=True)
    shutil.copy(UPSTREAM / "Assets/device-models.json", APP / "Contents/Resources/")
    shutil.copy(SRC / "LICENSES.txt", APP / "Contents/Resources/")
    info = plistlib.loads((SRC / "Info.plist.in").read_bytes().replace(b"@VERSION@", version.encode()))
    (APP / "Contents/Info.plist").write_bytes(plistlib.dumps(info))
    # 去掉符号会让编译器打的签名失效，先补一个本机签名；正式的身份由 build-macos-app.sh 签
    run(["codesign", "--force", "--sign", "-", APP], capture_output=True)
    print(f"组件 {binary.stat().st_size / 1048576:.1f} MB")
    print(APP)


def refresh():
    if not PKG.is_dir():
        raise Failure("还没有编译用的副本：先运行 build")
    chunks = []
    for name in upstream_files():
        if not name.endswith((".swift", ".h", ".m")):
            continue
        old = (UPSTREAM / name).read_text(encoding="utf-8").splitlines(keepends=True)
        path = PKG / "upstream" / name
        if not path.is_file():
            raise Failure(f"副本里少了 {name}：不要的文件应从 upstream 里去掉，不写进补丁")
        new = path.read_text(encoding="utf-8").splitlines(keepends=True)
        chunks += difflib.unified_diff(old, new, f"a/{name}", f"b/{name}")
    PATCH.write_text("".join(chunks), encoding="utf-8")
    print(f"已写 {PATCH.relative_to(ROOT)}：{sum(1 for line in chunks if line.startswith('--- '))} 个文件")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("action", choices=("check", "build", "test", "refresh", "checksum"))
    parser.add_argument("--version", default="0.0.0")
    options = parser.parse_args()
    try:
        if options.action == "check":
            print(f"上游 {check()} 个文件与原版一致，补丁可用")
        elif options.action == "build":
            build(options.version)
        elif options.action == "test":
            prepare()
            swift("test", *testing_macros())
        elif options.action == "refresh":
            refresh()
        else:
            revision = (UPSTREAM / "VERSION").read_text(encoding="utf-8").strip()
            lines = [f"# Snug v{revision}（https://github.com/zephyr4123/snug）留用文件的校验和"]
            lines += [f"{digest(UPSTREAM / name)}  {name}" for name in upstream_files()]
            SUMS.write_text("\n".join(lines) + "\n", encoding="utf-8")
            print(f"已写 {len(lines) - 1} 个文件的校验和")
    except Failure as failure:
        print(f"error: {failure}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
