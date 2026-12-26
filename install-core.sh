#!/usr/bin/env bash
# Installs the Rust core of AbrTunnel (abrtc) with checksum verification.
set -euo pipefail
REPO="eightgame/abrtunnel"
VER="${VER:-v0.4.0}"
DEST="${DEST:-/usr/local/bin/abrtc}"
ASSET="abrtc-x86_64-linux"
SHA256="${SHA256:-6126d17542df4023ca71cee3321921e61cb3c03b93c35dc3112386272b4edab5}"

tmp="$(mktemp)"
trap 'rm -f "$tmp"' EXIT
echo "[*] downloading abrtc $VER ..."
curl -fsSL -o "$tmp" "https://github.com/${REPO}/releases/download/${VER}/${ASSET}"
echo "${SHA256}  ${tmp}" | sha256sum -c - >/dev/null
install -m755 "$tmp" "$DEST"
echo "[✓] installed $DEST ($VER, sha256 verified)"
