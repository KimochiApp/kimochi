#!/usr/bin/env python3
"""A virtual Steam Controller (2026) over Bluetooth, for testing without one.

    sudo python3 scripts/steam-deck/virtual-steam-controller.py [seconds]

Creates the HID device through /dev/uhid and presses A, L4, R4, L5 and R5 in turn, 200 ms each,
until the time (20 s) is up. Linux 7.3 and later bind hid-steam to it, as to a real one.
Test machines only: Steam takes it for a controller too.
"""
import os
import select
import struct
import sys
import time

CREATE2, DESTROY, INPUT2, GET_REPORT, GET_REPLY, SET_REPORT, SET_REPLY = 11, 1, 12, 9, 10, 13, 14
BUS_BLUETOOTH, VALVE, STEAM_CONTROLLER_BLE = 5, 0x28DE, 0x1303
STATE_BLE = 0x45
PRESSES = [("A", 0x1), ("L4", 0x20000), ("R4", 0x80), ("L5", 0x40000), ("R5", 0x100)]


def report(kind, number, size):
    """A vendor report of `size` bytes after its number: kind 0x81 input, 0x91 output, 0xb1 feature."""
    return bytes([0x85, number, 0x09, number, 0x95, size, kind, 0x02])


DESCRIPTOR = (
    bytes([0x06, 0x00, 0xFF, 0x09, 0x01, 0xA1, 0x01, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x75, 0x08])
    + report(0xB1, 1, 63)
    + report(0x81, STATE_BLE, 45)
    + report(0x81, 0x43, 14)
    + report(0x91, 0x80, 9)
    + bytes([0xC0])
)


def state(sequence, buttons):
    return struct.pack("<BBI", STATE_BLE, sequence & 0xFF, buttons).ljust(46, b"\0")


def main():
    seconds = float(sys.argv[1]) if len(sys.argv) > 1 else 20
    device = os.open("/dev/uhid", os.O_RDWR | os.O_NONBLOCK)

    def send(kind, payload):
        os.write(device, struct.pack("<I", kind) + payload)

    send(
        CREATE2,
        struct.pack(
            "<128s64s64sHHIIII4096s",
            b"Virtual Steam Controller",
            b"00:00:00:00:00:00",
            b"kimochi-test",
            len(DESCRIPTOR),
            BUS_BLUETOOTH,
            VALVE,
            STEAM_CONTROLLER_BLE,
            0,
            0,
            DESCRIPTOR,
        ),
    )
    start, sequence, shown = time.monotonic(), 0, None
    try:
        while (elapsed := time.monotonic() - start) < seconds:
            # Every feature request is refused: the driver goes on without the answers.
            while select.select([device], [], [], 0.004)[0]:
                event = os.read(device, 4380)
                kind, request = struct.unpack_from("<II", event)
                if kind == GET_REPORT:
                    send(GET_REPLY, struct.pack("<IHH", request, 5, 0))
                elif kind == SET_REPORT:
                    send(SET_REPLY, struct.pack("<IH", request, 0))
            name, mask = PRESSES[int(elapsed / 0.4) % len(PRESSES)]
            down = elapsed % 0.4 < 0.2
            if down and name != shown:
                shown = name
                print(name, flush=True)
            data = state(sequence, mask if down else 0)
            send(INPUT2, struct.pack("<H", len(data)) + data)
            sequence += 1
    finally:
        send(DESTROY, b"")
        os.close(device)


if __name__ == "__main__":
    main()
