#!/usr/bin/env bash
# Pass the QtDeviceChats executable from the local-only macOS build.
set -euo pipefail
binary="${1:?Pass the path to QtDeviceChats}"
test -x "$binary"
command -v qrencode >/dev/null || { echo 'Install qrencode to generate the test codes.' >&2; exit 1; }
umask 077
folder="$(mktemp -d)"
trap 'rm -rf "$folder"' EXIT
qrencode -s 10 -o "$folder/qr.png" '  <b>literal</b> https://example.invalid/?a=2&b=3  '
qrencode -s 10 -o "$folder/qr2.png" 'code two'
HOME="$folder" CFFIXED_USER_HOME="$folder" "$binary" --scan
