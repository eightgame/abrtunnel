#!/usr/bin/env bash
# Installs the Rust core of AbrTunnel (abrtc) with checksum verification.
set -euo pipefail
REPO="eightgame/abrtunnel"
VER="${VER:-v0.5.0}"
DEST="${DEST:-/usr/local/bin/abrtc}"
ASSET="abrtc-x86_64-linux"
SHA256="${SHA256:-b9f3fd14447feb56cb9fee80ae89a9613412f828658c558e56648d5402385f6a}"

tmp="$(mktemp)"
trap 'rm -f "$tmp"' EXIT
echo "[*] downloading abrtc $VER ..."
curl -fsSL -o "$tmp" "https://github.com/${REPO}/releases/download/${VER}/${ASSET}"
echo "${SHA256}  ${tmp}" | sha256sum -c - >/dev/null
install -m755 "$tmp" "$DEST"
echo "[✓] installed $DEST ($VER, sha256 verified)"
