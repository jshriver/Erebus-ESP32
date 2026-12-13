#!/usr/bin/env python3
"""Run Erebus-on-ESP32 as a normal UCI engine: point a chess GUI at this script.

It joins the GUI's stdin/stdout to the board's UART0, either a serial port or the
emulator's TCP UART (`esp-emu ... --uart-tcp 127.0.0.1:5555`):

    uci-bridge.py /dev/ttyUSB0            # real board, 115200 baud
    uci-bridge.py /dev/ttyACM0 921600     # other baud (must match firmware BAUD)
    uci-bridge.py tcp:127.0.0.1:5555      # esp-emu

Until the firmware is up (it prints `info string ready`, or answers the `isready`
probes sent meanwhile, e.g. when it booted before we connected), GUI commands are
held back and the boot log goes to stderr, so the GUI only ever sees UCI.
Standard library only.
"""

import os
import select
import socket
import sys
import termios
import time
import tty

READY = b"info string ready"
READY_TIMEOUT = 30.0  # seconds; the net takes ~0.3 s to load, a cold boot a bit more

BAUDS = {
    9600: termios.B9600, 19200: termios.B19200, 38400: termios.B38400,
    57600: termios.B57600, 115200: termios.B115200, 230400: termios.B230400,
    460800: getattr(termios, "B460800", None), 921600: getattr(termios, "B921600", None),
}


def log(msg):
    sys.stderr.write(f"[uci-bridge] {msg}\n")
    sys.stderr.flush()


def open_port(target, baud):
    """Return (read_fd, write_fn)."""
    if target.startswith("tcp:"):
        host, port = target[4:].rsplit(":", 1)
        sock = socket.create_connection((host, int(port)))
        sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        return sock.fileno(), sock.sendall
    speed = BAUDS.get(baud)
    if speed is None:
        sys.exit(f"unsupported baud rate {baud}")
    fd = os.open(target, os.O_RDWR | os.O_NOCTTY)
    tty.setraw(fd)
    attrs = termios.tcgetattr(fd)
    attrs[4] = attrs[5] = speed  # ispeed, ospeed
    termios.tcsetattr(fd, termios.TCSANOW, attrs)

    def write(data):
        while data:
            data = data[os.write(fd, data):]

    return fd, write


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    target = sys.argv[1]
    baud = int(sys.argv[2]) if len(sys.argv) > 2 else 115200
    port_fd, port_write = open_port(target, baud)
    stdin_fd = sys.stdin.fileno()
    out = sys.stdout.buffer

    ready = False
    started = time.monotonic()
    held = b""     # GUI input held back until the board is ready
    from_board = b""
    last_probe = 0.0
    probes = 0     # our own `isready`s not yet answered; their `readyok`s are swallowed

    while True:
        fds = [port_fd, stdin_fd]
        readable, _, _ = select.select(fds, [], [], 0.5)

        if not ready and time.monotonic() - started > READY_TIMEOUT:
            log("no 'ready' line from the board; passing commands through anyway")
            ready = True
        if not ready and time.monotonic() - last_probe > 1.0:
            port_write(b"isready\n")
            probes += 1
            last_probe = time.monotonic()
        if ready and held:
            port_write(held)
            held = b""

        if stdin_fd in readable:
            data = os.read(stdin_fd, 4096)
            if not data:
                if ready:
                    port_write(b"quit\n")
                return
            if ready:
                port_write(data)
            else:
                held += data

        if port_fd in readable:
            data = os.read(port_fd, 4096)
            if not data:
                log("board connection closed")
                return
            from_board += data.replace(b"\r", b"")
            *lines, from_board = from_board.split(b"\n")
            for line in lines:
                if probes and line.strip() == b"readyok":
                    probes -= 1
                    if not ready:
                        ready = True
                        log("engine ready")
                    continue
                if not ready:
                    log(f"boot: {line.decode(errors='replace')}")
                    if READY in line:
                        ready = True
                        log("engine ready")
                    continue
                out.write(line + b"\n")
            out.flush()


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        pass
