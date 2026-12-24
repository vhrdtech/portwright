# /// script
# requires-python = ">=3.11"
# dependencies = ["pyserial"]
# ///
"""Checks of the B153A bench image that need no hand on the board. README.md has the whole run list.

uv run check.py options options.bin          the option bytes read in the ROM bootloader: go or stop
uv run check.py run --serial SERIAL          USB, network, serial port, clock, and temperature, about 40 s
uv run check.py clock --serial SERIAL -o F   clock records as CSV until --seconds are over
uv run check.py clock --serial SERIAL --release-trim -o F   the same with the release's trim of HSI16 running
uv run check.py steps --serial SERIAL        the step size of HSITRIM, about 30 s
"""

import argparse
import csv
import http.client
import json
import os
import re
import statistics
import struct
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from dataclasses import asdict, dataclass
from pathlib import Path

import serial

PRODUCT = "Portwright bench B153A"
USB_DEVICES = Path("/sys/bus/usb/devices")
HUB_ID = ("0424", "2512")
# class and subclass of the interfaces of the release's composite device, and the driver Linux binds
FUNCTIONS = {("02", "0d"): "cdc_ncm", ("02", "02"): "cdc_acm"}

OPTION_BYTES = 128
OPTR = 0x00
WRP = {"WRP1A": 0x18, "WRP1B": 0x20, "WRP2A": 0x48, "WRP2B": 0x50}
SECR = 0x70
RDP_LEVEL_0 = 0xAA
NSWAP_BANK = 1 << 20
NBOOT_SEL = 1 << 24
BOOT_LOCK = 1 << 16

RECORD_LAYOUT = 3
# the first record is there about a second after the start
FIRST_RECORD_SECONDS = 10
# until then the CRS may still be on its way to the frames, which came only with the enumeration
SETTLED_MS = 10_000
SOF, SYNC_WARN, SYNC_ERROR, TRIMMED = 1, 2, 4, 8
HSI16_LIMIT_PPM = 20_000
TRIM_STATES = ("off", "lost", "held", "locked")
# STEP_AT_PPM and the measurement part of the budget in portwright_board/src/can/trim.rs: what the trim holds against SOF
TRIMMED_LIMIT_PPM = 2_500


class Failed(Exception):
    """A check that did not get what it expects."""


def expect(is_right: bool, what: str) -> None:
    if not is_right:
        raise Failed(what)


# --- option bytes ---


def options_problems(block: bytes) -> list[str]:
    """What forbids writing page 0 with these option bytes."""
    if len(block) != OPTION_BYTES:
        return [f"{len(block)} bytes, not {OPTION_BYTES}"]

    problems = []

    def word(name: str, at: int) -> int:
        value, complement = struct.unpack_from("<II", block, at)
        if value ^ complement != 0xFFFF_FFFF:
            problems.append(f"{name} {value:#010x} does not match its complement {complement:#010x}")
        return value

    optr = word("FLASH_OPTR", OPTR)
    if optr & 0xFF != RDP_LEVEL_0:
        problems.append(f"readout protection is on (RDP {optr & 0xFF:#04x})")
    if not optr & NSWAP_BANK:
        problems.append("the flash banks are swapped (nSWAP_BANK = 0)")
    if not optr & NBOOT_SEL:
        problems.append("nBOOT_SEL = 0: BOOT0 comes from the pin, which the slide switch holds near its threshold")
    for name, at in WRP.items():
        area = word(name, at)
        start, end = area & 0x7F, area >> 16 & 0x7F
        if start <= end:
            problems.append(f"{name} protects pages {start} to {end} of its bank")
    if word("FLASH_SECR", SECR) & BOOT_LOCK:
        problems.append("BOOT_LOCK = 1: the ROM bootloader can never be entered again after this")
    return problems


def options(args: argparse.Namespace) -> int:
    block = args.file.read_bytes()
    problems = options_problems(block)
    if len(block) == OPTION_BYTES:
        print(f"FLASH_OPTR {struct.unpack_from('<I', block, OPTR)[0]:#010x}")
    for problem in problems:
        print(f"STOP  {problem}")
    if not problems:
        print("GO    no protection, banks in order, BOOT_LOCK off, boot from flash whatever BOOT0 is")
    return 1 if problems else 0


