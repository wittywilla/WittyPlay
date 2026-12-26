#!/usr/bin/env bash
# Builds the app with everything it needs beside it: packaging/build.sh <output folder>
#   <output>/wittyplay-app[.exe]   the program
#   <output>/modules/wittyplay/    the module this repository is, built for this system: its pages, the program that
#                                  runs a game in a closed room, and its credits
#   <output>/credits/              what the app itself is made with, and the licences
# WITTYPLAY_SUPPORT_DIR=<folder> has the support files some cores need; only one that isn't there is asked of the net. Either
# way they must be the ones builds.json pins, or the build stops.
# It builds the starter core from source (a C++ compiler; clang on Windows) and fetches the starter games.
# It needs Rust, Node.js 26 and unzip, and nothing on the computer the app is for. WITTY=<program> uses that `witty`
# instead of building the SDK's. The programs that know the consoles don't come with the app: the person picks them.
set -euo pipefail
mkdir -p "$1"
out=$(cd "$1" && pwd)
[ -z "${WITTYPLAY_SUPPORT_DIR:-}" ] || { WITTYPLAY_SUPPORT_DIR=$(cd "$WITTYPLAY_SUPPORT_DIR" && pwd); export WITTYPLAY_SUPPORT_DIR; }
cd "$(dirname "$0")/.."
root=$PWD
app=$root/crates/wittyplay-app
work=$(mktemp -d)
# The starter core is built here and named in native.json, which is put back as it was when this ends.
cp native.json "$work/native.json"
trap 'cp "$work/native.json" "$root/native.json"; rm -rf "$work"' EXIT
export WITTYPLAY_STARTER_CORE=1
# Nothing of the computer that builds goes into the program: its folders are named as if from nowhere. Where two
# fit, the later one counts, so the home folder comes first.
flags=; cflags=
hide() {
	local from=$1 to=$2
	[ "${OS:-}" != Windows_NT ] || from=$(cygpath -w "$from")
	flags=${flags:+$flags$'\x1f'}--remap-path-prefix=$from=$to
	cflags="$cflags -ffile-prefix-map=$from=$to"
}
hide "$HOME" /home
hide "${CARGO_HOME:-$HOME/.cargo}" /cargo
hide "${RUSTUP_HOME:-$HOME/.rustup}" /rustup
hide "$root" /src
hide "$work" /work
[ -z "${CARGO_TARGET_DIR:-}" ] || hide "$CARGO_TARGET_DIR" /target
export CARGO_ENCODED_RUSTFLAGS=$flags
# The C and C++ parts too, where the compiler knows how (not Microsoft's).
[ "${OS:-}" = Windows_NT ] || export CFLAGS="${CFLAGS:-}$cflags" CXXFLAGS="${CXXFLAGS:-}$cflags"
sdk=$(sed -n 's/^witty-app = .*rev = "\([0-9a-f]*\)".*/\1/p' "$app/Cargo.toml")
from=$(sed -n 's/^witty-app = .*git = "\([^"]*\)".*/\1/p' "$app/Cargo.toml")
exe=; [ "${OS:-}" != Windows_NT ] || exe=.exe

# The module's pages and the support files first: what may be missing shows before the long builds.
npm ci --ignore-scripts --no-audit --no-fund
npm run build

# The app is a workspace of its own: the module's lock file knows nothing of windows and sound.
cd "$app"
cargo build --locked --release
cargo run --locked --release --example credits -- "$work/credits"
cp "${CARGO_TARGET_DIR:-$app/target}/release/wittyplay-app$exe" "$out/"
# The web view the games world is shown in, where it is a library of its own (Linux, FreeBSD).
web=${CARGO_TARGET_DIR:-$app/target}/release/libwitty_webview_gtk.so
[ ! -f "$web" ] || cp "$web" "$out/"
rm -rf "${out:?}/modules" "${out:?}/credits"
mkdir -p "$out/modules/wittyplay"
mv "$work/credits" "$out/credits"
cd "$root"

# The SDK's own tool packs the module as a server gets it: checked, and with the licences of all it is made with.
if [ -z "${WITTY:-}" ]; then
	# Built in a folder of its own: a shared one can hand it parts an older pin left behind.
	cargo install --locked --git "$from" --rev "$sdk" --root "$work/tools" --target-dir "$work/tools-target" witty-cli
	WITTY="$work/tools/bin/witty$exe"
fi
"$WITTY" -C "$root" pack --out "$work/packages"
unzip -q "$work/packages"/wittyplay-*.wmod -d "$out/modules/wittyplay"
chmod +x "$out/modules/wittyplay"/bin/*/*
cp LICENSE NOTICE "$out/"
sed -n 's/^version = "\(.*\)"/\1/p' "$app/Cargo.toml" | head -1 > "$out/version"
# The program must not say where it was made.
if grep -rqaF -e "$HOME/" -e "$root/" "$out"; then echo "A path of this computer is in the package:" >&2; grep -rlaF -e "$HOME/" -e "$root/" "$out" >&2; exit 1; fi
echo "$out"
