---
level: advanced
icon: lucide/file-code-corner
---

# Python in full

The page [First steps in Python](../basic/python.md) installed the package `portwright` and wrote a first script. This
page covers the rest of the package. It shows how the package finds a [[dongle]], how it reports a trip and an error,
and what the meter gives. It also shows how a test simulates a dongle with a device on its [[plug]]. Each part has an
example that runs against the simulated dongle, so its output on this page comes from a test.

## How the package works

The package uses the same Rust library as `pw`, built as a Python extension. Both therefore behave the same way and
report the same errors. Every call blocks: it returns when the [[dongle]] has answered. The module `portwright.aio` has
the same calls for asyncio, and the section [Calls with asyncio](#calls-with-asyncio) shows them.

Values are plain floats in SI units: volts, amperes, watts, seconds, coulombs, and joules. Choices are strings, such
as `"on"`, `"toggle_vbus"`, or `"even"`. The package has type hints, so an editor completes the names and shows the
arguments.

SWD sessions, the log of USB PD messages, and the firmware update are not in the package. For those, call `pw` from
Python, as the page [Output formats and exit codes](../basic/output_and_exit_codes.md) shows.

## Finding a dongle

The function `portwright.list()` lists the connected [[dongles]] without opening them. Each entry has an `index`, a
`serial`, a USB `path`, a `label`, and the `api_version` of its firmware.

The function `portwright.open(selector)` opens one dongle. Without a selector, it opens the only connected dongle and
raises `NoDevice` when there is none or more than one. A selector picks a dongle the same way as `pw --device`:

| Selector | Picks |
|---|---|
| `0` or `"index:0"` | The first dongle in `list()` |
| `"0049002A"` or `"serial:0049002A"` | The dongle with this serial number, or with a serial number that starts with it |
| `"3-1.2"` or `"path:3-1.2"` | The dongle on this USB port |
| `"bench-1"` or `"label:bench-1"` | The dongle with this label, in any case, when no serial number matches |

The label is kept on the dongle: `pw.label = "bench-1"` sets it. The example on this page takes the selector from its
command line:

```python title="trip_finder.py"
--8<-- "portwright-py/examples/trip_finder.py:open"
```

A dongle closes at the end of a `with` block, with `pw.close()`, or when Python collects it. The method `pw.info()`
reads the variant, the firmware, the board, the unique ID, the label, and the cause of the last reset in one call.

## Power and its limits

The attribute `pw.power` drives the VBUS of the [[plug]]. A call to `pw.power.on()` turns it on with the voltage limit
of 5.5 V, and `pw.power.on(trip=1.0)` adds a trip current of 1 A, as `pw power on --trip 1A` does. With
`trip_delay=0.05`, the current is not judged in the first 50 ms after each switch-on. A call to
`pw.power.cycle(off=1.0)` turns VBUS off for 1 s and back on, and `pw.power.off()` turns it off.

Each of these calls returns a `VbusStatus`. Its `state` is `"off"`, `"on"`, `"fault"`, `"tripped"`, or `"time_up"`.
After a trip, its `trip_reason` says which limit the [[power guard]] saw exceeded: `"over_voltage"`, `"over_current"`,
`"over_power"`, or `"above_rating"` for a VBUS above 22 V. The reason `"hardware_over_current"` means that the hardware
cut a current above its threshold, [[fact:vbus.comparator-threshold.typ]] by default. The reason `"reverse_power"` means
that the device had VBUS above the computer's. The calls `on()` and `cycle()` return about 0.1 s after the switch-on or
the trip delay, when the power guard has judged the device's current. After a cut because of the current, `peak` is the
current that they measured, in A. A trip is a state, not an exception, so a script checks `status.tripped` or reads
`pw.power.state` again later.

<figure class="vz-figure" id="fig:vbus-states" markdown="0">
--8<-- "docs/figures/vbus_states.svg"
<figcaption>The states of the plug's VBUS. A trip is a state that the script reads, and a new <code>power.on()</code>
leaves it.</figcaption>
</figure>

To make sure that the plug does not stay on when your program stops, give it a time in seconds:
`pw.power.on(off_after=600)`. The [[dongle]] counts the time and then turns the plug off by itself, and `state` is
`"time_up"`. Assign `pw.power.off_after = 600` in a loop to renew the time, or `None` to end it. A later `pw.power.on()`
without `off_after` keeps the time that is set, unlike the command `pw power on`.
[Turning the power off after a time](../basic/switching_power.md#turning-the-power-off-after-a-time) explains the rules.

This script looks for a trip current that lets a board start. It tries each limit, watches the meter for 0.5 s, and
reads the state:

```python title="trip_finder.py"
--8<-- "portwright-py/examples/trip_finder.py:main"
```

With the board from the page [Trip limits and higher voltages](pd_limits.md) on the plug, the two lower limits cut
the board at its inrush peak:

```console
--8<-- "docs/generated/advanced/python_in_full/trip_finder.txt"
```

The attribute `pw.power.mode` reads or sets the mode itself, as a `VbusMode`: `VbusMode.off()`,
`VbusMode.on(max_voltage)`, or `VbusMode.auto(max_current, max_voltage)`. The header's switched VBUS has the same calls
under `pw.header`: `vbus_on()`, `vbus_off()`, `vbus`, and `vbus_mode`. Setting `pw.header.relay = True` closes the
relay contact.

## The meter

The meter measures the computer's VBUS and the current toward the device. A `Reading` has `voltage`, `current`,
and `power`. The meter has these calls:

| Call | Returns |
|---|---|
| `pw.meter.read()` | One reading |
| `pw.meter.watch(interval=0.5)` | A reading every 0.5 s |
| `pw.meter.watch(on_change=True)` | A reading only when it moves by more than `pw.meter.deadband`, at most one per `interval` |
| `pw.meter.watch(samples=True)` | Every sample, about 1400 per second, each with the dongle's time `t` in seconds |
| `pw.meter.measure(5.0)` | The totals of the next 5 s, with `mean_current` and `mean_power` |
| `pw.meter.record(60.0, interval=0.1)` | A pandas data frame with a row every 0.1 s for 60 s |
| `pw.meter.totals()` | The charge, the energy, the peak current, and the time since the last reset |
| `pw.meter.reset_totals()` | Nothing: it sets the totals to zero |
| `pw.meter.temperature()` | The board's temperature in °C |
| `pw.meter.vbus_plug()` | The VBUS of the plug in V, behind the switch |

The method `watch()` returns an iterator. With `count`, it stops after that many readings. Without `count`, it runs
until a `break`, `close()`, or the end of a `with` block, and Ctrl+C stops it while it waits. The attribute
`pw.meter.window` sets how long the meter averages one reading, for example 0.1 for 100 ms.

To measure what a piece of your script does, put it in the block `with pw.meter.measuring() as m:`. After the block,
`m.result` holds its totals. Both `measure()` and `measuring()` set the dongle's totals to zero when they start.

The method `record()` returns a [pandas](https://pandas.pydata.org/) data frame with the columns `time` in seconds,
`voltage`, `current`, and `power`. Each row is the mean over its interval, and `interval=0` records every sample. It
needs the extra `portwright[pandas]`, because the package itself installs without pandas.

## Other parts of the dongle

The remaining parts of the [[dongle]] each have a short set of calls:

| Part | Calls |
|---|---|
| USB data to the device | `pw.usb.disconnect()`, `pw.usb.connect()`, and `pw.usb.connected` |
| Unplug and replug | `pw.usb.cycle(off=1.0, wait_for="0bda:9210")` returns the time in seconds until the device with this USB ID is back |
| Signal level of the SBU lines and the header | `pw.vio.level = 3.3`, and 0 switches it off. `pw.vio.detect()` measures the device's level and sets it |
| Console on the plug or the header | `pw.uart.plug.open()` returns a console with `expect()`, `send()`, `sendline()`, and `log` |
| UART settings | `pw.uart.plug.configure(baud=115200, ...)` returns the settings in use, with the baud rate that the dongle reached |
| Pins | `pw.gpio.header.h0` to `h3`, `pw.gpio.plug.sbu1`, and `sbu2`, each with `mode`, `pull`, `value`, and `toggle()` |
| Edges on a pin | The iterator `pw.gpio.header.h0.events("falling")` gives each edge with its `kind` and its time `t` on Portwright's clock; without an argument, it gives both directions |
| I2C | `pw.i2c.plug(pullups=True)` or `pw.i2c.header()` returns a bus with `scan()`, `read()`, `write()`, `write_read()`, `read_reg()`, and `write_reg()` |
| Analog inputs | `pw.adc.channels()`, and `pw.adc.read("h0")` returns a sample with its `value` and `unit` |
| USB PD source on the plug | `pw.pd.source_on(max_current=1.5)`, `pw.pd.source_off()`, `pw.pd.state`, and `pw.pd.cc` |
| SBU lines of the plug | `pw.sbu.state`, `pw.sbu.pullups`, `pw.sbu.release()`, and `pw.sbu.route_usb()` |
| Place of the SWD probe | `pw.swd.port = "header"` moves SWD to the header J701, and `"plug"` moves it back |
| Button and slide switch | `pw.inputs.button`, `pw.inputs.switch`, and the iterator `pw.inputs.events()` |
| Settings kept in flash | `pw.settings.plug_vbus_at_boot`, `button_action`, `meter_window`, `meter_deadband`, `uart_plug`, `plug_vbus_cut_current`, `vio_at_boot`, `plug_vbus_reverse_margin`, and `reset()` |
| LEDs | `pw.leds.identify(5.0)` blinks the LEDs for 5 s, to find a dongle on the bench |

A pin keeps its mode after the script ends. Set `pin.mode = "off"` to release it. Setting `pin.value` drives the line,
so turn on the device's power first. Otherwise, the pin feeds the device through its input.

The iterator `pw.inputs.events()` gives each press, release, and move of the switch. This loop waits for a press longer
than 2 s:

```python
for event in pw.inputs.events():
    if event.kind == "released" and event.held > 2.0:
        break
```

## Calls with asyncio

A script that waits for two things at once, such as a console line and the meter, can use Python's
[asyncio](https://docs.python.org/3/library/asyncio.html). The function `portwright.aio.open()` opens a dongle whose
calls are awaited. The names, the arguments, and the results are the same as in the blocking API.

This script measures the highest current of a board while it starts. The call to `expect()` starts at once, so it
waits for the board's console while the loop reads the meter:

```python title="boot_current.py"
--8<-- "portwright-py/examples/boot_current.py:main"
```

Four things differ from the blocking API:

- Values read from the dongle are awaited too, such as `await pw.power.state`.
- Python cannot await an assignment. Call `await pw.vio.set_level(3.3)` in place of `pw.vio.level = 3.3`. Every value
  that you can set has such a method.
- Iterators use `async for`. The dongle and `pw.meter.measuring()` use `async with`, and a console or an iterator
  keeps the plain `with`.
- Cancelling a wait, such as `expect()`, `measure()`, or `record()`, ends it. Any other call that has started runs to
  its end on the dongle.

The function `portwright.lock()` has no asyncio form. Take the lock before the event loop starts.

## Errors

Every error of the package is a subclass of `portwright.Error`. Catch the class that your script can handle, and
let the others stop it:

| Exception | When |
|---|---|
| `NoDevice` | No dongle matches the selector, or more than one does. |
| `DeviceError` | The dongle refused the call. `kind` names the category, and `item` names the part that refused. |
| `Unimplemented` | The firmware does not have this call yet. Update the firmware. |
| `Timeout` | The dongle did not answer in time. |
| `Incompatible` | The firmware is too old or too new for this package. The message says which side to update. |
| `LinkError` | The USB link failed, the dongle was unplugged, or the script closed it. |

A value that cannot be right, such as a negative interval, raises `ValueError` before anything is sent. This script
causes one of each:

```python title="errors.py"
--8<-- "portwright-py/examples/errors.py:main"
```

```console
--8<-- "docs/generated/advanced/python_in_full/errors.txt"
```

The kind `wrong_state` means that the call is valid but not now: a cycle needs VBUS on. The other kinds are
`unsupported`, `invalid_argument`, `in_use`, `busy`, `no_power`, `refused`, `timeout`, `fault`, `specific`, and
`other`.

## Testing with a simulated dongle

The class `portwright.mock.MockDevice` runs a simulated [[dongle]] in the same process. A scene picks the device on its
[[plug]]: `"phone"`, `"booting-board"`, `"i2c-sensor"`, `"sensor-node"`, or `"charger"`. The scene's clock is simulated too. It
moves while a script watches the meter, and when the test calls `advance(seconds)`. A test therefore takes the same
time on every computer and gives the same result.

A [pytest](https://docs.pytest.org/) fixture gives each test a fresh dongle. This test starts the board, lets 2 s of
the board's time pass, and checks that a power cycle reaches the simulated dongle:

```python
--8<-- "portwright-py/tests/test_book_advanced_python.py:fixture"
```

Besides `advance()`, a `MockDevice` lets a test set and read what a real dongle hides:

| Member | Does |
|---|---|
| `set_reading(voltage, current)` | Sets what the meter reads from then on |
| `set_totals(charge, energy, peak_current, since)` | Fixes the totals |
| `set_settings_fault(code)` | Makes the next settings write fail as a real dongle's flash can: 1 for a flash failure, 2 for a record from a newer firmware, 3 for a record too big |
| `plug_vbus_mode` | The mode that the script set last |
| `vbus_cycles` | How many power cycles the script made |
| `click_button(held)`, `press_button()`, `release_button()`, `move_switch(to)` | Work the button and the slide switch. A press also does what `settings.button_action` says. |
| `open_async()` | Opens the simulated dongle for asyncio |
| `data_connected`, `relay`, `identified` | The USB data switch, the relay, and how many times the script called `leds.identify()` |

The [Python API reference](../reference/python_api.md) lists every class, method, and exception of the package.

## Try it: Energy per operation

The lab [Energy per operation](https://github.com/vhrdtech/portwright/tree/main/labs/energy-per-operation) measures from
Python how much energy one operation of a device costs, such as taking a photo.
