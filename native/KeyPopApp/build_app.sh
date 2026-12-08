#!/usr/bin/env bash
# Build KeyPop.app (native SwiftUI popup) and install it to ~/Applications.
set -euo pipefail
cd "$(dirname "$0")"

swift build -c release 2>&1 | tail -5

APP="$HOME/Applications/KeyPop.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp .build/release/KeyPopApp "$APP/Contents/MacOS/KeyPopApp"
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
