#!/usr/bin/env bash
# Build CamViewer.dmg, with CamViewer.app in it, for Intel and Apple Silicon Macs. Run from this folder, on a Mac.
# SIGN="Developer ID Application: ..." signs with that certificate. Without it the app is signed for no one in particular.
set -euo pipefail
source tools/env.sh
O=target/mac; ID=com.camviewer.app
# Put it together outside this folder: iCloud marks apps in Documents, and other Macs then call the signature broken.
W="$(mktemp -d)"; trap 'hdiutil detach -quiet "$W/check" 2>/dev/null || true; rm -rf "$W"' EXIT
mkdir "$W/image" "$W/check"; APP="$W/image/CamViewer.app"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
cargo build --release --locked --bin CamViewer --target x86_64-apple-darwin --target aarch64-apple-darwin
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
lipo -create -output "$APP/Contents/MacOS/CamViewer" target/{x86_64,aarch64}-apple-darwin/release/CamViewer
cp assets/icon.icns "$APP/Contents/Resources/icon.icns"
cat > "$APP/Contents/Info.plist" <<P
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>$ID</string>
  <key>CFBundleName</key><string>CamViewer</string>
  <key>CFBundleExecutable</key><string>CamViewer</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.utilities</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSDownloadsFolderUsageDescription</key><string>CamViewer saves snapshots and the videos you download there.</string>
  <key>NSDocumentsFolderUsageDescription</key><string>CamViewer keeps recordings there if you choose a folder in it.</string>
  <key>NSDesktopFolderUsageDescription</key><string>CamViewer keeps recordings there if you choose a folder on it.</string>
  <key>NSRemovableVolumesUsageDescription</key><string>CamViewer keeps recordings there if you choose this drive.</string>
  <key>NSNetworkVolumesUsageDescription</key><string>CamViewer keeps recordings there if you choose this drive.</string>
  <key>NSMicrophoneUsageDescription</key><string>CamViewer sends your voice to the camera's speaker while you use Speak.</string>
  <key>NSLocalNetworkUsageDescription</key><string>CamViewer finds and shows the cameras on your home network.</string>
  <key>NSAppTransportSecurity</key><dict><key>NSAllowsLocalNetworking</key><true/><key>NSAllowsArbitraryLoadsInWebContent</key><true/></dict>
</dict></plist>
P
plutil -lint -s "$APP/Contents/Info.plist"
codesign --force --timestamp=none --identifier "$ID" --sign "${SIGN:--}" "$APP"
codesign --verify --strict "$APP"
# The disk image shows the app next to a shortcut to Applications, to drag it onto.
ln -s /Applications "$W/image/Applications"
hdiutil create -quiet -volname CamViewer -srcfolder "$W/image" -format UDZO "$W/CamViewer.dmg"
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$W/check" "$W/CamViewer.dmg"
codesign --verify --strict "$W/check/CamViewer.app"
rm -rf "$O"; mkdir -p "$O"; cp "$W/CamViewer.dmg" "$O/"
lipo -archs "$APP/Contents/MacOS/CamViewer"; ls -la "$O/CamViewer.dmg"