# --- the board ---


@dataclass
class Board:
    serial: str
    ww: str

    def run(self, *args: str, timeout: float = 20) -> str:
        """Runs `ww` on the board's USB."""
        return self._ww(["-s", self.serial, *args], timeout)

    def run_ws(self, address: str, *args: str, timeout: float = 20) -> str:
        """Runs `ww` over the WebSocket."""
        return self._ww(["--websocket", f"ws://{address}/ww", *args], timeout)

    def _ww(self, args: list[str], timeout: float) -> str:
        env = os.environ | {"NO_COLOR": "1"}
        try:
            done = subprocess.run(
                [self.ww, *args], check=False, capture_output=True, text=True, timeout=timeout, env=env
            )
        except subprocess.TimeoutExpired as e:
            raise Failed(f"ww {' '.join(args)}: no answer in {timeout} s") from e
        if done.returncode != 0:
            lines = (done.stderr or done.stdout).strip().splitlines() or ["no output"]
            raise Failed(f"ww {' '.join(args)}: {lines[-1]}")
        return done.stdout.strip()

    def usb(self) -> Path:
        for path in USB_DEVICES.iterdir():
            if attribute(path, "serial") == self.serial:
                return path
        raise Failed(f"no USB device with the serial number {self.serial}")


def attribute(path: Path, name: str) -> str:
    try:
        return (path / name).read_text().strip()
    except OSError:
        return ""


def byte_list(text: str) -> bytes:
    """The bytes in an answer of `ww call`, printed as one hex number or as a list."""
    if found := re.search(r"0x((?:[0-9a-fA-F]{2})+)", text):
        return bytes.fromhex(found[1])
    if found := re.search(r"\[([\d,\s]*)\]", text):
        return bytes(int(n) for n in found[1].split(",") if n.strip())
    raise Failed(f"no bytes in {text!r}")


def check_usb(board: Board) -> str:
    """The composite device and its hub, as Linux sees them."""
    path = board.usb()
    product = attribute(path, "product")
    expect(product == PRODUCT, f"the product is {product!r}, not {PRODUCT!r}")
    expect(attribute(path, "speed") == "12", f"speed {attribute(path, 'speed')} Mbit/s, not 12")
    hub = USB_DEVICES / path.name.rpartition(".")[0]
    hub_id = (attribute(hub, "idVendor"), attribute(hub, "idProduct"))
    expect(hub_id == HUB_ID, f"behind {hub_id}, not the hub {HUB_ID}")
    interfaces = list(path.glob(f"{path.name}:*"))
    expect(len(interfaces) == 6, f"{len(interfaces)} interfaces, not 6")
    for (usb_class, subclass), driver in FUNCTIONS.items():
        found = [
            i
            for i in interfaces
            if (attribute(i, "bInterfaceClass"), attribute(i, "bInterfaceSubClass")) == (usb_class, subclass)
        ]
        expect(len(found) == 1, f"no interface for {driver}")
        bound = (found[0] / "driver").resolve().name
        expect(bound == driver, f"{driver} is not bound to {found[0].name}")
    return "6 interfaces, cdc_ncm and cdc_acm bound, behind the USB2512B"


def check_api(board: Board) -> str:
    revision = board.run("call", "device.board.BOARD")
    expect('"A"' in revision, f"device.board.BOARD says {revision}")
    state = board.run("call", "hub.state")
    expect("Attached" in state, f"hub.state says {state}")
    return "revision A, hub attached"


def network(board: Board) -> str:
    """The board's address: the other one of the /30 that the computer has from its DHCP server."""
    names = [p.name for p in board.usb().glob("*:*/net/*")]
    expect(len(names) == 1, f"{len(names)} network interfaces")
    shown = subprocess.run(
        ["ip", "-j", "-4", "addr", "show", "dev", names[0]], capture_output=True, text=True, check=True
    )
    addresses = [a["local"] for link in json.loads(shown.stdout) for a in link.get("addr_info", [])]
    expect(
        bool(addresses), f"{names[0]} has no IPv4 address: is it up, and does NetworkManager or a DHCP client serve it?"
    )
    expect(
        addresses[0].startswith("10.") and addresses[0].endswith(".2"), f"{names[0]} has {addresses[0]}, not 10.x.y.2"
    )
    return addresses[0].removesuffix(".2") + ".1"


