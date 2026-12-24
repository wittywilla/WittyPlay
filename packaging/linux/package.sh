#!/usr/bin/env bash
# Makes the .deb, .rpm and Arch packages, and a .tar.gz for every other Linux:
#   packaging/linux/package.sh <what build.sh made> <output folder>
# Needs nfpm (https://nfpm.goreleaser.com) on the computer that makes them.
set -euo pipefail
dist=$(cd "$1" && pwd)
mkdir -p "$2"
out=$(cd "$2" && pwd)
cd "$(dirname "$0")/../.."
version=$(cat "$dist/version")
case $(uname -m) in
x86_64) arch=amd64 ;;
aarch64) arch=arm64 ;;
*) echo "No packages for $(uname -m)" >&2 && exit 1 ;;
esac
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
bash packaging/linux/stage.sh "$dist" "$stage/root"
sed -e "s|\${STAGE}|$stage/root|; s|\${VERSION}|$version|; s|\${ARCH}|$arch|" packaging/linux/nfpm.yaml > "$stage/nfpm.yaml"
for kind in deb rpm archlinux; do
	case $kind in archlinux) ending=pkg.tar.zst ;; *) ending=$kind ;; esac
	nfpm package --config "$stage/nfpm.yaml" --packager $kind --target "$out/wittyplay-$version-linux-$arch.$ending"
done
# The program finds its module beside it, so this one runs from wherever it is unpacked.
mv "$stage/root/app" "$stage/WittyPlay"
tar -C "$stage" -czf "$out/wittyplay-$version-linux-$arch.tar.gz" WittyPlay
ls -l "$out"
