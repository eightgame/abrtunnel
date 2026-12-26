#!/usr/bin/env bash
set -euo pipefail
RATHOLE_VER="v0.5.0"
BIN_DIR="${BIN_DIR:-/usr/local/bin}"

echo "[*] installing rathole $RATHOLE_VER..."
tmp=$(mktemp -d)
curl -fsSL -o "$tmp/r.zip" \
  "https://github.com/rathole-org/rathole/releases/download/${RATHOLE_VER}/rathole-x86_64-unknown-linux-gnu.zip"
python3 - "$tmp/r.zip" "$tmp" <<'PY'
import sys, zipfile
zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])
PY
install -m755 "$tmp/rathole" "$BIN_DIR/rathole"

echo "[*] installing nxl..."
if [ -f ./nxl.py ]; then install -m755 ./nxl.py "$BIN_DIR/nxl"
else
  curl -fsSL -o "$BIN_DIR/nxl" "https://raw.githubusercontent.com/shahabsahneh/abrtunnel/main/nxl.py"
  chmod 755 "$BIN_DIR/nxl"
fi
ln -sf "$BIN_DIR/nxl" "$BIN_DIR/abrtunnel"
rm -rf "$tmp"
echo "[✓] done — run: nxl --help"
