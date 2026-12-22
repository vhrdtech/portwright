"""The fixtures, options and report hooks of pytest-portwright."""

from __future__ import annotations

import contextlib
import time
from dataclasses import dataclass

import pytest

import portwright

OFF_S_DEFAULT = "0.5"
"""How long the device stays unpowered before each test, so its capacitors discharge."""
TRIP_A_DEFAULT = "1.0"
"""The power guard's current limit for each test."""
LOCK_WAIT_S_DEFAULT = "0"
"""How long to wait for a dongle that another job holds."""
CONSOLE_LOG_BYTES_MAX_DEFAULT = str(1 << 20)
"""How much of the console's output a test keeps."""
ORIENTATION_DEFAULT = "auto"
"""The cable orientation of the plug SBU lines while the tests run."""
ORIENTATIONS = ("auto", "normal", "swapped")

SETTINGS = pytest.StashKey["Settings"]()
"""Where the config keeps the plugin's settings."""
STASH = pytest.StashKey["Dut"]()
"""Where a test that uses `dut` keeps it, for the report hooks."""
POWER_SECTION = "portwright power"
"""The report section of a failed test whose power the guard cut."""
CONSOLE_SECTION = "portwright console"
"""The report section with the console's output of a failed test."""


def pytest_addoption(parser):
    group = parser.getgroup("portwright", "hardware tests with a Portwright dongle")
    group.addoption(
        "--portwright",
        metavar="DEVICE",
        help="the dongle to use: serial number, index, USB path or label (ini: portwright). Default: the only one.",
    )
    group.addoption(
        "--portwright-uart",
        metavar="LINE",
        help="open the plug UART as dut.console: baud rate and framing, such as '115200' or '115200 8N1' "
        "(ini: portwright_uart). Default: no console.",
    )
    group.addoption(
        "--portwright-vio",
        metavar="VOLTS",
        help="VIO for the session, the level of the plug SBU lines that the console needs: the device's I/O voltage, "
        "such as 3.3 (ini: portwright_vio). Default: left as it is, and it is off after the dongle starts "
        "unless its setting vio_at_boot gives a level",
    )
    group.addoption(
        "--portwright-orientation",
        choices=ORIENTATIONS,
        help="the cable orientation of the plug SBU lines, which the console's TX and RX follow (ini: "
        "portwright_orientation). Default: auto, which needs the device to drive its TX before the console opens",
    )
    group.addoption(
        "--portwright-mock",
        metavar="SCENE",
        help="run against a simulated dongle with this scene (portwright.mock.MockDevice.scenes()) instead of "
        "hardware; time.sleep then moves the scene on instead of waiting",
    )
    parser.addini("portwright", "the dongle to use, like --portwright")
    parser.addini("portwright_uart", "the plug console's line, like --portwright-uart")
    parser.addini("portwright_vio", "VIO in V for the session, like --portwright-vio")
    parser.addini(
        "portwright_orientation",
        "the plug SBU lines' orientation, like --portwright-orientation",
        default=ORIENTATION_DEFAULT,
    )
    parser.addini("portwright_off_s", "seconds the device stays unpowered before each test", default=OFF_S_DEFAULT)
    parser.addini(
        "portwright_trip_a", "the power guard's current limit in A for each test, or 'none'", default=TRIP_A_DEFAULT
    )
    parser.addini(
        "portwright_lock_wait_s", "seconds to wait for a dongle that another job holds", default=LOCK_WAIT_S_DEFAULT
    )
    parser.addini(
        "portwright_console_log_max",
        "bytes of console output a test keeps; older bytes go",
        default=CONSOLE_LOG_BYTES_MAX_DEFAULT,
    )


def pytest_configure(config):
    config.stash[SETTINGS] = Settings.of(config)
    config.addinivalue_line(
        "markers",
        "portwright(trip=None, off=None): this test's power guard limit in A (None: no guard) and off time in s",
    )


