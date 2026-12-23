"""The CAN ports: `pw.can` and the python-can interface, against the mock and the second node on its bus."""

import asyncio
import threading

import can
import pytest

import portwright
from portwright import CanFrame
from portwright.mock import MockDevice


@pytest.fixture
def mock():
    return MockDevice(variant="lab")


@pytest.fixture
def pw(mock):
    """A dongle whose target has power, so the plug may drive it."""
    with mock.open() as pw:
        pw.vio.level = 3.3
        pw.power.on()
        yield pw


@pytest.fixture
def bus(pw):
    with can.Bus(interface="portwright", channel="plug", bitrate=500_000, dongle=pw) as bus:
        yield bus


def message(arbitration_id=0x123, data=(1, 2), **more):
    return can.Message(arbitration_id=arbitration_id, data=data, is_extended_id=False, **more)


def test_frame_text():
    frame = CanFrame(0x123, b"\xde\xad")
    assert str(frame) == "123#DEAD"
    assert repr(frame) == 'CanFrame.parse("123#DEAD")'
    assert frame == CanFrame.parse("123#DEAD")
    assert len({frame, CanFrame.parse("123#DEAD")}) == 1
    fd = CanFrame(0x18FF0001, bytes(12), extended=True, fd=True, brs=True)
    assert str(fd) == "18FF0001##1" + "00" * 12
    assert (fd.fd, fd.brs, fd.esi, fd.extended, fd.t) == (True, True, False, True, None)
    remote = CanFrame(0x7FF, remote=True, length=4)
    assert (str(remote), remote.length, remote.data) == ("7FF#R4", 4, b"")


@pytest.mark.parametrize(
    "bad",
    [
        lambda: CanFrame(0x800),
        lambda: CanFrame(0x2000_0000, extended=True),
        lambda: CanFrame(1, bytes(9)),
        lambda: CanFrame(1, bytes(65), fd=True),
        lambda: CanFrame(1, b"1", remote=True),
        lambda: CanFrame.parse("12#00"),
    ],
)
def test_no_frame(bad):
    with pytest.raises(ValueError):
        bad()


@pytest.mark.parametrize("side", ["plug", "header"])
def test_frames_go_both_ways(pw, side):
    port = getattr(pw.can, side)
    assert (port.state.mode, port.state.bitrate) == ("closed", None)
    with port.open(500_000, data_bitrate=2_000_000) as bus:
        bus.send("123##1AABB")
        sent = bus.flush()
        assert (sent.acknowledged, sent.waiting) == (1, 0)
        # the node answers on the next ID
        answer = bus.recv(timeout=1)
        assert str(answer) == "124##1AABB"
        assert answer.t is not None
        assert bus.recv(timeout=0.01) is None
        assert bus.lost == 0
        state = port.state
        assert (state.mode, state.bus, state.silenced) == ("normal", "active", None)
        assert (state.bitrate, state.sample_point) == (500_000, 80.0)
        assert (state.data_bitrate, state.data_sample_point) == (2_000_000, 80.0)
    with pytest.raises(portwright.LinkError):
        bus.recv(timeout=0)
    port.close()
    assert port.state.mode == "closed"


def test_iterating(pw, mock):
    mock.set_can_node("plug", answers=False)
    with pw.can.plug.open() as bus:
        mock.can_node_sends("plug", "001#01")
        mock.can_node_sends("plug", "002#02")
        assert [str(frame) for _, frame in zip(range(2), bus)] == ["001#01", "002#02"]


def test_nobody_acknowledges(pw, mock):
    mock.set_can_node("plug", connected=False)
    with pw.can.plug.open() as bus:
        bus.send(CanFrame(1))
        assert bus.flush(timeout=0.05).waiting == 1
        assert pw.can.plug.abort() == 1
        assert bus.flush(timeout=1).aborted == 1


def test_refusals(pw):
    with pytest.raises(portwright.DeviceError):
        pw.can.plug.open(125_000, data_bitrate=5_000_000)
    with pytest.raises(ValueError, match="mode"):
        pw.can.plug.open(mode="loud")
    with pw.can.plug.open(mode="listen-only") as bus, pytest.raises(ValueError, match="listen-only"):
        bus.send("123#")


