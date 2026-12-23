"""The `portwright` package against portwright-core's in-process mock dongle (a B153B Main at boot)."""

import gc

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


def test_version():
    assert portwright.__version__.count(".") == 2


def test_info(pw):
    info = pw.info()
    assert info.variant == "Main"
    assert info.firmware_variant == "standard"
    assert info.uid == "0049002A3133510B37363436"
    assert pw.entry.serial == pw.serial
    assert "Dongle(" in repr(pw)


def test_label(pw):
    assert pw.label == ""
    pw.label = "bench-1"
    assert pw.label == "bench-1"
    assert pw.info().label == "bench-1"


def test_orientation(pw):
    assert pw.orientation == "auto"
    pw.orientation = "swapped"
    assert pw.orientation == "swapped"
    with pytest.raises(ValueError, match="orientation"):
        pw.orientation = "upside-down"
    assert pw.orientation == "swapped"


def test_power_on_off(pw, mock):
    assert pw.power.state.state == "off"
    status = pw.power.on()
    assert status.on and not status.tripped
    assert str(status) == "on"
    assert pw.power.mode.mode == "on"
    assert pw.power.mode.max_voltage == pytest.approx(5.5)
    assert mock.plug_vbus_mode.mode == "on"
    assert not pw.power.off().on
    assert mock.plug_vbus_mode == portwright.VbusMode.off()


def test_power_trip(pw, mock):
    pw.power.on(trip=1.5)
    mode = pw.power.mode
    assert mode.mode == "auto"
    assert mode.max_current == pytest.approx(1.5)
    assert mode.max_power == pytest.approx(1.5 * 5.5)
    assert repr(mode) == "VbusMode.auto(max_current=1.5, max_voltage=5.5)"


def test_power_on_reports_a_trip_and_a_trip_delay_avoids_it():
    with MockDevice(scene="booting-board").open() as pw:
        status = pw.power.on(trip=0.3)
        assert not status.on
        assert status.tripped
        assert status.peak > 0.3
        status = pw.power.on(trip=0.3, trip_delay=0.05)
        assert status.on
        assert status.peak is None
        assert pw.power.mode == portwright.VbusMode.auto(0.3, trip_delay=0.05)
        assert pw.power.cycle(off=0.05).on, "every switch-on waits"


def test_trip_delay_values(pw):
    assert pw.power.on(trip=1.5, trip_delay=1.0).on
    assert pw.power.mode.trip_delay == pytest.approx(1.0)
    with pytest.raises(ValueError, match="needs trip"):
        pw.power.on(trip_delay=0.05)
    with pytest.raises(portwright.DeviceError, match="trip delay up to 1 s"):
        pw.power.on(trip=1.5, trip_delay=1.5)
    pw.settings.plug_vbus_at_boot = portwright.VbusMode.auto(0.5, trip_delay=0.02)
    assert pw.settings.plug_vbus_at_boot.trip_delay == pytest.approx(0.02)


def test_power_cycle(pw, mock):
    pw.power.on()
    status = pw.power.cycle(off=0.05)
    assert status.on
    assert mock.vbus_cycles == 1


def test_power_cycle_after_and_pulse(pw, mock):
    pw.power.on()
    assert pw.power.cycle(off=0.05, after=0.01).on
    pulse = pw.power.pulse(off=100e-6, after=0.005)
    assert pulse.status.on
    assert pulse.off == pytest.approx(100e-6)
    assert pulse.late == 0.0
    assert (mock.vbus_cycles, mock.vbus_pulses) == (1, 1)
    with pytest.raises(portwright.DeviceError):
        pw.power.pulse(off=5e-6)


def test_power_mode_setter(pw):
    pw.power.mode = portwright.VbusMode.auto(max_current=0.5, max_voltage=5.25)
    assert pw.power.mode == portwright.VbusMode.auto(0.5, 5.25)


def test_bad_values(pw):
    with pytest.raises(ValueError):
        pw.power.on(max_voltage=float("nan"))
    with pytest.raises(ValueError):
        portwright.VbusMode.on(max_voltage=1e12)


def test_meter_read(pw, mock):
    r = pw.meter.read()
    assert r.voltage == pytest.approx(5.0)
    assert r.current == 0.0
    mock.set_reading(voltage=5.02, current=0.25)
    r = pw.meter.read()
    assert r.voltage == pytest.approx(5.02)
    assert r.current == pytest.approx(0.25)
    assert r.power == pytest.approx(5.02 * 0.25, rel=1e-3)


def test_meter_vbus_plug(pw):
    assert pw.meter.vbus_plug() == 0.0
    pw.power.on()
    assert pw.meter.vbus_plug() == pytest.approx(5.0)


def test_meter_watch(pw, mock):
    mock.set_reading(voltage=5.0, current=0.1)
    readings = list(pw.meter.watch(interval=0.02, count=3))
    assert len(readings) == 3
    assert all(r.current == pytest.approx(0.1) for r in readings)


def test_meter_watch_close(pw):
    with pw.meter.watch(interval=0.02) as w:
        first = next(w)
        assert first.voltage == pytest.approx(5.0)
    with pytest.raises(StopIteration):
        next(w)