@dataclass(frozen=True)
class Settings:
    """What the plugin was told, from the command line and the ini file."""

    device: str | None
    """The dongle's selector; None takes the only one."""
    mock_scene: str | None
    """The simulated dongle's scene, in place of hardware; None uses hardware."""
    baud: int | None
    """The plug console's baud rate; None leaves the console off."""
    framing: str | None
    """The plug console's framing, such as `8N1`; None keeps the dongle's saved setting."""
    vio: float | None
    """VIO for the session, in V; None leaves it as it is."""
    orientation: str
    """The plug SBU lines' orientation for the session: `auto`, `normal` or `swapped`."""
    off_s: float
    trip_a: float | None
    lock_wait_s: float
    console_log_max: int

    @classmethod
    def of(cls, config: pytest.Config) -> Settings:
        device = config.getoption("--portwright") or config.getini("portwright") or None
        line = config.getoption("--portwright-uart") or config.getini("portwright_uart") or ""
        baud, framing = _line(line)
        mock_scene = config.getoption("--portwright-mock")
        if mock_scene is not None:
            _check_scene(mock_scene, device)
        orientation = config.getoption("--portwright-orientation") or config.getini("portwright_orientation")
        if orientation not in ORIENTATIONS:
            raise pytest.UsageError(f"portwright_orientation = {orientation!r}: one of {', '.join(ORIENTATIONS)}")
        return cls(
            device=device,
            mock_scene=mock_scene,
            baud=baud,
            framing=framing,
            vio=_vio(config.getoption("--portwright-vio") or config.getini("portwright_vio")),
            orientation=orientation,
            off_s=_number(config, "portwright_off_s"),
            trip_a=_trip(config.getini("portwright_trip_a")),
            lock_wait_s=_number(config, "portwright_lock_wait_s"),
            console_log_max=int(_number(config, "portwright_console_log_max")),
        )


def _line(line: str) -> tuple[int | None, str | None]:
    words = line.split()
    if not words:
        return None, None
    if len(words) > 2 or not words[0].isdigit():
        raise pytest.UsageError(f"--portwright-uart {line!r}: give a baud rate and a framing, such as '115200 8N1'")
    return int(words[0]), words[1] if len(words) == 2 else None


def _check_scene(scene: str, device: str | None):
    from portwright.mock import MockDevice

    if device is not None:
        raise pytest.UsageError("--portwright-mock replaces the dongle: leave out --portwright")
    if scene not in MockDevice.scenes():
        raise pytest.UsageError(f"--portwright-mock {scene!r}: no such scene; scenes: {', '.join(MockDevice.scenes())}")


def _number(config: pytest.Config, name: str) -> float:
    value = config.getini(name)
    try:
        number = float(value)
    except ValueError as e:
        raise pytest.UsageError(f"{name} = {value!r}: not a number") from e
    if number < 0:
        raise pytest.UsageError(f"{name} = {value!r}: must not be negative")
    return number


def _vio(value: str | None) -> float | None:
    if not value:
        return None
    try:
        return float(value)
    except ValueError as e:
        raise pytest.UsageError(f"portwright_vio = {value!r}: a level in V, such as 3.3") from e


def _trip(value: str) -> float | None:
    if value.strip().lower() == "none":
        return None
    try:
        return float(value)
    except ValueError as e:
        raise pytest.UsageError(f"portwright_trip_a = {value!r}: a current in A, or 'none'") from e


class Device:
    """The dongle `--portwright` names. A conftest.py can put a `portwright.mock.MockDevice` in its place by
    overriding the `portwright_device` fixture."""

    def __init__(self, selector: str | None):
        self.selector = selector

    def lock(self, wait: float = 0.0, label: str | None = None) -> portwright.Lock:
        return portwright.lock(self.selector, wait=wait, label=label)

    def open(self) -> portwright.Dongle:
        return portwright.open(self.selector)


class Dut:
    """The device under test on the plug, powered for one test: its power, meter, USB data, header and console."""

    def __init__(self, dongle: portwright.Dongle, console: portwright.Console | None):
        self.dongle = dongle
        """The dongle, for what this class leaves out."""
        self.power = dongle.power
        self.meter = dongle.meter
        self.usb = dongle.usb
        self.header = dongle.header
        self._console = console
        self._trip_reason: str | None = None

    @property
    def console(self) -> portwright.Console:
        """The plug UART, open since before power-on, so the boot log is in it."""
        if self._console is None:
            raise RuntimeError("the console is off: run pytest with --portwright-uart BAUD, such as 115200")
        return self._console

    def _console_log(self) -> str | None:
        return None if self._console is None else self._console.log


@pytest.fixture(scope="session")
def portwright_settings(pytestconfig) -> Settings:
    """What the plugin was told: the dongle, the console's line, off time, trip limit."""
    return pytestconfig.stash[SETTINGS]


@pytest.fixture(scope="session")
def portwright_device(portwright_settings):
    """What `portwright_dongle` locks and opens: the dongle `--portwright` names, or with `--portwright-mock` a
    `portwright.mock.MockDevice`, whose scene `time.sleep` moves on for the session."""
    if portwright_settings.mock_scene is None:
        yield Device(portwright_settings.device)
        return
    from portwright.mock import MockDevice

    mock = MockDevice(scene=portwright_settings.mock_scene)
    with pytest.MonkeyPatch.context() as patch:
        patch.setattr(time, "sleep", mock.advance)
        yield mock


