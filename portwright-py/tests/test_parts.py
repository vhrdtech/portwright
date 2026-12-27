"""The pins, buses, analog channels, PD source and inputs of the dongle, against the mock."""

import sys

import pytest

import portwright
from portwright.mock import MockDevice


@pytest.fixture
def mock():
    return MockDevice()


@pytest.fixture
def pw(mock):
    with mock.open() as pw:
        yield pw


@pytest.fixture
def sensor():
    """A dongle with the sensor board on its plug, VIO on."""
    with MockDevice(scene="i2c-sensor").open() as pw:
        pw.vio.level = 3.3
        yield pw


def test_sbu(pw):
    assert pw.sbu.state.function == "off"
    assert pw.sbu.state.level == 0
    pw.vio.level = 3.3
    pw.sbu.pullups = True
    assert pw.sbu.pullups
    state = pw.sbu.state
    assert state.level == pytest.approx(3.3)
    assert state.pullups
    pw.sbu.release()
    assert not pw.sbu.pullups
    pw.uart.plug.configure()
    assert pw.sbu.state.function == "uart"
    assert pw.sbu.state.uart_owner == "wireweaver"
    pw.sbu.release()
    assert pw.sbu.state.function == "off"
    assert pw.sbu.state.uart_owner is None


def test_sbu_route_usb(pw):
    pw.sbu.route_usb()
    assert pw.sbu.state.function == "usb"
    pw.sbu.route_usb(False)
    assert pw.sbu.state.function == "off"


def test_gpio_header(pw):
    pw.vio.level = 3.3
    pin = pw.gpio.header.h3
    assert pin.name == "h3"
    assert repr(pin) == 'Pin("h3")'
    assert pin.mode == "off"
    with pytest.raises(portwright.Error, match="h3 is off, not an output"):
        pin.toggle()
    pin.value = True
    assert pin.mode == "output"
    assert pin.value is True
    pin.toggle()
    assert pin.value is False
    pin.mode = "input-pullup"
    assert (pin.mode, pin.pull) == ("input", "up")
    pin.pull = "none"
    assert pin.pull == "none"
    pin.set_mode("output", value=True)
    assert pin.value is True
    pin.mode = "off"
    assert pin.mode == "off"


def test_gpio_open_drain_stays_open_drain(pw):
    pin = pw.gpio.header.h0
    pin.mode = "open-drain"
    pin.value = False
    assert pin.mode == "open-drain"
    assert pin.value is False


def test_gpio_plug(pw):
    plug = pw.gpio.plug
    with pytest.raises(portwright.DeviceError) as e:
        plug.sbu1.value = True
    assert e.value.kind == "no_power"
    pw.vio.level = 3.3
    plug.sbu1.value = True
    assert pw.sbu.state.function == "gpio"
    # the level shifter drives both lines or neither
    with pytest.raises(portwright.DeviceError) as e:
        plug.sbu2.mode = "open-drain"
    assert e.value.kind == "refused"
    pw.sbu.release()
    assert plug.sbu1.mode == "off"


def test_pin_events(pw, mock):
    pin = pw.gpio.header.h0
    with pytest.raises(portwright.DeviceError) as e:
        pin.events()
    assert e.value.kind == "wrong_state"
    pin.mode = "input"
    with pin.events() as events:
        mock.drive_pin("h0", True)
        mock.drive_pin("h0", False)
        rising, falling = next(events), next(events)
        assert (rising.kind, falling.kind) == ("rising", "falling")
        assert falling.t >= rising.t
        for _ in range(50):
            mock.drive_pin("h0", True)
            mock.drive_pin("h0", False)
        assert {event.kind for event in (next(events) for _ in range(32))} == {"rising", "falling"}
    with pytest.raises(StopIteration):
        next(events)
    with pin.events("falling") as events:
        pin.value = True
        pin.value = False
        assert next(events).kind == "falling"
        pin.mode = "off"
        with pytest.raises(portwright.LinkError, match="h0 gives no more edges"):
            next(events)
    with pytest.raises(ValueError, match="edge"):
        pin.events("up")
    with pytest.raises(ValueError, match="pin"):
        mock.drive_pin("h4", True)


def test_gpio_bad_names(pw):
    pin = pw.gpio.header.h1
    with pytest.raises(ValueError, match="pin mode"):
        pin.mode = "push-pull"
    with pytest.raises(ValueError, match="pull"):
        pin.pull = "sideways"


