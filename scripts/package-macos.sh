#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

VERSION="${1:-$(awk -F'"' '/^version[[:space:]]*=/{print $2; exit}' Cargo.toml)}"
ARCH="$(uname -m)"
DIST_DIR="$ROOT_DIR/dist"
APP_DIR="$DIST_DIR/MyGit.app"
ICONSET_DIR="$DIST_DIR/MyGit.iconset"
DMG_STAGING="$DIST_DIR/dmg-root"
DMG_NAME="MyGit-macos-${ARCH}.dmg"
ZIP_NAME="MyGit-macos-${ARCH}.zip"

if [ ! -f "$ROOT_DIR/target/release/mygit" ]; then
  echo "Building release binary..."
  cargo build --release
fi

rm -rf "$APP_DIR" "$ICONSET_DIR" "$DMG_STAGING" "$DIST_DIR/$DMG_NAME" "$DIST_DIR/$ZIP_NAME"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources" "$ICONSET_DIR"

cp "$ROOT_DIR/target/release/mygit" "$APP_DIR/Contents/MacOS/mygit"
chmod +x "$APP_DIR/Contents/MacOS/mygit"

# Generate multi-resolution MyGit.icns from assets/mygit-icon.png using native macOS tools
SRC_ICON="$ROOT_DIR/assets/mygit-icon.png"
if [ -f "$SRC_ICON" ]; then
  sips -z 16 16     "$SRC_ICON" --out "$ICONSET_DIR/icon_16x16.png"      >/dev/null
  sips -z 32 32     "$SRC_ICON" --out "$ICONSET_DIR/icon_16x16@2x.png"   >/dev/null
  sips -z 32 32     "$SRC_ICON" --out "$ICONSET_DIR/icon_32x32.png"      >/dev/null
  sips -z 64 64     "$SRC_ICON" --out "$ICONSET_DIR/icon_32x32@2x.png"   >/dev/null
  sips -z 128 128   "$SRC_ICON" --out "$ICONSET_DIR/icon_128x128.png"    >/dev/null
  sips -z 256 256   "$SRC_ICON" --out "$ICONSET_DIR/icon_128x128@2x.png" >/dev/null
  sips -z 256 256   "$SRC_ICON" --out "$ICONSET_DIR/icon_256x256.png"    >/dev/null
  sips -z 512 512   "$SRC_ICON" --out "$ICONSET_DIR/icon_256x256@2x.png" >/dev/null
  sips -z 512 512   "$SRC_ICON" --out "$ICONSET_DIR/icon_512x512.png"    >/dev/null
  sips -z 1024 1024 "$SRC_ICON" --out "$ICONSET_DIR/icon_512x512@2x.png" >/dev/null
  iconutil -c icns "$ICONSET_DIR" -o "$APP_DIR/Contents/Resources/MyGit.icns"
fi
rm -rf "$ICONSET_DIR"

cat > "$APP_DIR/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>MyGit</string>
  <key>CFBundleExecutable</key>
  <string>mygit</string>
  <key>CFBundleIconFile</key>
  <string>MyGit</string>
  <key>CFBundleIdentifier</key>
  <string>com.lioedor.mygit</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>MyGit</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key>
  <string>12.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key>
  <true/>
</dict>
</plist>
EOF

# Ad-hoc sign so Apple Silicon macOS can launch cleanly
codesign --force --deep --sign - "$APP_DIR"

# Create ZIP archive of MyGit.app
ditto -c -k --sequesterRsrc --keepParent "$APP_DIR" "$DIST_DIR/$ZIP_NAME"

# Create compressed DMG with Applications symlink
mkdir -p "$DMG_STAGING"
cp -R "$APP_DIR" "$DMG_STAGING/MyGit.app"
ln -s /Applications "$DMG_STAGING/Applications"
hdiutil create -volname "MyGit" -srcfolder "$DMG_STAGING" -ov -format UDZO "$DIST_DIR/$DMG_NAME"
rm -rf "$DMG_STAGING"

echo "Packaged:"
echo "  $APP_DIR"
echo "  $DIST_DIR/$ZIP_NAME"
echo "  $DIST_DIR/$DMG_NAME"
