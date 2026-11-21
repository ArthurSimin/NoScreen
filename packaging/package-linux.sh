#!/usr/bin/env bash
set -euo pipefail

if (( $# != 3 )); then
    printf 'Usage: %s <x86_64|aarch64> <noscreen-binary> <output-directory>\n' "$0" >&2
    exit 1
fi
architecture=$1
binary=$2
output=$3
case $architecture in
    x86_64|aarch64) ;;
    *) printf 'Unsupported release architecture: %s\n' "$architecture" >&2; exit 1 ;;
esac

root=$(cd -- "$(dirname -- "$0")/.." && pwd -P)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
name=NoScreen-linux-$architecture
directory=$work/$name

mkdir -p -- "$directory/assets" "$output"
install -m 0755 -- "$binary" "$directory/noscreen"
strip --strip-unneeded -- "$directory/noscreen"
install -m 0644 -- "$root/io.noscreen.Host.desktop" "$root/INSTALL.md" "$directory/"
install -m 0644 -- "$root/assets/logo.png" "$directory/assets/"
tar -czf "$output/$name.tar.gz" -C "$work" "$name"
