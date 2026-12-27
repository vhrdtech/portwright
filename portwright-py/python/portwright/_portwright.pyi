# Types of the extension module (portwright-py/src): keep in step with the #[pymethods] there. tests/test_stubs.py
# compares the two, and tests/aio_stub.py writes aio.pyi from this file.

import builtins
from asyncio import Future
from collections.abc import Iterable
from types import TracebackType
from typing import Literal

from pandas import DataFrame

from . import aio

__version__: str

def list() -> builtins.list[DeviceInfo]: ...
def open(selector: int | str | None = None, lock_wait: float = 0.0) -> Dongle: ...
def lock(selector: int | str | None = None, wait: float = 0.0, label: str | None = None) -> Lock: ...

class Error(Exception): ...
class NoDevice(Error): ...

class DeviceError(Error):
    kind: str
    """`"unsupported"`, `"invalid_argument"`, `"in_use"`, `"busy"`, `"wrong_state"`, `"no_power"`, `"refused"`,
    `"timeout"`, `"fault"`, `"specific"` or `"other"`."""
    item: str

class Unimplemented(Error): ...
class Timeout(Error): ...
class Incompatible(Error): ...
class LinkError(Error): ...

class ExpectFailed(Error):
    pattern: str
    """The `fail_on` pattern that matched."""
    line: str
    """The line it matched."""

class Locked(Error):
    serial: str
    holder: str | None
    """Who holds the dongle (`` `command` (pid 4242, user ci, for 3m 12s) ``); `None` when only running commands do."""

class Lock:
    @property
    def serial(self) -> str: ...
    def release(self) -> None: ...
    def __enter__(self) -> Lock: ...
    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> bool: ...

class DeviceInfo:
    index: int
    serial: str
    path: str
    label: str
    api_version: str | None
    location: str

class Info:
    variant: str
    firmware: str | None
    firmware_variant: Literal["standard", "lab"] | None
    board: str | None
    uid: str | None
    label: str | None
    last_reset: str | None

class Reading:
    voltage: float
    current: float
    power: float
    t: float | None

class Totals:
    charge: float
    energy: float
    peak_current: float
    since: float
    @property
    def mean_current(self) -> float: ...
    @property
    def mean_power(self) -> float: ...
    @property
    def charge_mah(self) -> float: ...
    @property
    def energy_wh(self) -> float: ...

class VbusStatus:
    state: Literal["off", "on", "fault", "tripped", "time_up", "unknown"]
    trip_reason: (
        Literal[
            "over_voltage",
            "over_current",
            "over_power",
            "above_rating",
            "hardware_over_current",
            "vbus_changed",
            "reverse_power",
            "unknown",
        ]
        | None
    )
    peak: float | None
    @property
    def on(self) -> bool: ...
    @property
    def tripped(self) -> bool: ...

class VbusPulse:
    status: VbusStatus
    off: float
    late: float

class TargetLevel:
    state: Literal["found", "silent", "changing", "unusual", "differ", "below_vio", "unknown"]
    level: float | None
    sbu1: float
    sbu2: float
    text: str

class VbusMode:
    @staticmethod
    def off() -> VbusMode: ...
    @staticmethod
    def on(max_voltage: float = 5.5) -> VbusMode: ...
    @staticmethod
    def auto(max_current: float, max_voltage: float = 5.5, trip_delay: float = 0.0) -> VbusMode: ...
    @property
    def mode(self) -> Literal["off", "on", "auto", "unknown"]: ...
    @property
    def max_voltage(self) -> float | None: ...
    @property
    def max_current(self) -> float | None: ...
    @property
    def max_power(self) -> float | None: ...
    @property
    def trip_delay(self) -> float | None: ...

class Deadband:
    voltage: float
    current: float
    def __init__(self, voltage: float, current: float) -> None: ...

