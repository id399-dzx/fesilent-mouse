#!/bin/bash
# 编译并打包 Fesilent Mouse，与上游使用独立 bundle id。
set -euo pipefail
cd "$(dirname "$0")/.."
VERSION="${1:-0.2.5}"
BIN="target/release/fesilent-mouse"
APP="dist/fesilent-mouse.app"
ICON_SRC="crates/app/icons/icon.png"
# 先确认稳定的签名身份，避免完成编译后才发现指定证书无效。
CODESIGN_IDENTITY="$(python3 -B scripts/select-macos-signing.py)"
cargo build --release -p ms-app --locked
# 手机屏组件（F-1095）：主程序编过了再编它，前面出错时不用白等
python3 -B scripts/phone-screen.py build --version "$VERSION"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$APP/Contents/Helpers"
cp "$BIN" "$APP/Contents/MacOS/fesilent-mouse"
HELPER="$APP/Contents/Helpers/PhoneScreen.app"
rm -rf dist/fesilent-mouse.app/Contents/Helpers/PhoneScreen.app
ditto target/phone-screen/PhoneScreen.app "$HELPER"
mkdir -p target/macos-iconsets
ICON_TMP="$(mktemp -d target/macos-iconsets/icon.XXXXXX)"
trap 'rm -rf "$ICON_TMP"' EXIT
ICONSET="$ICON_TMP/icon.iconset"
mkdir -p "$ICONSET"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" "$ICON_SRC" --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
  retina=$((size * 2))
  sips -z "$retina" "$retina" "$ICON_SRC" --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/icon.icns"
sed -e "s/@VERSION@/${VERSION}/g" scripts/release-Info.plist.in > "$APP/Contents/Info.plist"
# 从里到外签：外层的签名里记着里面每个文件的样子，反过来签会失效。
if [[ "${FESILENT_MACOS_RELEASE:-0}" == "1" ]]; then
  # 正式包每一层都要 Hardened Runtime 和安全时间戳，少一层公证就不通过。
  for part in "$HELPER" "$APP/Contents/MacOS/fesilent-mouse" "$APP"; do
    codesign --force --options runtime --timestamp --sign "$CODESIGN_IDENTITY" "$part"
  done
else
  codesign --force --sign "$CODESIGN_IDENTITY" "$HELPER"
  codesign --force --sign "$CODESIGN_IDENTITY" "$APP"
fi
codesign --verify --deep --strict "$APP"
python3 -B scripts/verify-package.py --kind macos --artifact "$APP" --smoke
if [[ "${FESILENT_MACOS_RELEASE:-0}" == "1" ]]; then
  python3 -B scripts/verify-macos-release.py --app "$APP"
fi
echo "已生成 ${APP}（com.fesilent.mouse，版本 ${VERSION}）"