def ask(address: str, method: str, path: str, headers: dict[str, str]) -> tuple[int, str]:
    connection = http.client.HTTPConnection(address, timeout=5)
    try:
        connection.request(method, path, headers=headers)
        answer = connection.getresponse()
        return answer.status, answer.read().decode(errors="replace")
    finally:
        connection.close()


def check_http(address: str) -> str:
    status, page = ask(address, "GET", "/", {})
    expect(status == 200 and "<title>Portwright</title>" in page, f"start page: {status}")
    upgrade = {
        "Connection": "Upgrade",
        "Upgrade": "websocket",
        "Sec-WebSocket-Version": "13",
        "Sec-WebSocket-Key": "dGhlIHNhbXBsZSBub25jZQ==",
    }
    refusals = [
        (404, "GET", "/nothing", {}),
        (405, "POST", "/", {}),
        (403, "GET", "/", {"Host": "example.com"}),
        (403, "GET", "/ww", upgrade | {"Origin": "https://example.com"}),
        (426, "GET", "/ww", {}),
    ]
    for expected, method, path, headers in refusals:
        status, _ = ask(address, method, path, headers)
        expect(status == expected, f"{method} {path} {headers}: {status}, not {expected}")
    return f"start page at {address}, five requests refused as they should be"


def check_side_by_side(board: Board, address: str) -> str:
    """The USB client under full load while a WebSocket client works."""
    with ThreadPoolExecutor() as pool:
        load = pool.submit(board.run, "usb-loopback", "--duration-sec", "3", timeout=30)
        calls = 0
        while not load.done():
            state = board.run_ws(address, "call", "hub.state")
            expect("Attached" in state, f"over the WebSocket: {state}")
            calls += 1
        table = load.result()
    expect(calls > 0, "the load ended before the first WebSocket call")
    print("\n".join(f"      {line}" for line in table.splitlines()))
    return f"{calls} WebSocket sessions during the USB loopback, nothing lost"


def check_serial_port(board: Board) -> str:
    names = [p.name for p in board.usb().glob("*:*/tty/*")]
    expect(len(names) == 1, f"{len(names)} serial ports")
    data = os.urandom(16 * 1024)
    speeds = []
    for baud in (115_200, 1_000_000):
        with serial.Serial(f"/dev/{names[0]}", baud, timeout=2, write_timeout=5) as port:
            # the firmware opens the line when it sees DTR
            time.sleep(0.2)
            port.reset_input_buffer()
            started = time.monotonic()
            with ThreadPoolExecutor() as pool:
                writing = pool.submit(port.write, data)
                received = port.read(len(data))
                writing.result()
            elapsed = time.monotonic() - started
        expect(len(received) == len(data), f"{baud} baud: {len(received)} of {len(data)} bytes came back")
        expect(received == data, f"{baud} baud: the bytes came back changed")
        speeds.append(f"{len(data) / elapsed / 1000:.0f} kB/s")
    return f"/dev/{names[0]}: 16 KiB back unchanged, twice ({', '.join(speeds)})"


# --- the clock ---


