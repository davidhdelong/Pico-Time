#!/usr/bin/env python3
"""Expose the P4 maintenance bridge as a Linux pseudo-terminal."""

import argparse
import os
import pty
import select
import termios
import time
import tty

import serial


def exchange(port, command):
    port.write(command + b"\n")
    deadline = time.monotonic() + 2
    while time.monotonic() < deadline:
        line = port.readline().rstrip(b"\r\n")
        if line == b"GNSS-BRIDGE OK":
            return b""
        if line.startswith(b"GNSS-BRIDGE RX "):
            return bytes.fromhex(line[len(b"GNSS-BRIDGE RX "):].decode("ascii"))
        if line == b"GNSS-BRIDGE ERROR":
            raise RuntimeError(f"P4 rejected {command.split()[0].decode()}")
    raise TimeoutError("No reply from the P4 maintenance bridge")


def relay(port, master, slave):
    rates = {getattr(termios, f"B{rate}"): rate
             for rate in (9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600)}
    baud = None
    while True:
        readable, _, _ = select.select([master], [], [], 0.01)
        attributes = termios.tcgetattr(slave)
        if attributes[4] != attributes[5] or attributes[5] not in rates:
            raise RuntimeError("Updater requested an unsupported UART speed")
        requested = rates[attributes[5]]
        if requested != baud:
            exchange(port, f"baud {requested}".encode("ascii"))
            baud = requested
        if readable:
            data = os.read(master, 48)
            if data:
                exchange(port, b"tx " + data.hex().encode("ascii"))
        received = exchange(port, b"rx")
        if received:
            os.write(master, received)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("console", help="P4 USB console, e.g. /dev/ttyACM0")
    args = parser.parse_args()
    master, slave = pty.openpty()
    try:
        tty.setraw(slave)
        settings = termios.tcgetattr(slave)
        settings[4] = settings[5] = termios.B38400
        termios.tcsetattr(slave, termios.TCSANOW, settings)
        with serial.Serial(args.console, 115200, timeout=0.2, write_timeout=1,
                           exclusive=True) as port:
            exchange(port, b"\ngnss-bridge")
            print(os.ttyname(slave), flush=True)
            try:
                relay(port, master, slave)
            except KeyboardInterrupt:
                exchange(port, b"quit")
    finally:
        os.close(master)
        os.close(slave)


if __name__ == "__main__":
    main()