def test_i2c_sensor(sensor):
    bus = sensor.i2c.plug(pullups=True, speed=400_000)
    assert bus.scan() == [0x48]
    assert bus.write_read(0x48, b"\x01", 2) == b"\x60\xa0"
    assert bus.read_reg(0x48, 0x01) == 0x60
    raw = int.from_bytes(bus.write_read(0x48, b"\x00", 2), "big")
    assert 23.0 < (raw >> 4) * 0.0625 < 24.5
    # the lines are free between transfers, the pull-ups stay
    assert sensor.sbu.state.function == "off"
    assert sensor.i2c.header().scan() == []


def test_i2c_nobody_answers(sensor):
    bus = sensor.i2c.plug()
    with pytest.raises(portwright.DeviceError):
        bus.read(0x10, 1)
    # and the bus works on
    assert bus.scan() == [0x48]


def test_i2c_bad_arguments(sensor):
    bus = sensor.i2c.plug()
    with pytest.raises(ValueError, match="7-bit"):
        bus.read(0x80, 1)
    for length in (0, 513):
        with pytest.raises(ValueError, match=f"1 to 512 bytes, not {length}"):
            bus.read(0x48, length)
    with pytest.raises(ValueError, match="1 to 512 bytes, not 0"):
        bus.write(0x48, b"")
    with pytest.raises(ValueError, match="1 to 64 bytes, not 65"):
        bus.write_read(0x48, bytes(65), 1)


def test_adc(pw):
    channels = pw.adc.channels()
    assert [c.name for c in channels] == [
        "vbus_in",
        "current",
        "vdda",
        "temperature",
        "button",
        "h0",
        "sbu1",
        "sbu2",
        "vbus_plug",
    ]
    assert [c.index for c in channels] == list(range(9))
    sample = pw.adc.read("vbus_in")
    assert (sample.channel, sample.unit) == ("vbus_in", "V")
    assert sample.value == pytest.approx(5.0)
    assert pw.adc.read(0).value == sample.value
    temperature = pw.adc.read("Temperature")
    assert temperature.unit == "°C"
    assert temperature.value == pytest.approx(30.0, abs=0.01)
    with pytest.raises(ValueError, match="vbus_plug"):
        pw.adc.read("vbus")
    with pytest.raises(portwright.DeviceError) as e:
        pw.adc.read("sbu1")
    assert e.value.kind == "no_power"


def test_the_plug_goes_off_after_a_time():
    mock = MockDevice()
    with mock.open() as pw:
        assert pw.power.off_after is None
        assert pw.power.on(off_after=600).state == "on"
        assert 599 < pw.power.off_after <= 600
        pw.power.off_after = 5  # renewed
        pw.power.on()  # leaves the time as it is
        mock.advance(6)
        assert pw.power.state.state == "time_up"
        assert not pw.power.state.on
        assert pw.power.off_after is None
        pw.power.on(off_after=5)
        pw.power.off_after = None
        mock.advance(6)
        assert pw.power.state.on
        for wrong in (0.5, 90_000):
            with pytest.raises(portwright.DeviceError, match="1 s to 24 h"):
                pw.power.off_after = wrong


def test_pd_source_without_a_sink(pw):
    assert pw.pd.state.state == "off"
    assert pw.pd.source is None
    state = pw.pd.source_on(max_current=1.5, sender_response=0.1)
    assert state.state == "unattached"
    assert state.cc is None and state.contract is None
    assert pw.pd.source.max_current == pytest.approx(1.5)
    assert pw.pd.source.sender_response == pytest.approx(0.1)
    # the source has plug VBUS now
    with pytest.raises(portwright.DeviceError):
        pw.power.on()
    pw.pd.source_off()
    assert pw.pd.state.state == "off"
    assert pw.pd.source is None
    with pytest.raises(portwright.DeviceError):
        pw.pd.source_on(max_current=9.0)
    assert (pw.pd.cc.line, pw.pd.cc.pull) == ("unknown", "unknown")
    pw.power.on()
    assert (pw.pd.cc.line, pw.pd.cc.pull) == ("unknown", "open")


def test_pd_contract_with_the_phone():
    mock = MockDevice(scene="phone")
    with mock.open() as pw:
        pw.pd.source_on(max_current=0.5)
        mock.advance(1.0)
        state = pw.pd.state
        assert (state.state, state.cc) == ("contract", "CC1")
        assert (pw.pd.cc.line, pw.pd.cc.pull) == ("CC1", "Rd")
        assert state.contract.object_position == 1
        assert state.contract.voltage == pytest.approx(5.0)
        assert state.contract.operating_current == pytest.approx(0.5)
        assert state.contract.max_current == pytest.approx(3.0)
        assert pw.meter.read().current < 0.5


