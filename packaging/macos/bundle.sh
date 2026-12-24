#!/bin/bash
# Makes WittyPlay.app and its disk image: packaging/macos/bundle.sh <what build.sh made> <output folder>
# It is signed for the Mac that runs it alone: there is no developer's signature yet.
set -euo pipefail
dist=$(cd "$1" && pwd)
mkdir -p "$2"
out=$(cd "$2" && pwd)
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
app="$work/image/WittyPlay.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$dist/wittyplay-app" "$app/Contents/MacOS/"
cp -R "$dist/modules" "$dist/credits" "$dist/LICENSE" "$dist/NOTICE" packaging/icons/icon.icns "$app/Contents/Resources/"
cp packaging/macos/Info.plist "$app/Contents/"
version=$(cat "$dist/version")
# Apple's versions are numbers alone.
plutil -insert CFBundleShortVersionString -string "${version%%-*}" "$app/Contents/Info.plist"
plutil -insert CFBundleVersion -string "${version%%-*}" "$app/Contents/Info.plist"
find "$app/Contents/Resources/modules" -type f -path '*/bin/*' -exec codesign --force --sign - {} \;
codesign --force --sign - "$app"
cp "packaging/macos/Uninstall WittyPlay.command" "$work/image/"
ln -s /Applications "$work/image/Applications"
image="$out/wittyplay-$version-macos-$(uname -m).dmg"
hdiutil create -volname WittyPlay -srcfolder "$work/image" -ov -format UDZO "$image"
echo "$image"