@pytest.fixture(scope="session")
def portwright_dongle(portwright_device, portwright_settings):
    """The dongle, locked for the whole session so that no other job switches it, and open, with VIO and the
    plug SBU lines' orientation set for the session and put back after it."""
    with portwright_device.lock(wait=portwright_settings.lock_wait_s), portwright_device.open() as dongle:
        orientation = dongle.orientation
        dongle.orientation = portwright_settings.orientation
        try:
            with _vio_set(dongle, portwright_settings.vio):
                yield dongle
        finally:
            dongle.orientation = orientation


@contextlib.contextmanager
def _vio_set(dongle: portwright.Dongle, volts: float | None):
    """VIO at `volts` and back to its old level at the end; None leaves it alone."""
    if volts is None:
        yield
        return
    before = dongle.vio.level
    dongle.vio.level = volts
    try:
        yield
    finally:
        dongle.vio.level = before


@pytest.fixture
def dut(portwright_dongle, portwright_settings, request):
    """The device on the plug, freshly powered: off for `off` s, meter totals reset, console opened, power on with
    the guard at `trip` A. After the test the power goes off."""
    off_s, trip_a = _marked(request.node, portwright_settings)
    dongle = portwright_dongle
    dongle.power.off()
    time.sleep(off_s)
    dongle.meter.reset_totals()
    console = None
    if portwright_settings.baud is not None:
        console = dongle.uart.plug.open(
            baud=portwright_settings.baud,
            framing=portwright_settings.framing,
            log_max=portwright_settings.console_log_max,
        )
    try:
        dongle.power.on(trip=trip_a)
        device = Dut(dongle, console)
        request.node.stash[STASH] = device
        yield device
    finally:
        dongle.power.off()
        if console is not None:
            console.close()


def _marked(item: pytest.Item, settings: Settings) -> tuple[float, float | None]:
    marker = item.get_closest_marker("portwright")
    if marker is None:
        return settings.off_s, settings.trip_a
    unknown = set(marker.kwargs) - {"trip", "off"}
    if marker.args or unknown:
        raise pytest.UsageError(f"{item.nodeid}: @pytest.mark.portwright takes only trip= and off=")
    return marker.kwargs.get("off", settings.off_s), marker.kwargs.get("trip", settings.trip_a)


@pytest.hookimpl(wrapper=True)
def pytest_runtest_call(item):
    """Records the device's energy and peak current, and fails a passing test whose power the guard cut."""
    device = item.stash.get(STASH, None)
    if device is None:
        return (yield)
    try:
        result = yield
    except BaseException:
        _record(item, device)
        raise
    _record(item, device)
    if device._trip_reason is not None:
        pytest.fail(f"Portwright cut the power: {device._trip_reason}", pytrace=False)
    return result


def _record(item: pytest.Item, device: Dut):
    totals = device.meter.totals()
    item.user_properties.append(("energy_mwh", round(totals.energy_wh * 1000, 3)))
    item.user_properties.append(("peak_ma", round(totals.peak_current * 1000)))
    state = device.power.state
    if state.tripped:
        device._trip_reason = state.trip_reason or "unknown"


@pytest.hookimpl(wrapper=True)
def pytest_runtest_makereport(item, call):
    report = yield
    device = item.stash.get(STASH, None)
    if device is not None and report.when == "call" and report.failed:
        if device._trip_reason is not None:
            report.sections.append((POWER_SECTION, f"Portwright cut the power: {device._trip_reason}"))
        log = device._console_log()
        if log:
            report.sections.append((CONSOLE_SECTION, log))
    return report


def pytest_report_teststatus(report, config):
    """In verbose runs, a passed test's line ends with its energy and peak current: `PASSED [1.2 mWh, peak 412 mA]`.
    A failed one keeps its plain line, which the short summary repeats."""
    if report.when != "call" or config.option.verbose <= 0 or hasattr(report, "wasxfail"):
        return None
    properties = dict(report.user_properties)
    if "energy_mwh" not in properties or "peak_ma" not in properties:
        return None
    if not report.passed:
        return None
    totals = f"[{properties['energy_mwh']:g} mWh, peak {properties['peak_ma']} mA]"
    return "passed", ".", (f"PASSED {totals}", {"green": True})
