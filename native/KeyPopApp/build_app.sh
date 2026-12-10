#!/usr/bin/env bash
# Build KeyPop.app (native SwiftUI popup) and install it to ~/Applications.
# Overrides for CI/release builds:
#   KEYPOP_APP_OUT=/path/KeyPop.app   where to assemble the bundle
#   KEYPOP_UNIVERSAL=1                build arm64 + x86_64 universal binary
set -euo pipefail
cd "$(dirname "$0")"

if [ "${KEYPOP_UNIVERSAL:-}" = "1" ]; then
  swift build -c release --arch arm64 --arch x86_64 2>&1 | tail -5
  BIN=".build/apple/Products/Release/KeyPopApp"
else
  swift build -c release 2>&1 | tail -5
  BIN=".build/release/KeyPopApp"
fi

APP="${KEYPOP_APP_OUT:-$HOME/Applications/KeyPop.app}"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/KeyPopApp"
cat > "$APP/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>KeyPop</string>
  <key>CFBundleDisplayName</key><string>KeyPop</string>
  <key>CFBundleIdentifier</key><string>vn.kien.keypop</string>
  <key>CFBundleVersion</key><string>0.2.0</string>
  <key>CFBundleShortVersionString</key><string>0.2.0</string>
  <key>CFBundleExecutable</key><string>KeyPopApp</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
echo "Built: $APP"