Parity = Literal["none", "odd", "even"]
Flow = Literal["none", "hardware", "software", "high_z", "test"]
ButtonAction = Literal["off", "toggle_vbus", "cycle_vbus", "toggle_data"]
Orientation = Literal["auto", "normal", "swapped"]
PinMode = Literal["input", "input-pullup", "input-pulldown", "output", "open-drain", "off"]

class UartConfig:
    baud: int
    data_bits: int
    parity: Parity
    stop_bits: int
    flow: Flow
    prevent_back_feed: bool
    io_level: float | None
    idle_chars: int
    def __init__(
        self,
        baud: int = 115200,
        data_bits: int = 8,
        parity: Parity = "none",
        stop_bits: int = 1,
        flow: Flow = "none",
        prevent_back_feed: bool = False,
        io_level: float | None = None,
        idle_chars: int = ...,
    ) -> None: ...
    def replace(
        self,
        *,
        baud: int = ...,
        data_bits: int = ...,
        parity: Parity = ...,
        stop_bits: int = ...,
        flow: Flow = ...,
        prevent_back_feed: bool = ...,
        io_level: float | None = ...,
        idle_chars: int = ...,
    ) -> UartConfig:
        """A copy with the fields named changed: `pw.settings.uart_plug = pw.settings.uart_plug.replace(baud=921600)`."""

class Power:
    def on(
        self,
        max_voltage: float = 5.5,
        trip: float | None = None,
        trip_delay: float = 0.0,
        off_after: float | None = None,
    ) -> VbusStatus: ...
    def off(self) -> VbusStatus: ...
    def cycle(self, off: float = 0.5, release_sbu: bool = False, after: float | None = None) -> VbusStatus: ...
    def pulse(self, off: float = 0.001, after: float | None = None) -> VbusPulse: ...
    @property
    def state(self) -> VbusStatus: ...
    mode: VbusMode
    off_after: float | None

class MeterWatch:
    def __iter__(self) -> MeterWatch: ...
    def __next__(self) -> Reading: ...
    def close(self) -> None: ...
    def __enter__(self) -> MeterWatch: ...
    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> bool: ...

class Measuring:
    def __enter__(self) -> Measuring: ...
    def __exit__(
        self,
        exc_type: object = None,
        exc_value: object = None,
        traceback: object = None,
    ) -> bool: ...
    @property
    def result(self) -> Totals | None: ...

class Meter:
    def measure(self, duration: float) -> Totals: ...
    def measuring(self) -> Measuring: ...
    def read(self) -> Reading: ...
    def watch(
        self,
        interval: float = 0.5,
        count: int | None = None,
        on_change: bool = False,
        samples: bool = False,
    ) -> MeterWatch: ...
    def totals(self) -> Totals: ...
    def reset_totals(self) -> None: ...
    def temperature(self) -> float: ...
    def vbus_plug(self) -> float: ...
    def record(self, seconds: float, interval: float = 0.1) -> DataFrame: ...
    window: float
    deadband: Deadband

class Usb:
    connected: bool
    def connect(self) -> bool: ...
    def disconnect(self) -> bool: ...
    def cycle(
        self,
        off: float = 0.5,
        with_power: bool = False,
        wait_for: str | None = None,
        timeout: float = 5.0,
    ) -> float | None: ...

class Header:
    relay: bool
    @property
    def vbus(self) -> VbusStatus: ...
    vbus_mode: VbusMode
    def vbus_on(self, max_voltage: float = 5.5, trip: float | None = None) -> VbusStatus: ...
    def vbus_off(self) -> VbusStatus: ...

class Vio:
    level: float
    @property
    def range(self) -> tuple[float, float]: ...
    def detect(self) -> TargetLevel: ...
    @property
    def target(self) -> TargetLevel | None: ...

class Swd:
    port: Literal["plug", "header"]
    @property
    def clock(self) -> float | None: ...
    def release(self) -> None: ...

