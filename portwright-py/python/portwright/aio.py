"""The API of `portwright` for asyncio: the same dongle, parts and values, with calls that are awaited.

    from portwright import aio

    async with await aio.open() as pw:
        await pw.power.on()
        async for r in await pw.meter.watch(interval=0.5, count=10):
            print(r.voltage, r.current)

Every call and every value read from the dongle answers an `asyncio.Future` that has already started. Python cannot
await an assignment, so `set_window(0.1)` stands in for `window = 0.1`, and so for every other one. Cancelling a wait
(`meter.measure`, `console.expect`, an iterator) ends it; any other call runs to its end on the dongle.

`portwright.lock()` has no form here: take the lock before the event loop runs.
"""

from ._portwright import (
    Adc,
    CanBus,
    CanPort,
    CanPorts,
    Console,
    Dongle,
    Gpio,
    Header,
    HeaderPins,
    I2c,
    I2cBus,
    InputEvents,
    Inputs,
    Leds,
    Measuring,
    Meter,
    MeterWatch,
    Pd,
    Pin,
    PinEvents,
    PlugPins,
    Power,
    Sbu,
    Settings,
    Swd,
    UartPort,
    Uarts,
    Usb,
    Vio,
)
from ._portwright import list_async as list
from ._portwright import open_async as open

__all__ = [
    "Adc",
    "CanBus",
    "CanPort",
    "CanPorts",
    "Console",
    "Dongle",
    "Gpio",
    "Header",
    "HeaderPins",
    "I2c",
    "I2cBus",
    "InputEvents",
    "Inputs",
    "Leds",
    "Measuring",
    "Meter",
    "MeterWatch",
    "Pd",
    "Pin",
    "PinEvents",
    "PlugPins",
    "Power",
    "Sbu",
    "Settings",
    "Swd",
    "UartPort",
    "Uarts",
    "Usb",
    "Vio",
    "list",
    "open",
]
