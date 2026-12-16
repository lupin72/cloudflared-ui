#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
out=${1:-"$root/.scratch/release"}
mkdir -p "$out"
out=$(cd "$out" && pwd -P)
name="Cloudflared UI"
version=1.0.0
file="Cloudflared-UI-$version-universal.dmg"
for dest in "$out/$file" "$out/$file.sha256"; do
  if [[ -e "$dest" || -L "$dest" ]]; then
    echo "Already exists: $dest" >&2
    exit 1
  fi
done

export MACOSX_DEPLOYMENT_TARGET=15.0
export CARGO_TARGET_DIR="$root/src-tauri/target"
# Sign only the outer bundle. Keep both pinned Developer ID signatures intact.
npx --yes @tauri-apps/cli@2.13.1 build --ci --target universal-apple-darwin --bundles app --no-sign -- --locked
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
tmp=$(mktemp -d "${TMPDIR:-/tmp}/cloudflared-release.XXXXXXXX")
# Tauri rejects executable paths containing symlinks such as /var on macOS.
tmp=$(cd "$tmp" && pwd -P)
mounted=false
cleanup() {
  if $mounted; then hdiutil detach "$tmp/mount" || return 1; fi
  rm -rf "$tmp"
}
trap cleanup EXIT
mkdir "$tmp/image" "$tmp/mount" "$tmp/Applications"
app="$tmp/image/$name.app"
ditto --noextattr "$CARGO_TARGET_DIR/universal-apple-darwin/release/bundle/macos/$name.app" "$app"
codesign --force --sign - --timestamp=none "$app"
ln -s /Applications "$tmp/image/Applications"
hdiutil create -fs HFS+ -volname "$name $version" -srcfolder "$tmp/image" -format UDZO "$tmp/$file"
hdiutil verify "$tmp/$file"
hdiutil attach -readonly -nobrowse -noautoopen -mountpoint "$tmp/mount" "$tmp/$file"
mounted=true
test "$(readlink "$tmp/mount/Applications")" = /Applications
codesign --verify --deep --strict --all-architectures "$tmp/mount/$name.app"
installed="$tmp/Applications/$name.app"
ditto "$tmp/mount/$name.app" "$installed"
hdiutil detach "$tmp/mount"
mounted=false

plist="$installed/Contents/Info.plist"
test "$(plutil -extract CFBundleShortVersionString raw "$plist")" = "$version"
test "$(plutil -extract LSMinimumSystemVersion raw "$plist")" = "$MACOSX_DEPLOYMENT_TARGET"
bin="$installed/Contents/MacOS/$(plutil -extract CFBundleExecutable raw "$plist")"
lipo -archs "$bin"
lipo "$bin" -verify_arch x86_64 arm64
codesign --verify --deep --strict --all-architectures --verbose=2 "$installed"
./scripts/cloudflared.sh "$installed"
for exe in "$bin" "$installed/Contents/Resources/cloudflared/"{amd64,arm64}; do
  otool -arch all -L "$exe" > "$tmp/dependencies"
  awk '/^\t/ && !/^\t(\/System\/Library\/|\/usr\/lib\/)/ { print; exit 1 }' "$tmp/dependencies"
done
(cd "$tmp" && env PATH='' "$bin" --verify-bundle)
(cd "$tmp" && shasum -a 256 "$file" > "$file.sha256")
# Hard links fail atomically if another build already created the destination.
ln "$tmp/$file" "$out/$file"
ln "$tmp/$file.sha256" "$out/$file.sha256"
(cd "$out" && shasum -a 256 -c "$file.sha256")