def test_meter_watch_flags(pw):
    with pytest.raises(ValueError):
        pw.meter.watch(on_change=True, samples=True)


def test_meter_totals(pw, mock):
    mock.set_totals(charge=3.6, energy=18.0, peak_current=1.2, since=60.0)
    t = pw.meter.totals()
    assert t.charge == pytest.approx(3.6)
    assert t.charge_mah == pytest.approx(1.0)
    assert t.energy_wh == pytest.approx(0.005)
    assert t.peak_current == pytest.approx(1.2)
    assert t.since == pytest.approx(60.0)
    pw.meter.reset_totals()
    assert pw.meter.totals().charge == 0.0


def test_meter_settings(pw):
    assert pw.meter.temperature() == pytest.approx(30.0)
    pw.meter.window = 0.1
    assert pw.meter.window == pytest.approx(0.1)
    pw.meter.deadband = portwright.Deadband(voltage=0.05, current=0.01)
    assert pw.meter.deadband == portwright.Deadband(0.05, 0.01)


def test_usb(pw, mock):
    assert pw.usb.connected
    pw.usb.disconnect()
    assert not pw.usb.connected
    assert not mock.data_connected
    pw.usb.connect()
    assert mock.data_connected
    pw.usb.connected = False
    assert not mock.data_connected


def test_usb_cycle(pw, mock):
    pw.usb.disconnect()
    assert pw.usb.cycle(off=0.2) is None
    assert mock.data_connected
    # nothing on the plain mock's plug enumerates
    with pytest.raises(portwright.Timeout):
        pw.usb.cycle(off=0.2, wait_for="1209:0001", timeout=1.0)
    with pytest.raises(ValueError, match="12090001.*VID:PID"):
        pw.usb.cycle(wait_for="12090001")


def test_vio(pw):
    assert pw.vio.range == (1.2, 3.3)
    assert pw.vio.level == 0.0
    pw.vio.level = 1.8
    assert pw.vio.level == 1.8
    with pytest.raises(portwright.DeviceError, match="VIO must be 1.2-3.3 V"):
        pw.vio.level = 5.0
    with pytest.raises(ValueError):
        pw.vio.level = float("nan")
    pw.vio.level = 0
    assert pw.vio.level == 0.0


def test_swd_port(pw):
    assert pw.swd.port == "plug"
    pw.swd.port = "header"
    assert pw.swd.port == "header"
    assert pw.swd.clock is None
    pw.swd.release()
    with pytest.raises(ValueError, match="plug"):
        pw.swd.port = "uart"
    pw.swd.port = "plug"
    assert pw.swd.port == "plug"


def test_vio_detect(pw, mock):
    assert pw.vio.target is None
    mock.set_target_level(sbu1=0.0, sbu2=1.81)
    found = pw.vio.detect()
    assert (found.state, found.level) == ("found", 1.8)
    assert found.sbu2 == pytest.approx(1.81)
    assert pw.vio.level == 1.8
    mock.set_target_level(sbu1=0.0, sbu2=0.0)
    silent = pw.vio.detect()
    assert (silent.state, silent.level) == ("silent", None)
    assert "no power" in silent.text
    assert pw.vio.level == 1.8
    assert pw.vio.target.state == "silent"
    with pytest.raises(ValueError):
        mock.set_target_level(sbu1=-1.0, sbu2=0.0)


def test_header(pw, mock):
    assert not pw.header.relay
    pw.header.relay = True
    assert mock.relay
    assert pw.header.vbus.state == "off"
    assert pw.header.vbus_on().on
    assert pw.header.vbus_mode.mode == "on"
    assert not pw.header.vbus_off().on


def test_uart_configure(pw):
    c = pw.uart.header.configure(baud=1_000_000)
    assert c.baud == 1_000_000
    assert c.parity == "none"
    with pytest.raises(ValueError):
        pw.uart.header.configure(parity="sometimes")


def test_settings(pw):
    s = pw.settings
    assert s.plug_vbus_at_boot == portwright.VbusMode.off()
    s.plug_vbus_at_boot = portwright.VbusMode.on()
    assert s.plug_vbus_at_boot.mode == "on"
    s.button_action = "toggle_vbus"
    assert s.button_action == "toggle_vbus"
    with pytest.raises(ValueError):
        s.button_action = "explode"
    s.meter_window = 0.05
    assert s.meter_window == pytest.approx(0.05)
    s.meter_deadband = portwright.Deadband(0.1, 0.02)
    assert s.meter_deadband == portwright.Deadband(0.1, 0.02)
    # the back-feed guard is on by default and stays on through a baud change
    assert s.uart_plug.prevent_back_feed
    s.uart_plug = s.uart_plug.replace(baud=9600)
    assert s.uart_plug.baud == 9600
    assert s.uart_plug.prevent_back_feed
    s.uart_plug = s.uart_plug.replace(prevent_back_feed=False)
    assert not s.uart_plug.prevent_back_feed
    with pytest.raises(TypeError):
        s.uart_plug.replace(speed=9600)
    with pytest.raises(ValueError):
        s.uart_plug.replace(parity="sometimes")
    assert s.plug_vbus_cut_current == 5.0
    s.plug_vbus_cut_current = 4.2
    assert s.plug_vbus_cut_current == pytest.approx(4.2)
    with pytest.raises(portwright.Error):
        s.plug_vbus_cut_current = 3.3
    assert s.vio_at_boot == 0
    s.vio_at_boot = 1.8
    assert s.vio_at_boot == pytest.approx(1.8)
    with pytest.raises(portwright.Error):
        s.vio_at_boot = 5.0
    assert s.plug_vbus_reverse_margin == 1.0
    s.plug_vbus_reverse_margin = 1.5
    assert s.plug_vbus_reverse_margin == pytest.approx(1.5)
    with pytest.raises(portwright.Error):
        s.plug_vbus_reverse_margin = 0.5
    s.reset()
    assert s.vio_at_boot == 0
    assert s.plug_vbus_cut_current == 5.0
    assert s.plug_vbus_reverse_margin == 1.0
    assert s.uart_plug.prevent_back_feed
    assert s.plug_vbus_at_boot == portwright.VbusMode.off()