@dataclass
class ClockRecord:
    number: int
    uptime_ms: int
    flags: int
    counts: int
    periods: int
    # HSI16 against the computer's frames; without them against HSI48 only
    error_ppm: float
    hsi16_to_hsi48_ppm: float
    hsi48_error_ppm: float
    # standard deviation of single readings made as the release's trim makes them
    reading_noise_ppm: int
    hsi_cal: int
    hsi_trim: int
    hsi48_cal: int
    crs_trim: int
    # how often the CRS changed it in the gate
    crs_steps: int
    temperature_c: float | None
    trim_state: str

    @classmethod
    def from_bytes(cls, r: bytes) -> "ClockRecord":
        expect(len(r) == 32, f"a clock record of {len(r)} bytes")
        layout, flags, number, counts, periods, error = struct.unpack_from("<BBHIIi", r)
        expect(
            layout == RECORD_LAYOUT, f"clock record layout {layout}, not {RECORD_LAYOUT}: is the image a current one?"
        )
        hsi_cal, hsi_trim, hsi48_cal, crs_trim, crs_steps, hsi48_error, cdeg = struct.unpack_from("<BBHBBhh", r, 16)
        to_hsi48, hsi48_error = error / 100, hsi48_error / 10
        (uptime,) = struct.unpack_from("<I", r, 28)
        return cls(
            number,
            uptime,
            flags,
            counts,
            periods,
            round(to_hsi48 + hsi48_error, 2) if flags & SOF else to_hsi48,
            to_hsi48,
            hsi48_error,
            r[27] * 4,
            hsi_cal,
            hsi_trim,
            hsi48_cal,
            crs_trim,
            crs_steps,
            None if cdeg == -0x8000 else cdeg / 100,
            TRIM_STATES[r[26]],
        )


def read_clock(board: Board) -> ClockRecord:
    """The latest record; waits for the first one after a start."""
    end = time.monotonic() + FIRST_RECORD_SECONDS
    while not any(record := byte_list(board.run("call", "debug.hub_read(0xE1, 32)"))):
        expect(time.monotonic() < end, f"no clock record in {FIRST_RECORD_SECONDS} s")
        time.sleep(0.4)
    return ClockRecord.from_bytes(record)


def clock_records(board: Board, seconds: float):
    """Every new record for `seconds`; the board makes about one a second."""
    end = time.monotonic() + seconds
    last = None
    while time.monotonic() < end:
        record = read_clock(board)
        if record.number != last:
            last = record.number
            yield record
        time.sleep(0.4)


def spread(records: list[ClockRecord]) -> str:
    errors = [r.error_ppm for r in records]
    noise = statistics.stdev(errors) if len(errors) > 1 else 0.0
    single = statistics.mean(r.reading_noise_ppm for r in records)
    return (
        f"{statistics.mean(errors):+.1f} ppm, noise {noise:.1f} ppm (standard deviation of {len(errors)} records), "
        f"{single:.0f} ppm in single readings"
    )


def check_clock(board: Board) -> str:
    while (uptime := read_clock(board).uptime_ms) < SETTLED_MS:
        time.sleep((SETTLED_MS - uptime) / 1000 + 1)
    records = list(clock_records(board, 10))
    expect(len(records) >= 5, f"{len(records)} clock records in 10 s")
    expect(all(r.flags & SOF for r in records), "a record without SOF although USB runs")
    errors = [r.uptime_ms for r in records if r.flags & SYNC_ERROR]
    expect(not errors, f"the CRS missed SOF or lost its lock in {len(errors)} records, at uptimes {errors} ms")
    worst = max(abs(r.error_ppm) for r in records)
    expect(worst < HSI16_LIMIT_PPM, f"HSI16 is off by {worst:.0f} ppm")
    return f"HSI16 {spread(records)}, HSITRIM {records[-1].hsi_trim}"


def check_temperature(board: Board) -> str:
    celsius = read_clock(board).temperature_c
    expect(celsius is not None, "no die temperature")
    expect(10 < celsius < 70, f"a die temperature of {celsius} °C")
    return f"{celsius} °C, API: {board.run('call', 'meter.temperature')}"


def steps(args: argparse.Namespace) -> int:
    """The error of HSI16 at the reset value of HSITRIM and one and two steps either way."""
    board = Board(args.serial, args.ww)
    first = read_clock(board)
    expect(first.trim_state == "off", "the release's trim runs: reset the board first")
    reset = first.hsi_trim
    try:
        for trim in range(reset - 2, reset + 3):
            board.run("call", f"debug.hub_write(0xE0, [2, {trim}])")
            records = [r for r in clock_records(board, 6) if r.hsi_trim == trim]
            # the first may have begun before the change
            print(f"HSITRIM {trim}: {spread(records[1:])}" if len(records) > 1 else f"HSITRIM {trim}: no record")
    finally:
        board.run("call", f"debug.hub_write(0xE0, [2, {reset}])")
        # taken at the end of the gate that runs
        expect(any(r.hsi_trim == reset for r in clock_records(board, 5)), f"HSITRIM did not go back to {reset}")
    return 0


