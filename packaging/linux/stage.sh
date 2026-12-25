#!/usr/bin/env bash
# Lays the app out as the packages have it: packaging/linux/stage.sh <what build.sh made> <where to>
set -euo pipefail
dist=$(cd "$1" && pwd)
out=$2
cd "$(dirname "$0")/../.."
id=com.wittywilla.wittyplay
rm -rf "$out"
mkdir -p "$out/app" "$out/share/applications" "$out/share/metainfo"
cp -R "$dist"/{wittyplay-app,libwitty_webview_gtk.so,modules,credits,LICENSE,NOTICE} "$out/app/"
cp packaging/linux/$id.desktop "$out/share/applications/"
cp packaging/linux/$id.metainfo.xml "$out/share/metainfo/"
for size in 16x16 24x24 32x32 48x48 64x64 128x128 256x256 512x512; do
	mkdir -p "$out/share/icons/hicolor/$size/apps"
	cp packaging/icons/$size.png "$out/share/icons/hicolor/$size/apps/$id.png"
done
