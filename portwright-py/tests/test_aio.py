"""`portwright.aio`: the calls of a dongle opened for asyncio, against the mock."""

import asyncio

import pytest

import portwright
from portwright.mock import MockDevice


def run(test, scene=None):
    """Runs `test(pw, mock)` on a dongle opened for asyncio."""

    async def main():
        mock = MockDevice(scene=scene)
        async with await mock.open_async() as pw:
            await test(pw, mock)

    asyncio.run(main())


def test_calls_and_values_are_awaited():
    async def test(pw, mock):
        assert (await pw.power.on(trip=1.5)).on
        assert (await pw.power.mode).max_current == pytest.approx(1.5)
        assert (await pw.meter.read()).voltage == pytest.approx(5.0)
        assert (await pw.info()).variant == "Main"
        assert pw.serial == pw.entry.serial
        assert await pw.header.relay is False
        assert mock.plug_vbus_mode.mode == "auto"

    run(test)


def test_calls_run_side_by_side():
    async def test(pw, mock):
        reading, status, level = await asyncio.gather(pw.meter.read(), pw.power.state, pw.vio.level)
        assert reading.voltage == pytest.approx(5.0)
        assert not status.on
        assert level == 0

    run(test)


def test_a_method_stands_in_for_an_assignment():
    async def test(pw, mock):
        with pytest.raises(AttributeError, match="set_label"):
            pw.label = "bench-1"
        assert await pw.label == ""
        assert await pw.set_label("bench-1") is None
        assert await pw.label == "bench-1"
        await pw.power.set_off_after(60)
        assert await pw.power.off_after == pytest.approx(60, abs=1)
        await pw.vio.set_level(3.3)
        pin = pw.gpio.header.h3
        await pin.set_mode("output", value=True)
        assert await pin.value is True
        await pin.set_value(False)
        assert await pin.value is False

    run(test)


def test_errors_are_raised_by_the_await():
    async def test(pw, mock):
        refused = pw.power.cycle()
        with pytest.raises(portwright.DeviceError) as e:
            await refused
        assert e.value.kind == "wrong_state"
        # a value that cannot be right is refused before anything starts
        with pytest.raises(ValueError, match="interval"):
            pw.meter.watch(interval=-1.0)

    run(test)


def test_a_closed_dongle_refuses_calls():
    async def main():
        async with await MockDevice().open_async() as pw:
            pass
        with pytest.raises(portwright.LinkError):
            await pw.meter.read()

    asyncio.run(main())


def test_the_other_form_of_with_and_for_is_named():
    async def test(pw, mock):
        with pytest.raises(TypeError, match="async with"):
            with pw:
                pass
        with pytest.raises(TypeError, match="async with"):
            with pw.meter.measuring():
                pass
        with await pw.meter.watch(interval=0.01) as watch, pytest.raises(TypeError, match="async for"):
            iter(watch)

    run(test)

    async def on_a_blocking_dongle():
        with MockDevice().open() as pw:
            with pytest.raises(TypeError, match="plain `with`"):
                async with pw:
                    pass
            with pw.meter.watch(interval=0.01) as watch, pytest.raises(TypeError, match="plain `for`"):
                aiter(watch)

    asyncio.run(on_a_blocking_dongle())


def test_without_an_event_loop_nothing_starts():
    async def opened():
        return await MockDevice().open_async()

    pw = asyncio.run(opened())
    with pytest.raises(RuntimeError, match="event loop"):
        pw.power.on()


def test_watch_and_measure():
    async def test(pw, mock):
        readings = [r async for r in await pw.meter.watch(interval=0.1, count=3)]
        assert len(readings) == 3
        assert all(1.3 < r.current < 1.5 for r in readings)
        assert (await pw.meter.measure(1.0)).mean_current == pytest.approx(1.4, abs=0.1)
        async with pw.meter.measuring() as m:
            assert m.result is None
            mock.advance(2.0)
        assert 1.9 < m.result.since < 2.3

    run(test, scene="phone")


def test_a_cancelled_wait_leaves_the_console_usable():
    async def test(pw, mock):
        await pw.vio.set_level(3.3)
        with await pw.uart.plug.open() as console:
            with pytest.raises(asyncio.TimeoutError):
                await asyncio.wait_for(console.expect("never", timeout=60.0), timeout=0.05)
            await pw.power.on()
            assert await console.expect("app: idle") == "app: idle, LED heartbeat 1 Hz"
            assert "radio: ready" in console.log
            await console.sendline("version", eol="\r")
            assert "2.4.1" in await console.expect("firmware ")

    run(test, scene="booting-board")


def test_a_cancelled_iterator_goes_on():
    async def test(pw, mock):
        with await pw.inputs.events() as events:
            with pytest.raises(asyncio.TimeoutError):
                await asyncio.wait_for(anext(events), timeout=0.05)
            mock.click_button(0.3)
            assert (await anext(events)).kind == "pressed"
            assert (await anext(events)).held == pytest.approx(0.3)

    run(test)


def test_edges_of_two_pins_at_once():
    async def test(pw, mock):
        header = pw.gpio.header
        await header.h0.set_mode("input")
        await header.h3.set_mode("output", False)
        with await header.h0.events("rising") as ins, await header.h3.events() as outs:
            mock.drive_pin("h0", True)
            await header.h3.toggle()
            first, second = await asyncio.gather(anext(ins), anext(outs))
            assert (first.kind, second.kind) == ("rising", "rising")

    run(test)


def test_close_ends_a_waiting_loop():
    async def test(pw, mock):
        events = await pw.inputs.events()

        async def collect():
            return [event async for event in events]

        waiting = asyncio.ensure_future(collect())
        mock.click_button(0.3)
        await asyncio.sleep(0)  # the loop's first wait starts
        events.close()
        assert len(await waiting) <= 2

    run(test)
