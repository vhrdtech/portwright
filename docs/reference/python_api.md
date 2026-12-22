---
level: basic
icon: lucide/file-code
---

# Python API

The `portwright` package drives a [[dongle]] from Python. Its calls block until the dongle has answered. Every value is
a plain number in SI units: volts, amperes, watts, seconds, coulombs, and joules.

Open a dongle with `portwright.open()`, which takes the only connected dongle or the one a selector picks. The dongle
object has one attribute for each part of the board: `power`, `meter`, `usb`, `header`, `vio`, `uart`, `sbu`, `gpio`,
`i2c`, `adc`, `pd`, `inputs`, `settings`, and `leds`.

```python
import portwright

with portwright.open() as pw:
    pw.power.on()
    reading = pw.meter.read()
    print(reading.voltage, reading.current)
```

The module `portwright.aio` has the same classes for asyncio: each call and each value read from the dongle is awaited,
and a method such as `set_level()` stands in for an assignment. The section
[Calls with asyncio](../advanced/python_in_full.md#calls-with-asyncio) explains the differences.

The class `portwright.mock.MockDevice` runs a simulated dongle in the same process, so scripts can be tested without
hardware.

The text of this page comes from the package itself. The names, signatures, and types come from its type stub
`_portwright.pyi`, and the descriptions from the doc comments of the Rust code behind it. A test fails when the page is
stale.

--8<-- "docs/generated/reference/python_api.inc"