class UartPort:
    def configure(
        self,
        baud: int = 115200,
        data_bits: int = 8,
        parity: Parity = "none",
        stop_bits: int = 1,
        flow: Flow = "none",
        prevent_back_feed: bool = False,
        io_level: float | None = None,
        idle_chars: int = ...,
    ) -> UartConfig: ...
    def apply(self, config: UartConfig) -> UartConfig: ...
    def open(self, baud: int | None = None, framing: str | None = None, log_max: int = 1048576) -> Console: ...

class Console:
    def expect(
        self,
        pattern: str | bytes,
        *,
        regex: bool = False,
        fail_on: str | bytes | Iterable[str | bytes] | None = None,
        timeout: float = 30.0,
    ) -> str: ...
    def send(self, data: str | bytes) -> None: ...
    def sendline(self, line: str | bytes, eol: str = "\n") -> None: ...
    @property
    def log(self) -> str: ...
    @property
    def log_bytes(self) -> bytes: ...
    @property
    def dropped(self) -> int: ...
    @property
    def lost(self) -> int: ...
    def close(self) -> None: ...
    def __enter__(self) -> Console: ...
    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> bool: ...

class Uarts:
    @property
    def plug(self) -> UartPort: ...
    @property
    def header(self) -> UartPort: ...

class Settings:
    plug_vbus_at_boot: VbusMode
    button_action: ButtonAction
    meter_window: float
    meter_deadband: Deadband
    uart_plug: UartConfig
    plug_vbus_cut_current: float
    vio_at_boot: float
    plug_vbus_reverse_margin: float
    def reset(self) -> None: ...

class Leds:
    def identify(self, seconds: float = 5.0) -> None: ...

class SbuState:
    function: Literal["off", "uart", "i2c", "gpio", "swd", "usb", "unknown"]
    uart_owner: Literal["wireweaver", "acm", "unknown"] | None
    level: float
    pullups: bool

class Sbu:
    @property
    def state(self) -> SbuState: ...
    pullups: bool
    def release(self) -> None: ...
    def route_usb(self, enabled: bool = True) -> None: ...

class Gpio:
    @property
    def plug(self) -> PlugPins: ...
    @property
    def header(self) -> HeaderPins: ...

class PlugPins:
    @property
    def sbu1(self) -> Pin: ...
    @property
    def sbu2(self) -> Pin: ...

class HeaderPins:
    @property
    def h0(self) -> Pin: ...
    @property
    def h1(self) -> Pin: ...
    @property
    def h2(self) -> Pin: ...
    @property
    def h3(self) -> Pin: ...

class Pin:
    @property
    def name(self) -> str: ...
    mode: str
    def set_mode(self, mode: PinMode, value: bool | None = None) -> None: ...
    pull: str
    value: bool
    def toggle(self) -> None: ...
    def events(self, edge: Literal["rising", "falling", "both"] = "both") -> PinEvents: ...

class PinEvent:
    kind: Literal["rising", "falling", "lost"]
    t: float | None
    count: int

class PinEvents:
    def __iter__(self) -> PinEvents: ...
    def __next__(self) -> PinEvent: ...
    def close(self) -> None: ...
    def __enter__(self) -> PinEvents: ...
    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> bool: ...

class I2c:
    def plug(self, pullups: bool | None = None, speed: int = 100000) -> I2cBus: ...
    def header(self, speed: int = 100000) -> I2cBus: ...

class I2cBus:
    def scan(self) -> builtins.list[int]: ...
    def read(self, address: int, length: int) -> bytes: ...
    def write(self, address: int, data: bytes) -> None: ...
    def write_read(self, address: int, data: bytes, length: int) -> bytes: ...
    def read_reg(self, address: int, reg: int) -> int: ...
    def write_reg(self, address: int, reg: int, value: int) -> None: ...

CanMode = Literal["normal", "listen-only", "internal-loopback", "external-loopback"]

