#!/bin/sh
# Builds Ondes.app in target/release from the release binary.
# Usage: packaging/bundle.sh   (then: open target/release/Ondes.app)
#        ONDES_IDENTITY="Developer ID Application: …" packaging/bundle.sh
#        ONDES_IDENTITY=… ONDES_NOTARY_PROFILE=<profile> packaging/bundle.sh
set -eu
cd "$(dirname "$0")/.."
app=target/release/Ondes.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
# A release for other Macs runs on Apple silicon and Intel, built with
# rustup's stable toolchain and both targets; a local build only on this Mac.
if [ -n "${ONDES_NOTARY_PROFILE:-}" ]; then
  cargo=$(rustup which --toolchain stable cargo)
  RUSTC=$(rustup which --toolchain stable rustc) && export RUSTC
  "$cargo" build --locked --release --target aarch64-apple-darwin
  "$cargo" build --locked --release --target x86_64-apple-darwin
  lipo -create -output "$app/Contents/MacOS/Ondes" \
    target/aarch64-apple-darwin/release/ondes target/x86_64-apple-darwin/release/ondes
else
  cargo build --release
  cp target/release/ondes "$app/Contents/MacOS/Ondes"
fi
cp packaging/Ondes.icns "$app/Contents/Resources/Ondes.icns"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Ondes</string>
  <key>CFBundleDisplayName</key><string>Ondes</string>
  <key>CFBundleIdentifier</key><string>local.ondes</string>
  <key>CFBundleExecutable</key><string>Ondes</string>
  <key>CFBundleIconFile</key><string>Ondes</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleLocalizations</key><array><string>en</string><string>fr</string></array>
  <key>NSLocalNetworkUsageDescription</key><string>Ondes finds and controls the Sonos speakers on your local network.</string>
  <key>NSBonjourServices</key><array><string>_sonos._tcp</string></array>
</dict>
</plist>
EOF
# The local network prompt in French for a Mac set to French.
mkdir -p "$app/Contents/Resources/fr.lproj"
cat > "$app/Contents/Resources/fr.lproj/InfoPlist.strings" <<EOF
"NSLocalNetworkUsageDescription" = "Ondes trouve et pilote les enceintes Sonos de votre réseau local.";
EOF
# Signed with $ONDES_IDENTITY when given (a "Developer ID Application"
# certificate), with the hardened runtime and a timestamp; ad hoc
# otherwise. Either way macOS remembers the local network permission.
if [ -n "${ONDES_IDENTITY:-}" ]; then
  codesign --force --options runtime --timestamp --sign "$ONDES_IDENTITY" "$app"
else
  codesign --force --sign - "$app"
fi
# Notarized when $ONDES_NOTARY_PROFILE names a notarytool keychain profile
# (xcrun notarytool store-credentials). The app and the disk image both carry
# their ticket, so Gatekeeper accepts them offline too, and
# target/release/Ondes-<version>.dmg is the file to publish.
if [ -n "${ONDES_NOTARY_PROFILE:-}" ]; then
  [ -n "${ONDES_IDENTITY:-}" ] || { echo "ONDES_NOTARY_PROFILE needs ONDES_IDENTITY" >&2; exit 1; }
  zip=target/release/Ondes.zip
  ditto -c -k --keepParent "$app" "$zip"
  xcrun notarytool submit "$zip" --keychain-profile "$ONDES_NOTARY_PROFILE" --wait
  rm "$zip"
  xcrun stapler staple "$app"
  stage=target/release/dmg
  dmg="target/release/Ondes-$version.dmg"
  rm -rf "$stage" "$dmg"
  mkdir "$stage"
  cp -R "$app" "$stage/"
  ln -s /Applications "$stage/Applications"
  hdiutil create -volname Ondes -srcfolder "$stage" -format UDZO "$dmg"
  rm -rf "$stage"
  codesign --timestamp --sign "$ONDES_IDENTITY" "$dmg"
  xcrun notarytool submit "$dmg" --keychain-profile "$ONDES_NOTARY_PROFILE" --wait
  xcrun stapler staple "$dmg"
  echo "$dmg"
fi
echo "$app"
