#!/bin/sh
# Merge bootloader + partition table + app + net into one 16 MB flash image for esp-emu.
set -e
cd "$(dirname "$0")/.."
ELF=target/riscv32imafc-unknown-none-elf/release/erebus-esp32s31
NET=../nets/net.nnue
OUT=target/emu/flash.bin
NET_OFFSET=0x300000

echo "🧩 Building merged flash image for esp-emu"
[ -f "$ELF" ] || { echo "❌ $ELF missing: run 'make build' first"; exit 1; }
mkdir -p target/emu
echo "  📦 bootloader + partition table + app (espflash save-image)"
espflash save-image --chip esp32s31 --merge --flash-size 16mb \
    --partition-table partitions.csv "$ELF" "$OUT" >/dev/null
echo "  🧠 net $(du -h "$NET" | cut -f1) -> nnue partition @ $NET_OFFSET"
python3 - "$OUT" "$NET" "$NET_OFFSET" <<'PY'
import sys
out, net, off = sys.argv[1], sys.argv[2], int(sys.argv[3], 16)
img = bytearray(open(out, "rb").read())
img += b"\xff" * (16 * 1024 * 1024 - len(img))
data = open(net, "rb").read()
img[off:off + len(data)] = data
open(out, "wb").write(img)
PY
echo "✅ $OUT ready (16 MB). Run it with: make emu"