class CanFrame:
    def __init__(
        self,
        id: int,
        data: bytes = b"",
        *,
        extended: bool = False,
        fd: bool = False,
        brs: bool = False,
        remote: bool = False,
        length: int = 0,
    ) -> None: ...
    @staticmethod
    def parse(text: str) -> CanFrame: ...
    @property
    def id(self) -> int: ...
    @property
    def extended(self) -> bool: ...
    @property
    def data(self) -> bytes: ...
    @property
    def length(self) -> int: ...
    @property
    def remote(self) -> bool: ...
    @property
    def fd(self) -> bool: ...
    @property
    def brs(self) -> bool: ...
    @property
    def esi(self) -> bool: ...
    @property
    def t(self) -> float | None: ...

class CanSent:
    acknowledged: int
    failed: int
    aborted: int
    rejected: int
    unknown: int
    waiting: int

class CanState:
    mode: str
    bitrate: int | None
    sample_point: float | None
    data_bitrate: int | None
    data_sample_point: float | None
    bus: str
    tx_errors: int
    rx_errors: int
    last_error: str | None
    silenced: str | None

class CanBus:
    def send(self, frame: CanFrame | str, timeout: float = 1.0) -> None: ...
    def flush(self, timeout: float = 1.0) -> CanSent: ...
    def recv(self, timeout: float | None = None) -> CanFrame | None: ...
    @property
    def lost(self) -> int: ...
    @property
    def port(self) -> CanPort: ...
    def close(self) -> None: ...
    def __iter__(self) -> CanBus: ...
    def __next__(self) -> CanFrame: ...
    def __enter__(self) -> CanBus: ...
    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> bool: ...

class CanPort:
    def open(
        self,
        bitrate: int = 500000,
        *,
        data_bitrate: int | None = None,
        sample_point: float = 80.0,
        data_sample_point: float = 80.0,
        mode: CanMode = "normal",
        one_shot: bool = False,
        recovery: float | None = 0.1,
        filters: builtins.list[str] | None = None,
    ) -> CanBus: ...
    def close(self) -> None: ...
    @property
    def state(self) -> CanState: ...
    def set_filters(self, filters: builtins.list[str]) -> None: ...
    def recover(self) -> None: ...
    def abort(self) -> int: ...

class CanPorts:
    @property
    def plug(self) -> CanPort: ...
    @property
    def header(self) -> CanPort: ...

class AdcChannel:
    index: int
    name: str
    unit: str
    bits: int
    calibrated: bool

class AdcSample:
    channel: str
    value: float
    unit: str
    raw: int
    t: float

class Adc:
    def channels(self) -> builtins.list[AdcChannel]: ...
    def read(self, channel: str | int) -> AdcSample: ...

class PdContract:
    object_position: int
    voltage: float
    operating_current: float
    max_current: float

class PdState:
    state: Literal["off", "unattached", "attached", "contract", "no-pd", "failed", "unknown"]
    cc: Literal["CC1", "CC2", "unknown"] | None
    contract: PdContract | None

class PdOffer:
    max_current: float
    sender_response: float | None

class ChargerOffer:
    position: int
    kind: Literal["fixed", "PPS", "AVS", "variable", "battery", "EPR AVS", "unused", "unknown"]
    min_voltage: float | None
    max_voltage: float | None
    max_current: float | None
    max_power: float | None

class Charger:
    type_c_current: float | None
    voltage: float
    revision: int | None
    epr_capable: bool
    end: Literal[
        "contract", "no-pd", "refused", "no-fit", "no-answer", "disconnected", "over-voltage", "unknown"
    ]
    offers: builtins.list[ChargerOffer]

class Cc:
    line: Literal["CC1", "CC2", "unknown"]
    pull: Literal["open", "Rd", "Ra", "Rp", "unknown"]

class Pd:
    def source_on(self, max_current: float = 0.5, sender_response: float | None = None) -> PdState: ...
    def source_off(self) -> None: ...
    def caps(self, wait: float = 10.0) -> Charger: ...
    @property
    def source(self) -> PdOffer | None: ...
    @property
    def state(self) -> PdState: ...
    @property
    def cc(self) -> Cc: ...

