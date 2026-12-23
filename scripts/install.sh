#!/bin/sh
set -eu

version='@VERSION@'
case "$version" in
    ''|*[!a-zA-Z0-9.+-]*) echo 'Installer version is not set' >&2; exit 1 ;;
esac

if [ "$#" -gt 1 ]; then
    echo 'Usage: install.sh [full|slim]' >&2
    exit 1
fi
flavor=${1:-full}
case "$flavor" in
    full|slim) ;;
    *) echo 'Usage: install.sh [full|slim]' >&2; exit 1 ;;
esac

case "$(uname -s)" in
    Darwin) os=apple-darwin ;;
    Linux) os=unknown-linux-gnu ;;
    *) echo 'Unsupported operating system' >&2; exit 1 ;;
esac
case "$(uname -m)" in
    x86_64|amd64) arch=x86_64 ;;
    arm64|aarch64) arch=aarch64 ;;
    *) echo 'Unsupported architecture' >&2; exit 1 ;;
esac

archive="bigquery-emulator-$version-$arch-$os-$flavor.tar.gz"
url="https://github.com/guywaldman/bigquery-emulator/releases/download/v$version"
tmp=$(mktemp -d "${TMPDIR:-/tmp}/bigquery-emulator.XXXXXX")
staged=
trap 'rm -rf "$tmp"; if [ -n "$staged" ]; then rm -f "$staged"; fi' 0
trap 'exit 1' HUP INT TERM
curl -fsSL "$url/$archive" -o "$tmp/$archive"
curl -fsSL "$url/SHA256SUMS" -o "$tmp/SHA256SUMS"
expected=$(awk -v name="$archive" '$2 == name || $2 == "*" name { print $1 }' "$tmp/SHA256SUMS")
case "$expected" in
    *[!a-fA-F0-9]*|'') echo 'Missing or invalid archive checksum' >&2; exit 1 ;;
esac
if [ "${#expected}" -ne 64 ]; then
    echo 'Missing or invalid archive checksum' >&2
    exit 1
fi
if command -v shasum >/dev/null 2>&1; then
    actual=$(shasum -a 256 "$tmp/$archive")
elif command -v sha256sum >/dev/null 2>&1; then
    actual=$(sha256sum "$tmp/$archive")
else
    echo 'shasum or sha256sum is required' >&2
    exit 1
fi
actual=${actual%% *}
if [ "$actual" != "$expected" ]; then
    echo 'Archive checksum mismatch' >&2
    exit 1
fi

tar -xzf "$tmp/$archive" -C "$tmp" bigquery-emulator
[ -f "$tmp/bigquery-emulator" ] || { echo 'Archive has no executable' >&2; exit 1; }
install_dir=${INSTALL_DIR:-"$HOME/.local/bin"}
mkdir -p "$install_dir"
if [ -d "$install_dir/bigquery-emulator" ]; then
    echo "Installation target is a directory" >&2
    exit 1
fi
staged=$(mktemp "$install_dir/.bigquery-emulator.XXXXXX")
cp "$tmp/bigquery-emulator" "$staged"
chmod 755 "$staged"
mv -f "$staged" "$install_dir/bigquery-emulator"
staged=
printf 'Installed bigquery-emulator to %s\n' "$install_dir/bigquery-emulator"
