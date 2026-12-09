#!/usr/bin/env bash
set -euo pipefail

export PATH="/opt/homebrew/bin:$PATH"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP_NAME="PhotonLogin"
VERSION="0.1.0"
DIST_DIR="$ROOT/dist"
APP_BUNDLE="$DIST_DIR/${APP_NAME}.app"
DMG_PATH="$DIST_DIR/${APP_NAME}_${VERSION}_macos_arm64.dmg"

echo "==> 1. 编译 Tauri v2 Release 二进制..."
cd "$ROOT/src-tauri"
cargo build --release

BIN_PATH="$ROOT/src-tauri/target/release/photon-login-tauri"
ADB_SRC="$ROOT/src-tauri/resources/adb"
if [[ ! -f "$ADB_SRC" ]]; then
  echo "缺少 $ADB_SRC，请先放入 macOS adb 可执行文件" >&2
  exit 1
fi

echo "==> 2. 组装自包含 ${APP_NAME}.app（内置 ADB）..."
rm -rf "$APP_BUNDLE" "$DMG_PATH"
mkdir -p "$APP_BUNDLE/Contents/MacOS" "$APP_BUNDLE/Contents/Resources/resources"

cp "$BIN_PATH" "$APP_BUNDLE/Contents/MacOS/$APP_NAME"
chmod +x "$APP_BUNDLE/Contents/MacOS/$APP_NAME"
cp "$ROOT/src-tauri/icons/icon.icns" "$APP_BUNDLE/Contents/Resources/icon.icns"
cp "$ADB_SRC" "$APP_BUNDLE/Contents/Resources/resources/adb"
chmod +x "$APP_BUNDLE/Contents/Resources/resources/adb"

cat > "$APP_BUNDLE/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>zh_CN</string>
    <key>CFBundleDisplayName</key>
    <string>${APP_NAME}</string>
    <key>CFBundleExecutable</key>
    <string>${APP_NAME}</string>
    <key>CFBundleIconFile</key>
    <string>icon</string>
    <key>CFBundleIdentifier</key>
    <string>local.pspport.photon-login</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>${APP_NAME}</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>${VERSION}</string>
    <key>CFBundleVersion</key>
    <string>1</string>
    <key>LSMinimumSystemVersion</key>
    <string>12.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
PLIST

echo "==> 3. 深度签名并验签..."
codesign --force --deep --sign - "$APP_BUNDLE"
codesign -vvv "$APP_BUNDLE"

echo "==> 4. 生成分发用 DMG 镜像..."
DMG_STAGE="/tmp/photon_login_dmg_stage"
rm -rf "$DMG_STAGE" && mkdir -p "$DMG_STAGE"
ditto "$APP_BUNDLE" "$DMG_STAGE/${APP_NAME}.app"
ln -s /Applications "$DMG_STAGE/Applications"
hdiutil create -volname "$APP_NAME" -srcfolder "$DMG_STAGE" -ov -format UDZO "$DMG_PATH"
rm -rf "$DMG_STAGE"

echo "==> 打包完成:"
ls -lh "$APP_BUNDLE" "$DMG_PATH"
