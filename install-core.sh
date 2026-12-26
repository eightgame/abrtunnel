#!/usr/bin/env bash
# Installs the Rust core of AbrTunnel (abrtc).
set -euo pipefail
REPO="eightgame/abrtunnel"
VER="${VER:-v0.2.0}"
DEST="${DEST:-/usr/local/bin/abrtc}"
echo "[*] downloading abrtc $VER ..."
curl -fsSL -o "$DEST" "https://github.com/${REPO}/releases/download/${VER}/abrtc-x86_64-linux"
chmod 755 "$DEST"
echo "[✓] installed: $DEST ($($DEST --version 2>/dev/null || echo ok))"
