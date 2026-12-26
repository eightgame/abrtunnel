#!/usr/bin/env bash
# Installs the Rust core of AbrTunnel (abrtc) with checksum verification.
set -euo pipefail
REPO="eightgame/abrtunnel"
VER="${VER:-v0.3.0}"
DEST="${DEST:-/usr/local/bin/abrtc}"
ASSET="abrtc-x86_64-linux"
SHA256="${SHA256:-060396b3c05893c8e2101d03ead0badd67259bf6e66aee7d5e3f9a9517b2f7cc}"

tmp="$(mktemp)"
trap 'rm -f "$tmp"' EXIT
echo "[*] downloading abrtc $VER ..."
curl -fsSL -o "$tmp" "https://github.com/${REPO}/releases/download/${VER}/${ASSET}"
echo "${SHA256}  ${tmp}" | sha256sum -c - >/dev/null
install -m755 "$tmp" "$DEST"
echo "[✓] installed $DEST ($VER, sha256 verified)"