def test_identify(pw, mock):
    pw.leds.identify(1.0)
    assert mock.identified == 1


def test_closed(mock):
    pw = mock.open()
    pw.close()
    pw.close()
    with pytest.raises(portwright.LinkError):
        pw.meter.read()
    assert issubclass(portwright.LinkError, portwright.Error)


def test_no_device():
    with pytest.raises(portwright.NoDevice):
        portwright.open("label:no-such-dongle")


def test_bad_selector():
    with pytest.raises(portwright.Error):
        portwright.open("path:")


def test_device_error(pw, mock):
    mock.set_settings_fault(1)
    with pytest.raises(portwright.DeviceError) as e:
        pw.settings.button_action = "toggle_data"
    assert e.value.kind == "fault"
    assert e.value.item
    mock.set_settings_fault(None)
    pw.settings.button_action = "toggle_data"


def test_plug_uart(pw):
    with pytest.raises(portwright.DeviceError, match="set `vio.level`") as off:
        pw.uart.plug.configure()
    assert off.value.kind == "no_power"
    pw.vio.level = 3.3
    # the plug UART takes SBU; the header has no back-feed guard
    assert pw.uart.plug.configure(prevent_back_feed=True).baud == 115108
    with pytest.raises(portwright.DeviceError) as e:
        pw.uart.header.configure(prevent_back_feed=True)
    assert e.value.kind == "unsupported"


def test_dongle_keeps_its_mock():
    pw = MockDevice().open()
    gc.collect()
    assert pw.meter.read().voltage == pytest.approx(5.0)


def test_scenes():
    assert MockDevice.scenes() == ["phone", "booting-board", "i2c-sensor", "sensor-node", "charger"]
    assert MockDevice().scene is None
    with pytest.raises(ValueError, match="phone"):
        MockDevice(scene="toaster")


def test_phone_charges_while_the_bench_sits():
    mock = MockDevice(scene="phone")
    assert mock.scene == "phone"
    with mock.open() as pw:
        assert pw.info().board == "Portwright B153 rev B"
        assert 1.3 < pw.meter.read().current < 1.5
        before = pw.meter.totals().charge
        mock.advance(10.0)
        # about 1.4 A for 10 s
        assert 13.0 < pw.meter.totals().charge - before < 15.0
        pw.power.off()
        mock.advance(1.0)
        assert pw.meter.read().current < 0.01


def test_measure_a_span_and_a_block():
    mock = MockDevice(scene="phone")
    with mock.open() as pw:
        totals = pw.meter.measure(1.0)
        assert 1.0 <= totals.since < 1.2
        assert 1.3 < totals.mean_current < 1.5
        assert totals.energy / totals.since == pytest.approx(totals.mean_power)
        with pw.meter.measuring() as m:
            assert m.result is None
            mock.advance(2.0)
        assert 1.9 < m.result.since < 2.3
        assert 1.3 < m.result.peak_current < 1.5


def test_booting_board_draws_its_inrush():
    mock = MockDevice(scene="booting-board")
    with mock.open() as pw:
        pw.power.on()
        mock.advance(2.0)
        totals = pw.meter.totals()
        assert totals.peak_current > 0.3
        assert 0.0 < pw.meter.read().current < 0.1


def test_booting_board_comes_back_after_a_usb_cycle():
    mock = MockDevice(scene="booting-board")
    with mock.open() as pw:
        pw.power.on()
        mock.advance(2.0)
        data = pw.usb.cycle(off=1.0, wait_for="1209:0001")
        assert 0.31 <= data <= 0.40
        power = pw.usb.cycle(off=1.0, with_power=True, wait_for="1209:0001")
        assert power > data


def test_scenes_repeat():
    def run():
        mock = MockDevice(scene="i2c-sensor")
        with mock.open() as pw:
            mock.advance(3.5)
            reading = pw.meter.read()
            totals = pw.meter.totals()
            return (reading.voltage, reading.current, totals.charge, totals.energy, totals.peak_current)

    assert run() == run()
