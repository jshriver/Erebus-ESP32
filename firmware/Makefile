# Erebus on ESP32-S31 (16 MB flash, 32 MB PSRAM). See the ESP32-S31 section of ../README.md.
#
#   make build       compile the firmware
#   make flash-net   write nets/net.nnue to the 'nnue' partition (once, or after a new net)
#   make flash       flash bootloader + partition table + firmware
#   make run         flash firmware and open the serial monitor
#   make monitor     serial monitor only
#   make image       merged 16 MB flash image for esp-emu (target/emu/flash.bin)
#   make emu         run that image in esp-emu, UCI on this terminal
#   make emu-tcp     same, UCI on 127.0.0.1:5555 (connect a GUI via tools/uci-bridge.py)
#
# PORT=/dev/ttyUSB0 picks the serial port (espflash asks / auto-detects otherwise).

ELF        := target/riscv32imafc-unknown-none-elf/release/erebus-esp32s31
NET        := ../nets/net.nnue
NET_OFFSET := 0x300000
ESP_EMU    ?= esp-emu
EMU_PORT   ?= 5555
PORT_ARG   := $(if $(PORT),--port $(PORT),)

.PHONY: build flash flash-net run monitor image emu emu-tcp clean

build:
	cargo build --release

flash: build
	espflash flash --chip esp32s31 $(PORT_ARG) --partition-table partitions.csv $(ELF)

flash-net:
	@echo "🧠 Writing $(NET) to the nnue partition at $(NET_OFFSET) (takes a minute)"
	espflash write-bin --chip esp32s31 $(PORT_ARG) $(NET_OFFSET) $(NET)

run: build
	espflash flash --chip esp32s31 $(PORT_ARG) --partition-table partitions.csv --monitor $(ELF)

monitor:
	espflash monitor --chip esp32s31 $(PORT_ARG)

image: build
	tools/mkimage.sh

emu: image
	$(ESP_EMU) --chip esp32s31 --psram-size 32M --firmware target/emu/flash.bin --log-file target/emu/emu.log

emu-tcp: image
	@echo "🔌 UART0 on 127.0.0.1:$(EMU_PORT); GUI engine command: $(CURDIR)/tools/uci-bridge.py tcp:127.0.0.1:$(EMU_PORT)"
	$(ESP_EMU) --chip esp32s31 --psram-size 32M --firmware target/emu/flash.bin --log-file target/emu/emu.log --uart-tcp 127.0.0.1:$(EMU_PORT)

clean:
	cargo clean
