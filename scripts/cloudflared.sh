#!/bin/sh
set -eu
export PATH=/usr/bin:/bin
cd "$(dirname "$0")/../src-tauri/cloudflared"
version=$(cat version)
requirement='anchor apple generic and identifier "cloudflared" and certificate leaf[subject.OU] = "68WVV388M8"'

# With an absolute .app path, check the installed resources without modifying them.
destination=$PWD
if [ "$#" -gt 0 ]; then
  case "$1" in
    /*.app) destination="$1/Contents/Resources/cloudflared" ;;
    *) echo "Expected an absolute .app path" >&2; exit 1 ;;
  esac
fi

verify() {
  file=$1
  test -f "$file" && test ! -L "$file" && test -x "$file" &&
    echo "$digest  $file" | shasum -a 256 -c - &&
    test "$(lipo -archs "$file")" = "$arch" &&
    codesign --verify --strict -R="$requirement" "$file"
}

prepare() {
  cpu=$1 arch=$2 archive_digest=$3
  digest=$(cat "$cpu.sha256")
  if [ "$destination" != "$PWD" ] || [ -e "$cpu" ]; then
    verify "$destination/$cpu"
    return
  fi
  tmp=$(mktemp -d ../.cloudflared.XXXXXXXX)
  trap 'rm -rf "$tmp"' EXIT
  curl -q --fail --location --proto '=https' --max-redirs 3 --retry 2 --max-time 180 \
    -o "$tmp/release.tgz" "https://github.com/cloudflare/cloudflared/releases/download/$version/cloudflared-darwin-$cpu.tgz"
  echo "$archive_digest  $tmp/release.tgz" | shasum -a 256 -c -
  # Extract only the pinned member to stdout. Never restore archive paths or permissions.
  tar -xzOf "$tmp/release.tgz" cloudflared > "$tmp/$cpu"
  chmod 755 "$tmp/$cpu"
  verify "$tmp/$cpu"
  mv "$tmp/$cpu" "$cpu"
  rm -rf "$tmp"
  trap - EXIT
}

prepare amd64 x86_64 09d1bf18ac1659e14d008e4111be2e312b0227173ace39f96219c8e1fa3bf5a7
prepare arm64 arm64 898c3fbb9660b56c1badc03e9cb978e9c503c206dc9ce611126da681de726d60