def clock(args: argparse.Namespace) -> int:
    board = Board(args.serial, args.ww)
    if args.release_trim:
        board.run("call", "debug.hub_write(0xE0, [3])")
    records = []
    with args.output.open("w", newline="") if args.output else sys.stdout as out:
        rows = None
        for record in clock_records(board, args.seconds):
            records.append(record)
            row = asdict(record)
            if rows is None:
                rows = csv.DictWriter(out, row)
                rows.writeheader()
            rows.writerow(row)
            out.flush()
    return summary(records)


def summary(records: list[ClockRecord]) -> int:
    """What the run says about HSI16, on stderr: stdout may be the CSV."""
    expect(bool(records), "no clock record")
    # a gate across a step mixes two frequencies
    records = [r for r in records if not r.flags & TRIMMED]
    expect(bool(records), "HSITRIM changed in every record")
    worst = max(records, key=lambda r: abs(r.error_ppm))
    print(f"HSI16 {spread(records)}, worst {worst.error_ppm:+.1f} ppm at {worst.temperature_c} °C", file=sys.stderr)
    locked = [abs(r.error_ppm) for r in records if r.trim_state == "locked" and r.flags & SOF]
    if not locked:
        return 0
    is_held = max(locked) <= TRIMMED_LIMIT_PPM
    verdict = "ok   " if is_held else "FAIL "
    print(f"{verdict} locked: worst {max(locked):.1f} ppm, limit {TRIMMED_LIMIT_PPM} ppm", file=sys.stderr)
    return 0 if is_held else 1


# --- all of them ---


def run(args: argparse.Namespace) -> int:
    board = Board(args.serial, args.ww)
    started = time.monotonic()
    failures = 0

    def check(name: str, step) -> str | None:
        nonlocal failures
        try:
            result = step()
        except (Failed, OSError, http.client.HTTPException, subprocess.CalledProcessError) as e:
            failures += 1
            print(f"FAIL  {name}: {e}", flush=True)
            return None
        print(f"ok    {name}: {result}", flush=True)
        return result

    if check("USB device", lambda: check_usb(board)) is None:
        return 1
    check("API", lambda: check_api(board))
    check("die temperature", lambda: check_temperature(board))
    check("clock", lambda: check_clock(board))
    check("serial port", lambda: check_serial_port(board))
    if address := check("network address", lambda: network(board)):
        check("HTTP", lambda: check_http(address))
        check("USB and WebSocket", lambda: check_side_by_side(board, address))
    print(f"{failures} failed, {time.monotonic() - started:.0f} s")
    return 1 if failures else 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(required=True)

    sub = commands.add_parser("options", help="judge a dump of the option bytes")
    sub.add_argument("file", type=Path)
    sub.set_defaults(call=options)

    sub = commands.add_parser("run", help="the automatic checks")
    sub.set_defaults(call=run)
    board_arguments(sub)

    sub = commands.add_parser("clock", help="clock records as CSV")
    sub.add_argument("-o", "--output", type=Path, help="CSV file [default: stdout]")
    sub.add_argument("--seconds", type=float, default=60)
    sub.add_argument("--release-trim", action="store_true", help="start the release's trim of HSI16; a reset ends it")
    sub.set_defaults(call=clock)
    board_arguments(sub)

    sub = commands.add_parser("steps", help="measure HSITRIM two steps either way")
    sub.set_defaults(call=steps)
    board_arguments(sub)

    args = parser.parse_args()
    try:
        return args.call(args)
    except Failed as e:
        print(f"FAIL  {e}", file=sys.stderr)
        return 1


def board_arguments(parser: argparse.ArgumentParser) -> None:
    parser.add_argument("--serial", required=True, help="the board's USB serial number")
    parser.add_argument("--ww", default="ww", help="the ww binary, 0.13.0 or later")


if __name__ == "__main__":
    sys.exit(main())