def test_what_a_charger_offers():
    mock = MockDevice(scene="charger")
    with mock.open() as pw:
        charger = pw.pd.caps()
        assert (charger.end, charger.revision, charger.type_c_current) == ("contract", 3, 3.0)
        assert not charger.epr_capable
        assert [o.kind for o in charger.offers] == ["fixed"] * 4 + ["PPS", "AVS"]
        fixed, pps = charger.offers[3], charger.offers[4]
        assert (fixed.min_voltage, fixed.max_voltage) == (20.0, 20.0)
        assert fixed.max_power == pytest.approx(65.0)
        assert (pps.min_voltage, pps.max_voltage) == pytest.approx((3.3, 21.0))
        # the charger's VBUS is gone, so the plug is free again
        assert pw.power.on().state == "on"
        with pytest.raises(portwright.DeviceError) as e:
            pw.pd.caps()
        assert e.value.kind == "refused"
        with pytest.raises(portwright.DeviceError) as e:
            pw.pd.caps(wait=0.1)
        assert e.value.kind == "invalid_argument"


def test_inputs(pw, mock):
    assert pw.inputs.switch == "A"
    assert pw.inputs.button.presses == 0
    mock.click_button(0.15)
    button = pw.inputs.button
    assert (button.pressed, button.presses) == (False, 1)
    assert button.last_held == pytest.approx(0.15)
    mock.move_switch("B")
    assert pw.inputs.switch == "B"
    with pytest.raises(ValueError, match="switch position"):
        mock.move_switch("C")


def test_event_times_go_on_from_the_clock():
    """The dongle stamps events with 32-bit us, which start over every 71.6 min: here three times so far.
    The clock does not tell the turns before the watch (FW-124)."""
    uptime = 4 * 60 * 60
    clock = uptime % (2**32 / 1e6)
    mock = MockDevice(uptime=uptime)
    with mock.open() as pw:
        with pw.inputs.events() as events:
            mock.click_button(0.3)
            assert next(events).t == pytest.approx(clock, abs=1)
        pw.gpio.header.h0.mode = "input"
        with pw.gpio.header.h0.events() as events:
            mock.drive_pin("h0", True)
            assert next(events).t == pytest.approx(clock, abs=1)


def test_input_events(pw, mock):
    with pw.inputs.events() as events:
        mock.click_button(0.3)
        pressed, released = next(events), next(events)
        assert (pressed.kind, released.kind) == ("pressed", "released")
        assert released.held == pytest.approx(0.3)
        assert released.t - pressed.t == pytest.approx(0.3)
        # moved with the button held: seen after the release
        mock.press_button()
        mock.move_switch("B")
        mock.release_button()
        assert [next(events).kind for _ in range(3)] == ["pressed", "released", "switched"]
        mock.move_switch("A")
        assert next(events).to == "A"
    with pytest.raises(StopIteration):
        next(events)


def test_a_press_does_the_action_of_the_setting(pw, mock):
    pw.settings.button_action = "toggle_vbus"
    with pw.inputs.events() as events:
        mock.click_button(0.15)
        refused = [next(events) for _ in range(3)][1]
        assert (refused.kind, refused.action) == ("acted", "toggle_vbus")
        assert "ForceOff" in refused.refusal
        pw.power.on()
        mock.click_button(0.15)
        done = [next(events) for _ in range(3)][1]
        assert (done.kind, done.refusal) == ("acted", None)
        assert repr(done) == 'InputEvent("acted", action="toggle_vbus")'
    assert mock.plug_vbus_mode == portwright.VbusMode.off()


def test_record_is_a_data_frame():
    pytest.importorskip("pandas")
    with MockDevice(scene="phone").open() as pw:
        frame = pw.meter.record(1.0, interval=0.1)
        assert list(frame.columns) == ["time", "voltage", "current", "power"]
        assert 9 <= len(frame) <= 11
        assert frame["time"].iloc[0] == 0.0
        assert frame["time"].is_monotonic_increasing
        assert frame["time"].iloc[-1] < 1.0
        assert frame["current"].between(1.3, 1.5).all()
        assert (frame["power"] - frame["voltage"] * frame["current"]).abs().max() < 1e-3


def test_record_without_pandas_names_the_extra(pw, monkeypatch):
    monkeypatch.setitem(sys.modules, "pandas", None)
    with pytest.raises(ImportError, match=r"portwright\[pandas\]"):
        pw.meter.record(1.0)