class Button:
    pressed: bool
    presses: int
    last_held: float

class InputEvent:
    kind: Literal["pressed", "released", "switched", "acted", "lost", "unknown"]
    t: float | None
    held: float | None
    to: Literal["A", "B"] | None
    action: ButtonAction | None
    refusal: str | None
    count: int

class InputEvents:
    def __iter__(self) -> InputEvents: ...
    def __next__(self) -> InputEvent: ...
    def close(self) -> None: ...
    def __enter__(self) -> InputEvents: ...
    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> bool: ...

class Inputs:
    @property
    def button(self) -> Button: ...
    @property
    def switch(self) -> Literal["A", "B"]: ...
    def events(self) -> InputEvents: ...

class Dongle:
    @property
    def entry(self) -> DeviceInfo: ...
    @property
    def serial(self) -> str: ...
    def info(self) -> Info: ...
    @property
    def firmware_version(self) -> str | None: ...
    label: str
    orientation: Orientation
    @property
    def power(self) -> Power: ...
    @property
    def meter(self) -> Meter: ...
    @property
    def usb(self) -> Usb: ...
    @property
    def header(self) -> Header: ...
    @property
    def vio(self) -> Vio: ...
    @property
    def swd(self) -> Swd: ...
    @property
    def uart(self) -> Uarts: ...
    @property
    def sbu(self) -> Sbu: ...
    @property
    def gpio(self) -> Gpio: ...
    @property
    def i2c(self) -> I2c: ...
    @property
    def can(self) -> CanPorts: ...
    @property
    def adc(self) -> Adc: ...
    @property
    def pd(self) -> Pd: ...
    @property
    def inputs(self) -> Inputs: ...
    @property
    def settings(self) -> Settings: ...
    @property
    def leds(self) -> Leds: ...
    def close(self) -> None: ...
    def __enter__(self) -> Dongle: ...
    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> None: ...

class MockDevice:
    def __init__(
        self,
        path: str | None = None,
        scene: Literal["phone", "booting-board", "i2c-sensor", "sensor-node", "charger"] | None = None,
        variant: Literal["standard", "lab"] = "standard",
        uptime: float = 0.0,
    ) -> None: ...
    @staticmethod
    def scenes() -> list[str]: ...
    @property
    def scene(self) -> str | None: ...
    def advance(self, seconds: float) -> None: ...
    def open(self, lock_wait: float | None = None) -> Dongle: ...
    def open_async(self, lock_wait: float | None = None) -> Future[aio.Dongle]: ...
    def lock(self, wait: float = 0.0, label: str | None = None) -> Lock: ...
    def set_reading(self, voltage: float, current: float) -> None: ...
    def set_totals(self, charge: float, energy: float, peak_current: float, since: float) -> None: ...
    def set_settings_fault(self, code: int | None = None) -> None: ...
    def click_button(self, held: float = 0.1) -> None: ...
    def press_button(self) -> None: ...
    def release_button(self) -> None: ...
    def move_switch(self, to: Literal["A", "B"]) -> None: ...
    def set_can_node(self, port: Literal["plug", "header"], connected: bool = True, answers: bool = True) -> None: ...
    def can_node_sends(self, port: Literal["plug", "header"], frame: str) -> None: ...
    def drive_pin(self, pin: Literal["sbu1", "sbu2", "h0", "h1", "h2", "h3"], high: bool) -> None: ...
    def set_target_level(self, sbu1: float, sbu2: float) -> None: ...
    @property
    def plug_vbus_mode(self) -> VbusMode: ...
    @property
    def vbus_cycles(self) -> int: ...
    @property
    def vbus_pulses(self) -> int: ...
    @property
    def data_connected(self) -> bool: ...
    @property
    def relay(self) -> bool: ...
    @property
    def identified(self) -> int: ...
