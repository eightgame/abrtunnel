#!/usr/bin/env bash
# Installs the Rust core of AbrTunnel (abrtc) with checksum verification.
set -euo pipefail
REPO="eightgame/abrtunnel"
VER="${VER:-v0.3.0}"
DEST="${DEST:-/usr/local/bin/abrtc}"
ASSET="abrtc-x86_64-linux"
SHA256="${SHA256:-6e9a37667ddb075d055d3d69f86a1f420bd655c799b810e39be99b402ad9ca40}"

tmp="$(mktemp)"
trap 'rm -f "$tmp"' EXIT
echo "[*] downloading abrtc $VER ..."
curl -fsSL -o "$tmp" "https://github.com/${REPO}/releases/download/${VER}/${ASSET}"
echo "${SHA256}  ${tmp}" | sha256sum -c - >/dev/null
install -m755 "$tmp" "$DEST"
echo "[✓] installed $DEST ($VER, sha256 verified)"