def test_filters(pw, mock):
    with pw.can.plug.open(filters=["100-1FF"]) as bus:
        for frame in ["099#", "123#", "200#"]:
            mock.can_node_sends("plug", frame)
        assert bus.recv(timeout=1).id == 0x123
        assert bus.recv(timeout=0.01) is None


def test_asyncio():
    async def main():
        mock = MockDevice(variant="lab")
        async with await mock.open_async() as pw:
            await pw.vio.set_level(3.3)
            await pw.power.on()
            with await pw.can.plug.open() as bus:
                await bus.send("123#01")
                assert (await bus.flush()).acknowledged == 1
                async for frame in bus:
                    assert str(frame) == "124#01"
                    break
                with pytest.raises(asyncio.TimeoutError):
                    await asyncio.wait_for(bus.recv(), timeout=0.05)
                # the cancelled wait let go of the bus
                assert await bus.recv(timeout=0.01) is None

    asyncio.run(main())


def test_python_can_both_ways(bus):
    assert bus.state is can.BusState.ACTIVE
    bus.send(message(), timeout=1)
    answer = bus.recv(timeout=1)
    assert (answer.arbitration_id, bytes(answer.data)) == (0x124, b"\x01\x02")
    assert not answer.is_extended_id
    assert answer.timestamp > 1e9
    assert bus.recv(timeout=0.01) is None


def test_python_can_receives_while_it_sends(bus):
    answers = []
    reader = threading.Thread(target=lambda: answers.append(bus.recv(timeout=5)))
    reader.start()
    bus.send(message())
    reader.join()
    assert answers[0].arbitration_id == 0x124


def test_python_can_fd(pw):
    with can.Bus(interface="portwright", channel="header", fd=True, data_bitrate=2_000_000, dongle=pw) as bus:
        assert bus.protocol is can.CanProtocol.CAN_FD
        bus.send(message(data=bytes(64), is_fd=True, bitrate_switch=True), timeout=1)
        answer = bus.recv(timeout=1)
        assert (answer.is_fd, answer.bitrate_switch, answer.dlc) == (True, True, 64)
    assert pw.can.header.state.mode == "closed"


def test_python_can_without_an_acknowledge(bus, mock):
    mock.set_can_node("plug", connected=False)
    with pytest.raises(can.CanTimeoutError):
        bus.send(message(), timeout=0.05)
    mock.set_can_node("plug")
    # the message of before was dropped
    assert bus.recv(timeout=0.01) is None
    bus.send(message(0x200), timeout=1)
    assert bus.recv(timeout=1).arbitration_id == 0x201


def test_python_can_one_shot(pw, mock):
    mock.set_can_node("plug", connected=False)
    with (
        can.Bus(interface="portwright", channel="plug", one_shot=True, dongle=pw) as bus,
        pytest.raises(can.CanOperationError, match="not acknowledged"),
    ):
        bus.send(message(), timeout=1)


@pytest.mark.parametrize("many", [False, True])
def test_python_can_filters(bus, mock, many):
    rules = [{"can_id": 0x100, "can_mask": 0x7F0, "extended": False}]
    if many:
        # more than the port has: python-can filters itself
        rules += [{"can_id": 0x600 + i, "can_mask": 0x7FF} for i in range(100)]
    bus.set_filters(rules)
    for frame in ["0FF#", "105#", "110#", "00000105#"]:
        mock.can_node_sends("plug", frame)
    assert bus.recv(timeout=1).arbitration_id == 0x105
    assert bus.recv(timeout=0.01) is None


def test_python_can_refusals(pw):
    with pytest.raises(ValueError, match="channel"):
        can.Bus(interface="portwright", channel="sbu", dongle=pw)
    with pytest.raises(can.CanInitializationError):
        can.Bus(interface="portwright", channel="plug", fd=True, bitrate=125_000, data_bitrate=5_000_000, dongle=pw)
    with can.Bus(interface="portwright", channel="plug", listen_only=True, dongle=pw) as bus:
        assert pw.can.plug.state.mode == "listen-only"
        with pytest.raises(can.CanOperationError, match="listen-only"):
            bus.send(message())


def test_the_standard_firmware_names_the_switch():
    with MockDevice().open() as pw:
        with pytest.raises(portwright.Unimplemented, match="pw fw update --variant lab"):
            pw.can.plug.state
