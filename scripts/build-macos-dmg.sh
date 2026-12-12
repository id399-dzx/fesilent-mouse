#!/bin/bash
# 把已构建的 dist/fesilent-mouse.app 做成 macOS 安装磁盘映像（拖入「应用程序」即安装）。
# 用法：bash scripts/build-macos-dmg.sh 版本 [App 路径] [输出 .dmg 路径]
set -euo pipefail
cd "$(dirname "$0")/.."
VERSION="${1:?需要版本号}"
APP="${2:-dist/fesilent-mouse.app}"
OUT="${3:-dist/FesilentMouse-${VERSION}-macOS-arm64.dmg}"
if [[ ! -d "$APP" ]]; then
  echo "找不到 App：$APP（先运行 scripts/build-macos-app.sh）" >&2
  exit 2
fi
STAGE="$(mktemp -d "${TMPDIR:-/tmp}/fesilent-dmg.XXXXXX")"
trap 'rm -rf "$STAGE"' EXIT
# 映像里以用户可读的名字呈现；签名随 App 目录一起复制（ditto 保留扩展属性与签名）。
ditto "$APP" "$STAGE/Fesilent Mouse.app"
ln -s /Applications "$STAGE/Applications"
rm -f "$OUT"
hdiutil create -quiet -volname "Fesilent Mouse ${VERSION}" -srcfolder "$STAGE" \
  -fs HFS+ -format UDZO -imagekey zlib-level=9 -ov "$OUT"
# 校验：映像可挂载、内含 App 与「应用程序」快捷方式、App 签名完好。
MNT="$(mktemp -d "${TMPDIR:-/tmp}/fesilent-dmg-mnt.XXXXXX")"
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$MNT" "$OUT"
trap 'hdiutil detach -quiet "$MNT" >/dev/null 2>&1 || true; rm -rf "$STAGE" "$MNT"' EXIT
test -d "$MNT/Fesilent Mouse.app"
test -L "$MNT/Applications"
codesign --verify --deep --strict "$MNT/Fesilent Mouse.app"
hdiutil detach -quiet "$MNT"
echo "已生成 $OUT"
