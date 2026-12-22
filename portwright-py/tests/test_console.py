"""`uart.plug.open()`, the device's console (CORE-9), against the mock's booting board."""

import pytest

import portwright
from portwright.mock import MockDevice


@pytest.fixture
def board():
    """The booting board on the plug, unpowered, with its console open."""
    mock = MockDevice(scene="booting-board")
    with mock.open() as pw:
        pw.vio.level = 3.3
        with pw.uart.plug.open() as console:
            yield pw, console


def test_expect_finds_lines_that_came_before_the_call(board):
    pw, console = board
    pw.power.on()
    assert console.expect("app: idle") == "app: idle, LED heartbeat 1 Hz"
    assert "radio: ready, channel 11" in console.log
    assert "\r" not in console.log
    assert console.log_bytes.endswith(b"app: idle, LED heartbeat 1 Hz\r\n")
    assert (console.dropped, console.lost) == (0, 0)
    # the next wait starts after the matched line: an earlier line is not found again
    with pytest.raises(portwright.Timeout, match="radio: ready"):
        console.expect("radio: ready", timeout=0.2)


def test_shell_round_trip_and_regex(board):
    pw, console = board
    pw.power.on()
    console.expect(b"app: idle")
    console.sendline("version", eol="\r")
    assert console.expect(r"firmware \d+\.\d+\.\d+", regex=True).endswith("2.4.1")
    console.send(b"help\r")
    # the echo follows the prompt on its line
    assert console.expect("> ", timeout=5.0) == "> help"
    assert console.expect("commands:") == "commands: help, version, led, selftest"


def test_fail_on_raises_with_the_pattern_and_the_line(board):
    pw, console = board
    pw.power.on()
    with pytest.raises(portwright.ExpectFailed) as e:
        console.expect("app: idle", fail_on=["panic", "image ok"])
    assert e.value.pattern == "image ok"
    assert e.value.line == "boot: image ok, jumping to app"
    assert isinstance(e.value, portwright.Error)
    # a single pattern works as well as a list
    with pytest.raises(portwright.ExpectFailed):
        console.expect("never", fail_on=b"radio: ready")


def test_a_closed_console_keeps_its_log():
    mock = MockDevice(scene="booting-board")
    with mock.open() as pw:
        pw.vio.level = 3.3
        console = pw.uart.plug.open(baud=115200, framing="8N1", log_max=64)
        pw.power.on()
        console.expect("app: idle")
        console.close()
        console.close()
        assert len(console.log_bytes) == 64
        assert console.dropped > 0
        assert console.log.endswith("app: idle, LED heartbeat 1 Hz\n")
        assert "closed" in repr(console)
        with pytest.raises(portwright.LinkError, match="closed"):
            console.expect("anything")


def test_bad_arguments(board):
    pw, console = board
    with pytest.raises(ValueError, match="parity"):
        pw.uart.plug.open(framing="8X1")
    with pytest.raises(ValueError, match="log_max"):
        pw.uart.plug.open(log_max=0)
    with pytest.raises(ValueError):
        console.expect("(", regex=True)
    with pytest.raises(ValueError, match="timeout"):
        console.expect("x", timeout=-1.0)
