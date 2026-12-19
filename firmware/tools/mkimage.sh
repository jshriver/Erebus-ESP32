#!/bin/sh
# Merge bootloader + partition table + app into one 16 MB flash image for esp-emu.
set -e
cd "$(dirname "$0")/.."
ELF=target/riscv32imafc-unknown-none-elf/release/erebus-esp32s31
OUT=target/emu/flash.bin

echo "🧩 Building merged flash image for esp-emu"
[ -f "$ELF" ] || { echo "❌ $ELF missing: run 'make build' first"; exit 1; }
mkdir -p target/emu
echo "  📦 bootloader + partition table + app (espflash save-image)"
espflash save-image --chip esp32s31 --merge --flash-size 16mb \
    --partition-table partitions.csv "$ELF" "$OUT" >/dev/null
echo "  📏 padding to 16 MB"
python3 - "$OUT" <<'PY'
import sys
out = sys.argv[1]
img = bytearray(open(out, "rb").read())
img += b"\xff" * (16 * 1024 * 1024 - len(img))
open(out, "wb").write(img)
PY
echo "✅ $OUT ready (16 MB). Run it with: make emu"
