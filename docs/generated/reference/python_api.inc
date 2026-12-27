## Functions

### `list() -> builtins.list[DeviceInfo]`

Connected dongles, sorted by USB path, without opening them.

### `open(selector: int | str | None=None, lock_wait: float=0.0) -> Dongle`

Opens a dongle: the only one connected, or the one `selector` picks: an index into `list()`, a serial (or a unique prefix of it), a USB path (`3-1.2`), a label (`"bench-1"`), or a prefixed `index:`, `serial:`, `path:`, `label:` form. A dongle a job holds (`lock()`, `pw device lock`) is not opened by another process: `open` waits up to `lock_wait` seconds for the job to end, then raises `Locked`. A script running under the job opens it at once.

### `lock(selector: int | str | None=None, wait: float=0.0, label: str | None=None) -> Lock`

Holds a dongle for a job: `with portwright.lock(): ...`. The dongle is the only one connected, or the one `selector` picks (as `open` takes it). Waits up to `wait` seconds while another job holds it, then raises `Locked`.

## Exceptions

| Exception | Raised when |
|---|---|
| `Error` | Any error of a Portwright call. Subclass of `Exception`. |
| `NoDevice` | No dongle matched the selector, or the selection was ambiguous. Subclass of `Error`. |
| `DeviceError` | The dongle refused the call: `.kind` is the category ("refused", "in_use", "wrong_state", ...), `.item` the API item. Subclass of `Error`. |
| `Unimplemented` | The dongle's firmware doesn't implement this (yet): update the firmware. Subclass of `Error`. |
| `Timeout` | The dongle didn't answer in time. Subclass of `Error`. |
| `Incompatible` | The firmware speaks an API this package can't talk to: update the firmware or the package. Subclass of `Error`. |
| `LinkError` | The link to the dongle failed: USB, disconnect, protocol. Subclass of `Error`. |
| `ExpectFailed` | A console line matched one of `expect`'s `fail_on` patterns: `.pattern` is that pattern, `.line` the line. Subclass of `Error`. |
| `Locked` | Another job holds the dongle (`portwright.lock()`, `pw device lock`): `.serial` is the dongle, `.holder` says who has it (`None` when only running commands do). Subclass of `Error`. |

## Classes

### `Lock`

A dongle held for a job: nobody else opens it until `release()` or the end of the `with` block. Scripts and `pw` commands the job starts know they run under it.

- `serial: str` (property): The key the dongle is locked under: its serial number.
- `release() -> None` (method): Lets go of the dongle. Releasing twice is fine.

### `DeviceInfo`

A dongle as `list()` sees it on USB, before it is opened.

- `index: int` (attribute): Position in `list()`, sorted by USB path.
- `serial: str` (attribute): USB serial number: the chip UID in hex.
- `path: str` (attribute): USB path, `3-1.2`.
- `label: str` (attribute): User label, `""` when not set.
- `api_version: str | None` (attribute): `portwright_api` version the firmware reports.
- `location: str` (attribute): Where it is (`usb 3-1.2 c0de:cafe`).

### `Info`

`Dongle.info()`: the device contract in one read. What the firmware doesn't report yet is `None`.

- `variant: str` (attribute): Board variant from the hub: `"Main"`, `"Plus"` or `"Unknown"`.
- `firmware: str | None` (attribute): `"portwright 0.20.27"`.
- `firmware_variant: Literal['standard', 'lab'] | None` (attribute): Which firmware runs: `"standard"`, or `"lab"`, which has CAN and no network interface.
- `board: str | None` (attribute): `"Portwright B153 rev B"`.
- `uid: str | None` (attribute)
- `label: str | None` (attribute)
- `last_reset: str | None` (attribute): Cause of the last reset, `"PowerOn"`, `"Watchdog"`, ...

### `Reading`

One meter reading: `voltage` (VBUS_IN, V), `current` (A, positive towards the DUT), `power` (W). `t` is the device time in s of an observed reading when the device sends one, else `None`.

- `voltage: float` (attribute)
- `current: float` (attribute)
- `power: float` (attribute)
- `t: float | None` (attribute)

### `Totals`

Charge (C), energy (J) and peak current (A) since boot or `meter.reset_totals()`, over `since` seconds; `charge_mah` and `energy_wh` in the units chargers print.

- `charge: float` (attribute)
- `energy: float` (attribute)
- `peak_current: float` (attribute)
- `since: float` (attribute)
- `mean_current: float` (property): Mean current over `since`, A; 0 for an empty span.
- `mean_power: float` (property): Mean power over `since`, W; 0 for an empty span.
- `charge_mah: float` (property)
- `energy_wh: float` (property)

### `VbusStatus`

State of a VBUS switch: `state` is `"off"`, `"on"`, `"fault"` (latched by the switch; switching on again re-arms it), `"tripped"` (cut by the firmware, `trip_reason` says why), `"time_up"` (off because the time of `power.off_after` ran out) or `"unknown"` (a newer firmware's).

- `state: Literal['off', 'on', 'fault', 'tripped', 'time_up', 'unknown']` (attribute)
- `trip_reason: Literal['over_voltage', 'over_current', 'over_power', 'above_rating', 'hardware_over_current', 'vbus_changed', 'reverse_power', 'unknown'] | None` (attribute): `"over_voltage"`, `"over_current"`, `"over_power"`, `"above_rating"` (VBUS above 22 V), `"hardware_over_current"` (the comparator's cut), `"vbus_changed"` (header only: the computer's VBUS moved over 2 V), `"reverse_power"` (plug only: the device had VBUS above the computer's) when tripped.
- `peak: float | None` (attribute): The current that tripped it (A), from `power.on()` and `power.cycle()` when the meter read it.
- `on: bool` (property): VBUS is switched on.
- `tripped: bool` (property): The firmware cut it (a limit of the mode was exceeded).

### `VbusPulse`

What `power.pulse()` did: the state after it, and the edges as the dongle's timer counted them (FW-32).

- `status: VbusStatus` (attribute)
- `off: float` (attribute): How long the switch's enable was low, s. The DUT sees a longer dropout: the switch's turn-on comes on top.
- `late: float` (attribute): How late the off edge came, s.

### `TargetLevel`

The target's signal level on the plug SBU lines, as `vio.detect()` or the plug UART measured it (FW-109).

- `state: Literal['found', 'silent', 'changing', 'unusual', 'differ', 'below_vio', 'unknown']` (attribute): `"found"`, `"silent"` (nothing holds a line high: no power, or no pull-up), `"changing"` (not steady), `"unusual"` (no standard level), `"differ"` (two levels), `"below_vio"` (the plug UART does not send) or `"unknown"` (a newer firmware's).
- `level: float | None` (attribute): 1.2, 1.8, 2.5 or 3.3 V; `None` when the lines are at none of them.
- `sbu1: float` (attribute): The highest voltage measured on SBU1, V.
- `sbu2: float` (attribute): The highest voltage measured on SBU2, V.
- `text: str` (attribute): The result as one sentence.

### `VbusMode`

How the firmware drives a VBUS switch. Build one with `VbusMode.off()`, `VbusMode.on(max_voltage=5.5)` or `VbusMode.auto(max_voltage, max_current)`; `mode` is `"off"`, `"on"`, `"auto"` or `"unknown"`, the limits in V, A, W where the mode has them.

- `static off() -> VbusMode` (method)
- `static on(max_voltage: float=5.5) -> VbusMode` (method): On while VBUS stays under `max_voltage`.
- `static auto(max_current: float, max_voltage: float=5.5, trip_delay: float=0.0) -> VbusMode` (method): On, cut when VBUS goes over `max_voltage` or the current over `max_current` (A). For `trip_delay` s after each switch-on, 0 to 1, the current is not judged.
- `mode: Literal['off', 'on', 'auto', 'unknown']` (property)
- `max_voltage: float | None` (property)
- `max_current: float | None` (property)
- `max_power: float | None` (property)
- `trip_delay: float | None` (property): How long after a switch-on the current is not judged, s.

### `Deadband`

The meter's change threshold for `watch(on_change=True)`: `voltage` (V) and `current` (A).

Constructor: `Deadband(voltage: float, current: float)`

- `voltage: float` (attribute)
- `current: float` (attribute)

### `UartConfig`

Line settings of a UART: `baud`, `data_bits` (5..9), `parity` (`"none"`, `"odd"`, `"even"`), `stop_bits` (1, 2), `flow` (`"none"`, `"hardware"`, `"software"`, `"high_z"`, `"test"`), `prevent_back_feed`, `io_level` (V, `None`: as it is) and `idle_chars` (RX idle time that ends a chunk, in character times).

Constructor: `UartConfig(baud: int=115200, data_bits: int=8, parity: Parity='none', stop_bits: int=1, flow: Flow='none', prevent_back_feed: bool=False, io_level: float | None=None, idle_chars: int=...)`

- `baud: int` (attribute)
- `data_bits: int` (attribute)
- `parity: Parity` (attribute)
- `stop_bits: int` (attribute)
- `flow: Flow` (attribute)
- `prevent_back_feed: bool` (attribute)
- `io_level: float | None` (attribute)
- `idle_chars: int` (attribute)
- `replace(*, baud: int=..., data_bits: int=..., parity: Parity=..., stop_bits: int=..., flow: Flow=..., prevent_back_feed: bool=..., io_level: float | None=..., idle_chars: int=...) -> UartConfig` (method): A copy with the fields named changed, checked as by the constructor: `pw.settings.uart_plug = pw.settings.uart_plug.replace(baud=921600)`.

### `Power`

Plug VBUS to the DUT (switch U601), as `pw power` drives it. `on`, `off` and `cycle` answer the state the switch ended up in: check `.on` (a trip or a fault is not an exception).

- `on(max_voltage: float=5.5, trip: float | None=None, trip_delay: float=0.0, off_after: float | None=None) -> VbusStatus` (method): Switches VBUS on: `ForceOn` up to `max_voltage` (V), or with `trip` (A) `Auto`, cut above that current. For `trip_delay` s after each switch-on, 0 to 1, the current is not judged, so the input capacitors of the DUT do not trip a low limit. With `off_after` (s, 1 to 86400) the plug goes off by itself after that time, as `power.off_after` sets it; without it a time set earlier goes on. Answers once the firmware has judged the load, about 0.1 s after the delay.
- `off() -> VbusStatus` (method)
- `cycle(off: float=0.5, release_sbu: bool=False, after: float | None=None) -> VbusStatus` (method): Off for `off` s, then back to the mode it was in; `release_sbu` takes the SBU lines to Hi-Z first so nothing on them back-powers the DUT. With `after` the off edge comes that many s after the call, timed by the dongle (firmware with wire w2.2). Answers once VBUS is back and the firmware has judged the load, as `on`.
- `pulse(off: float=0.001, after: float | None=None) -> VbusPulse` (method): A VBUS dropout of `off` s, 10e-6 to 1, `after` s from the call, both edges from the dongle's timer. Answers once VBUS is back, with the edges as the timer counted them.
- `state: VbusStatus` (property): The switch's state now.
- `mode: VbusMode` (attribute): The mode the firmware drives it in.
- `off_after: float | None` (attribute): The time (s) until the plug goes off by itself, `None` for never. Set it to 1 to 86400 s to start or renew it, to `None` to end it. The dongle counts, so the plug also goes off when the program is gone. Then the PD source ends, VBUS goes off, and `state` is `"time_up"`. `off()` and a restart of the dongle end the time.

### `MeterWatch`

The iterator of `meter.watch()`.

- `close() -> None` (method): Stops observing. A loop that waits for the next item ends.

### `Measuring`

The context manager of `meter.measuring()`.

- `result: Totals | None` (property): The totals of the block, once it has ended; `None` before.

### `Meter`

The power meter on the receptacle VBUS: voltage, current to the DUT, power, totals.

- `measure(duration: float) -> Totals` (method): Measures `duration` s of the meter's clock (a multiple of 0.1 s, at least that): zeroes the totals, waits and returns them. `since` is the measured time.
- `measuring() -> Measuring` (method): A measurement of what the `with` block does: `with meter.measuring() as m: ...`, then `m.result`. The totals are zeroed on entry (as `reset_totals()` does) and read on exit.
- `read() -> Reading` (method): One reading, averaged over the meter window.
- `watch(interval: float=0.5, count: int | None=None, on_change: bool=False, samples: bool=False) -> MeterWatch` (method): Readings as an iterator: one every `interval` s, or with `on_change` only when the reading moves beyond the deadband (at most one per `interval`), or with `samples` every ADC sample (~1.4 kHz, in batches at most `interval` old, each with its device time `t`). Stops after `count` readings, or never; `close()` it (or use `with`) to stop early. Ctrl-C works while it waits.
- `totals() -> Totals` (method): Charge, energy and peak current since boot or `reset_totals()`.
- `reset_totals() -> None` (method)
- `temperature() -> float` (method): Board temperature in °C.
- `vbus_plug() -> float` (method): VBUS at the plug, behind the switch, in V: above the receptacle's when the device under test feeds it.
- `record(seconds: float, interval: float=0.1) -> DataFrame` (method): Records `seconds` of readings as a `pandas.DataFrame` (needs the extra `portwright[pandas]`): one row per `interval` s, each the mean over it, or with `interval=0` every ADC sample (~1.4 kHz). Columns: `time` (s, by the dongle's clock, from 0), `voltage` (V), `current` (A), `power` (W). A lost link raises `LinkError`.
- `window: float` (attribute): Averaging window of a reading, in s (1 ms to 1 s); not kept over a reset, `settings.meter_window` is.
- `deadband: Deadband` (attribute): What counts as a change for `watch(on_change=True)`.

### `Usb`

USB data (D+/D-) to the DUT through switch U701, as `pw usb` drives it; VBUS is `power`.

- `connected: bool` (attribute): USB data reaches the DUT.
- `connect() -> bool` (method): Connects USB data; answers `connected` as read back.
- `disconnect() -> bool` (method): Cuts USB data without touching VBUS; answers `connected` as read back.
- `cycle(off: float=0.5, with_power: bool=False, wait_for: str | None=None, timeout: float=5.0) -> float | None` (method): Cuts USB data for `off` s and connects it again, an unplug without touching the cable (CLI-26); `with_power` turns plug VBUS off for the same time too. With `wait_for` (`"1209:0001"`) it then waits up to `timeout` s until the OS lists that device again and answers the seconds it took, raising `Timeout` when it doesn't; without, it answers `None` once data is back.

### `Header`

Header J701: its switched VBUS_SW and relay U101, as `pw header` drives them.

- `relay: bool` (attribute): Relay U101 closed.
- `vbus: VbusStatus` (property): VBUS_SW's state now.
- `vbus_mode: VbusMode` (attribute)
- `vbus_on(max_voltage: float=5.5, trip: float | None=None) -> VbusStatus` (method): Switches VBUS_SW on, as `power.on` does the plug's.
- `vbus_off() -> VbusStatus` (method)

### `Vio`

VIO, the signal level of the plug SBU lines and header H1..H3 (H0 stays 3.3 V), as `pw vio` sets it: 1.2 to 3.3 V, or 0 for off, as after a start unless the setting `vio_at_boot` gives a level.

- `level: float` (attribute): The level in V, 0 while it is off. Setting it returns once VIO is there and applies to every function on SBU and to H1..H3; 0 switches it off. A level outside `range`, or one VIO does not get to, raises `DeviceError`.
- `range: tuple[float, float]` (property): The lowest and highest level this board takes, in V.
- `detect() -> TargetLevel` (method): Measures the level the target holds the plug SBU lines at and sets VIO to it. Without a clear level `level` of the result is `None`, `state` says why, and VIO stays as it was. The target has to be powered. Raises `DeviceError` while a function uses the SBU lines, or I2C or GPIO the header lines H1..H3.
- `target: TargetLevel | None` (property): The last measurement, by `detect()` or by the plug UART before it sends; `None` when there is none.

### `Swd`

SWD for a debugger over CMSIS-DAP, on the plug's SBU lines or header J701, as `pw swd` sets it.

- `port: Literal['plug', 'header']` (attribute): Where the next session starts: `"plug"` (SBU1 / SBU2, the default) or `"header"` (H1 = SWCLK, H2 = SWDIO, H3 = the target's reset). The dongle keeps it. Setting it while a session runs on the other port raises `DeviceError`.
- `clock: float | None` (property): SWCLK of the debugger's session in Hz, `None` without a session.
- `release() -> None` (method): Ends the session and lets go of the lines. On the plug every function on the SBU lines ends.

### `UartPort`

One UART.

- `configure(baud: int=115200, data_bits: int=8, parity: Parity='none', stop_bits: int=1, flow: Flow='none', prevent_back_feed: bool=False, io_level: float | None=None, idle_chars: int=...) -> UartConfig` (method): Sets the line up and answers what was set: the baud rate the divider settled on, the idle time, the IO level.
- `apply(config: UartConfig) -> UartConfig` (method): Like `configure`, with a `UartConfig` (e.g. `settings.uart_plug`).
- `open(baud: int | None=None, framing: str | None=None, log_max: int=1048576) -> Console` (method): Opens the UART as a console that keeps what it receives (`Console`): the plug at `settings.uart_plug`, the header at 115200 8N1, with `baud` and `framing` (`"8N1"`) over that. It keeps the last `log_max` bytes.

### `Console`

A UART kept open as the console of the device under test: it keeps what it receives, and `expect` waits for a line, starting after the line the last `expect` matched, so a line that came before the call is found too.

- `expect(pattern: str | bytes, *, regex: bool=False, fail_on: str | bytes | Iterable[str | bytes] | None=None, timeout: float=30.0) -> str` (method): Waits up to `timeout` s for a received line that contains `pattern` (a regular expression with `regex`) and answers it. A line matching one of `fail_on` first raises `ExpectFailed`; no match in time raises `Timeout`. Patterns are `str`, or `bytes` matched as text; a line's control characters read `\xNN`.
- `send(data: str | bytes) -> None` (method): Sends `data` on TX: `str` as UTF-8, `bytes` as they are.
- `sendline(line: str | bytes, eol: str='\n') -> None` (method): Sends `line` and then `eol`.
- `log: str` (property): What the console received, as text without `\r`: bytes that are not UTF-8 read U+FFFD. The oldest bytes go once it holds more than `log_max` of `open()`: `dropped` counts them.
- `log_bytes: bytes` (property): What the console received, as bytes.
- `dropped: int` (property): Bytes taken off the front of `log` to keep it within `log_max`.
- `lost: int` (property): Bytes received but lost on the way (the dongle's or the host's buffer was full).
- `close() -> None` (method): Closes the UART's streams; `log` stays readable. Closing twice is fine.

### `Uarts`

The UARTs: `plug` on the SBU lines (TX/RX flip by orientation) and `header` on H1/H2.

- `plug: UartPort` (property)
- `header: UartPort` (property)

### `Settings`

Settings kept in flash; a write applies at once where the setting has a live counterpart and persists it. `reset()` takes every setting and the label back to defaults.

- `plug_vbus_at_boot: VbusMode` (attribute): What plug VBUS does at power-on.
- `button_action: ButtonAction` (attribute): What the button does: `"off"`, `"toggle_vbus"`, `"cycle_vbus"`, `"toggle_data"`.
- `meter_window: float` (attribute): The meter's averaging window in s.
- `meter_deadband: Deadband` (attribute)
- `uart_plug: UartConfig` (attribute): The plug UART's line settings at boot.
- `plug_vbus_cut_current: float` (attribute): The current to the device in A at which the hardware cuts plug VBUS, in any mode.
- `vio_at_boot: float` (attribute): VIO after every start in V, 1.2 to 3.3 V; 0: it stays off. `pw.vio` itself does not change now.
- `plug_vbus_reverse_margin: float` (attribute): How far the device may have plug VBUS above the computer's, in V, before plug VBUS is cut, in any mode.
- `reset() -> None` (method): Every setting and the label back to defaults; factory data stays.

### `Leds`

The power and status LEDs.

- `identify(seconds: float=5.0) -> None` (method): Blinks the LEDs for `seconds` so the dongle can be found on a bench.

### `SbuState`

Where the plug SBU lines stand. `function` is `"off"` (Hi-Z), `"uart"`, `"i2c"`, `"gpio"`, `"swd"`, `"usb"` or `"unknown"`.

- `function: Literal['off', 'uart', 'i2c', 'gpio', 'swd', 'usb', 'unknown']` (attribute)
- `uart_owner: Literal['wireweaver', 'acm', 'unknown'] | None` (attribute): Who has the plug UART: `"wireweaver"` (this API) or `"acm"` (the serial port of the computer); `None` while another function has the lines.
- `level: float` (attribute): Signal level of the lines in V, 0 while VIO is off.
- `pullups: bool` (attribute): The pull-ups are asked for.

### `Sbu`

The plug SBU lines, as `pw sbu` shows them: one function (UART, I2C, GPIO, SWD, USB) has them at a time.

- `state: SbuState` (property): What has the lines, their level and pull-ups.
- `pullups: bool` (attribute): The pull-ups of both lines to VIO, for an I2C bus without its own.
- `release() -> None` (method): Takes both lines to Hi-Z, whatever had them: a UART, an SWD session.
- `route_usb(enabled: bool=True) -> None` (method): Routes port 4 of the USB hub to the lines, or with `False` takes it off (variant Plus).

### `Gpio`

The general-purpose pins: `plug.sbu1`, `plug.sbu2`, `header.h0` to `header.h3`.

- `plug: PlugPins` (property): The plug SBU lines as pins, at the level of VIO.
- `header: HeaderPins` (property): The header lines as pins: H1 to H3 at the level of VIO, H0 at 3.3 V.

### `PlugPins`

The pins of the plug: `sbu1` and `sbu2`.

- `sbu1: Pin` (property)
- `sbu2: Pin` (property)

### `HeaderPins`

The pins of the header: `h0` to `h3`. H1 and H2 are the header UART and I2C bus too.

- `h0: Pin` (property)
- `h1: Pin` (property)
- `h2: Pin` (property)
- `h3: Pin` (property)

### `Pin`

One pin. It keeps its mode when the script ends: set `mode` to `"off"` to let go of it.

- `name: str` (property): `"sbu1"`, `"h0"`, ...
- `mode: str` (attribute): `"input"`, `"output"`, `"open-drain"`, `"off"` (let go of) or `"alternate"` (a UART or I2C has it). It is set to one of the first four, or to `"input-pullup"` or `"input-pulldown"`, which set `pull` too.
- `set_mode(mode: PinMode, value: bool | None=None) -> None` (method): Sets `mode`: what an assignment does, as a call that asyncio can await. An output starts at `value`, or without one at the level it drove last.
- `pull: str` (attribute): The pin's own pull resistor: `"none"`, `"up"` or `"down"`.
- `value: bool` (attribute): The level on the line, `True` for high, in any mode. Setting it drives the line: an open-drain output stays one, any other pin becomes an `"output"`. Power the device under test first, or the pin feeds it.
- `toggle() -> None` (method): Flips an output. A pin in another mode is left alone and raises `Error`.
- `events(edge: Literal['rising', 'falling', 'both']='both') -> PinEvents` (method): Each edge on the pin from now on, as an iterator of `PinEvent`: `edge` is `"rising"`, `"falling"` or `"both"`. The dongle stamps the edges itself, in any mode but `"off"`; an output gives its own. It runs until `close()` or the end of its `with` block. A pin set to `"off"` or taken by another function, and a lost link, raise `LinkError`. Ctrl-C works while it waits.

### `PinEvent`

An edge on a pin. `kind` is `"rising"`, `"falling"` or `"lost"`: edges that came faster than the dongle takes them, at least `count` before the next one.

- `kind: Literal['rising', 'falling', 'lost']` (attribute)
- `t: float | None` (attribute): Device time in s, exact to the µs; `None` of `"lost"`. It counts from the dongle's start, or from a later turn of its 71.6 min clock if it ran longer than that before `events()`.
- `count: int` (attribute): Edges this one stands for: 1, or the least number of `"lost"` ones.

### `PinEvents`

The iterator of `pin.events()`.

- `close() -> None` (method): Stops observing. A loop that waits for the next item ends.

### `I2c`

The I2C buses, the dongle as master: `plug()` on the SBU lines, `header()` on H1 (SCL) and H2 (SDA).

- `plug(pullups: bool | None=None, speed: int=100000) -> I2cBus` (method): The bus on the plug SBU lines. `speed` is the SCL frequency in Hz (10 000 to 400 000). `pullups` switches the dongle's pull-ups on or off with each transfer, and they stay so (`sbu.pullups`); `None` leaves them alone. Set `vio.level` first.
- `header(speed: int=100000) -> I2cBus` (method): The bus on H1 and H2, with pull-ups on the board. `speed` is the SCL frequency in Hz (10 000 to 400 000).

### `I2cBus`

An I2C bus. Each call takes the lines, does its transfer and gives them back, so nothing is left to close. A device that does not answer raises `DeviceError`.

- `scan() -> builtins.list[int]` (method): The 7-bit addresses that answer.
- `read(address: int, length: int) -> bytes` (method): Reads `length` bytes from the device at `address`, at most 512.
- `write(address: int, data: bytes) -> None` (method): Writes `data`, 1 to 512 bytes, to the device at `address`.
- `write_read(address: int, data: bytes, length: int) -> bytes` (method): Writes `data`, 1 to 64 bytes, then after a repeated start reads `length` bytes: with a register's number as `data`, most devices answer the registers from it on.
- `read_reg(address: int, reg: int) -> int` (method): The byte in register `reg` of the device at `address`, as a number.
- `write_reg(address: int, reg: int, value: int) -> None` (method): Writes the byte `value` to register `reg` of the device at `address`.

### `CanFrame`

A CAN frame. `str()` gives it as `candump` and `cansend` write it, and `parse()` reads that.

Constructor: `CanFrame(id: int, data: bytes=b'', *, extended: bool=False, fd: bool=False, brs: bool=False, remote: bool=False, length: int=0)`

- `static parse(text: str) -> CanFrame` (method): Reads a frame as `cansend` takes it: `"123#DEADBEEF"`, `"18FF0001#R4"`, `"123##1AABB"` (CAN FD).
- `id: int` (property)
- `extended: bool` (property): The ID has 29 bits.
- `data: bytes` (property)
- `length: int` (property): Data bytes, or the bytes a remote frame asks for.
- `remote: bool` (property)
- `fd: bool` (property)
- `brs: bool` (property): The data phase of an FD frame ran at the data bit rate.
- `esi: bool` (property): The sender of an FD frame was error passive.
- `t: float | None` (property): Device time a frame was received at, in s; `None` for one that was not received.

### `CanSent`

What became of the frames given to a `CanBus`.

- `acknowledged: int` (attribute): Acknowledged by another node, or sent in loopback.
- `failed: int` (attribute): The one attempt of a `one_shot` port failed.
- `aborted: int` (attribute): Dropped by `abort()`, or by opening or closing the port.
- `rejected: int` (attribute): The port could not send them, as it only listens.
- `unknown: int` (attribute): The answer whether they were sent was lost.
- `waiting: int` (attribute): Not done yet.

### `CanState`

What a CAN port does now. A closed port has no rates.

- `mode: str` (attribute): `"closed"`, `"normal"`, `"listen-only"`, `"internal-loopback"` or `"external-loopback"`: the mode in effect.
- `bitrate: int | None` (attribute): bit/s.
- `sample_point: float | None` (attribute): Percent of the bit, as the port really samples.
- `data_bitrate: int | None` (attribute): bit/s of the data phase, `None` for classic CAN.
- `data_sample_point: float | None` (attribute): Percent of the bit, as the port really samples.
- `bus: str` (attribute): `"stopped"`, `"active"`, `"warning"`, `"passive"` or `"bus-off"`.
- `tx_errors: int` (attribute): The transmit error counter.
- `rx_errors: int` (attribute): The receive error counter.
- `last_error: str | None` (attribute): The last error seen on the bus since `state` was read before.
- `silenced: str | None` (attribute): Why the port only listens although it was opened to send.

### `CanBus`

A CAN port on the bus. One call may wait in `recv` while others send. Iterating gives each received frame.

- `send(frame: CanFrame | str, timeout: float=1.0) -> None` (method): Queues `frame`, a `CanFrame` or its text as `cansend` takes it. While the dongle's queue is full it waits up to `timeout` s, then raises `Timeout`. `flush` says whether the frames were sent.
- `flush(timeout: float=1.0) -> CanSent` (method): Waits until every frame given to `send` is done on the bus and answers what became of them. It ends early when none was done for `timeout` s: nobody acknowledges, and `waiting` counts what is left.
- `recv(timeout: float | None=None) -> CanFrame | None` (method): The next received frame, `None` when none came within `timeout` s. Without `timeout` it waits for ever.
- `lost: int` (property): Received frames that never came here: a queue in the dongle was full.
- `port: CanPort` (property): The port this bus is on.
- `close() -> None` (method): Ends the streams. The port stays on the bus, acknowledging frames, until `port.close()`.

### `CanPort`

A CAN port: `can.plug` or `can.header`.

- `open(bitrate: int=500000, *, data_bitrate: int | None=None, sample_point: float=80.0, data_sample_point: float=80.0, mode: CanMode='normal', one_shot: bool=False, recovery: float | None=0.1, filters: builtins.list[str] | None=None) -> CanBus` (method): Puts the port on the bus and answers a `CanBus` to send and receive with. `bitrate` in bit/s; `data_bitrate` makes it CAN FD. Sample points in percent of the bit. `mode` is `"normal"`, `"listen-only"`, `"internal-loopback"` or `"external-loopback"`. `one_shot` sends each frame once, acknowledged or not. `recovery` is how long after a bus-off the port goes back on the bus, in s; `None` leaves it off until `recover()`. `filters` as in `set_filters`.
- `close() -> None` (method): Takes the port off the bus and gives its pins back.
- `state: CanState` (property): The rates in use, the error state and the error counters.
- `set_filters(filters: builtins.list[str]) -> None` (method): Accepts only the frames that match one of `filters`, every frame when there is none: `"123"` (one ID), `"120:7F0"` (ID and mask) or `"100-1FF"` (a range). 3 hex digits are a standard ID, 8 an extended one.
- `recover() -> None` (method): Goes back on the bus after a bus-off, now.
- `abort() -> int` (method): Drops the frames that wait to be sent and answers how many.

### `CanPorts`

The CAN ports, both at logic level: a bus needs a transceiver.

- `plug: CanPort` (property): CAN on the SBU lines of the plug: SBU1 receives, SBU2 sends. It needs VIO.
- `header: CanPort` (property): CAN on the header: H0 sends, at 3.3 V only, H3 receives.

### `AdcChannel`

An analog channel. `unit` is that of its samples: `"V"`, `"A"` or `"°C"`.

- `index: int` (attribute)
- `name: str` (attribute)
- `unit: str` (attribute)
- `bits: int` (attribute): Resolution of the converter in bits.
- `calibrated: bool` (attribute): Calibrated on this dongle, or nominal only.

### `AdcSample`

One sample of an analog channel: `value` in `unit` (`"V"`, `"A"` or `"°C"`).

- `channel: str` (attribute): The channel's name.
- `value: float` (attribute)
- `unit: str` (attribute)
- `raw: int` (attribute): The converter's code.
- `t: float` (attribute): Device time of the sample in s.

### `Adc`

The analog channels, as `pw adc` reads them: VBUS, current, supply, temperature, SBU lines, H0.

- `channels() -> builtins.list[AdcChannel]` (method): The channels of this dongle, in the order of their index.
- `read(channel: str | int) -> AdcSample` (method): Samples `channel`, a name (`"vbus_in"`, `"h0"`) or an index. A line another function has is not sampled, and `"sbu1"` and `"sbu2"` need VIO: both raise `DeviceError`.

### `PdContract`

What a sink asked the source for and got.

- `object_position: int` (attribute): Which of the offers the sink chose, from 1.
- `voltage: float` (attribute): In V.
- `operating_current: float` (attribute): Current the sink said it draws, in A.
- `max_current: float` (attribute): Most the sink may draw, in A.

### `PdState`

Where the PD source stands. `state` is `"off"`, `"unattached"` (waits for a sink), `"attached"` (negotiates), `"contract"`, `"no-pd"` (a sink without PD, at 5 V), `"failed"` (VBUS off until the sink detaches) or `"unknown"`.

- `state: Literal['off', 'unattached', 'attached', 'contract', 'no-pd', 'failed', 'unknown']` (attribute)
- `cc: Literal['CC1', 'CC2', 'unknown'] | None` (attribute): The CC line the cable connects, `"CC1"` or `"CC2"`; `None` without a sink.
- `contract: PdContract | None` (attribute): The contract in the state `"contract"`, else `None`.

### `PdOffer`

What the PD source offers: 5 V at `max_current`.

- `max_current: float` (attribute): In A.
- `sender_response: float | None` (attribute): The time the sink has to answer, in s, where it is not the 30 ms of the default.

### `ChargerOffer`

One supply a charger offers.

- `position: int` (attribute): Its number in the charger's list, from 1.
- `kind: Literal['fixed', 'PPS', 'AVS', 'variable', 'battery', 'EPR AVS', 'unused', 'unknown']` (attribute): `"fixed"`, `"PPS"`, `"AVS"`, `"variable"`, `"battery"`, `"EPR AVS"`, `"unused"` or `"unknown"`.
- `min_voltage: float | None` (attribute): The lowest voltage, in V: the same as `max_voltage` for a fixed supply. `None` where the kind is not known.
- `max_voltage: float | None` (attribute): The highest voltage, in V.
- `max_current: float | None` (attribute): The most current, in A. `None` for a battery, which gives a power.
- `max_power: float | None` (attribute): The most power, in W.

### `Charger`

A charger on the plug and what it offers.

- `type_c_current: float | None` (attribute): The current it announces for a device without PD, in A: 0.5, 1.5 or 3.0. `None` where it announces none.
- `voltage: float` (attribute): The highest plug VBUS while it was connected, in V.
- `revision: int | None` (attribute): The major revision of USB PD it speaks, `None` for a charger without PD.
- `epr_capable: bool` (attribute): It has offers above 20 V too (EPR). They are not in `offers`.
- `end: Literal['contract', 'no-pd', 'refused', 'no-fit', 'no-answer', 'disconnected', 'over-voltage', 'unknown']` (attribute): How the exchange ended: `"contract"`, `"no-pd"`, `"refused"`, `"no-fit"`, `"no-answer"`, `"disconnected"`, `"over-voltage"` or `"unknown"`.
- `offers: builtins.list[ChargerOffer]` (attribute): Empty for a charger without PD.

### `Cc`

The pull that the device under test has on the plug's CC line. Portwright sees it only while it has a pull of its own there: while it gives the plug VBUS, runs as a PD source, has an SWD session on the plug, reads a charger, or is powered from the plug.

- `line: Literal['CC1', 'CC2', 'unknown']` (attribute): The plug's line with the pull: `"CC1"`, the only one Portwright looks at, or `"unknown"` without a pull. It does not say which way round the plug is.
- `pull: Literal['open', 'Rd', 'Ra', 'Rp', 'unknown']` (attribute): Its pull: `"Rd"` (a sink), `"Ra"` (a cable's chip or an audio adapter), `"Rp"` (a source), `"open"` (nothing, or a device with the same pull as Portwright: another source while Portwright gives VBUS), or `"unknown"` while Portwright has no pull of its own, as with plug VBUS off and no charger.

### `Pd`

USB PD on the plug, as `pw pd` drives it: the dongle as a 5 V source, and what the CC lines show.

- `source_on(max_current: float=0.5, sender_response: float | None=None) -> PdState` (method): Starts the source: Rp on the CC lines, and 5 V at up to `max_current` (0.1 to 3 A) once a sink attaches. An offer above what the computer side gives is refused. `sender_response` (0.024 to 1 s) gives a slow sink more time to answer than the specification does. While the source runs, `power` cannot switch VBUS. Answers the state right after.
- `source_off() -> None` (method): Stops the source: CC open, plug VBUS off.
- `caps(wait: float=10.0) -> Charger` (method): Reads what the charger on the plug offers. The dongle's plug goes into the charger's port, and the computer stays connected to the receptacle. Waits up to `wait` (1 to 60 s) for the charger, asks it for 5 V at 100 mA, and lets go again. Refused while plug VBUS is on. Until the charger's VBUS is gone, `power` cannot switch VBUS on.
- `source: PdOffer | None` (property): What the source offers, `None` while it is off.
- `state: PdState` (property): Where the source stands, with the contract once there is one.
- `cc: Cc` (property): The pull that the device under test has on the plug's CC line, `"unknown"` while Portwright has none there.

### `Button`

The push button. The presses are counted by the dongle, so none is missed between two reads.

- `pressed: bool` (attribute)
- `presses: int` (attribute): Presses since the dongle started.
- `last_held: float` (attribute): How long the last press was held, in s; 0 before the first release.

### `InputEvent`

An edge of the button or the slide switch, or what a press did. `kind` is `"pressed"`, `"released"`, `"switched"`, `"acted"` (the action of `settings.button_action`), `"lost"` (events that did not arrive, `count` says how many) or `"unknown"` (a newer firmware's).

- `kind: Literal['pressed', 'released', 'switched', 'acted', 'lost', 'unknown']` (attribute)
- `t: float | None` (attribute): Device time in s, `None` when the dongle sends none. It counts from the dongle's start, or from a later turn of its 71.6 min clock if it ran longer than that before `events()`.
- `held: float | None` (attribute): How long the button was held, in s, of `"released"`.
- `to: Literal['A', 'B'] | None` (attribute): The position the switch moved to, `"A"` or `"B"`, of `"switched"`.
- `action: ButtonAction | None` (attribute): What the press did, a value of `settings.button_action`, of `"acted"`.
- `refusal: str | None` (attribute): Why the dongle refused the action, `None` when it was done, of `"acted"`.
- `count: int` (attribute): Events this one stands for: 1, or the number of `"lost"` ones.

### `InputEvents`

The iterator of `inputs.events()`.

- `close() -> None` (method): Stops observing. A loop that waits for the next item ends.

### `Inputs`

The push button and the slide switch of the dongle, as `pw input` shows them.

- `button: Button` (property): The push button. While the dongle can't tell, right after its start, it raises `DeviceError` of the kind `"timeout"`.
- `switch: Literal['A', 'B']` (property): The slide switch, `"A"` or `"B"`. While the dongle can't tell it raises as `button` does; it reads the switch only with the button released.
- `events() -> InputEvents` (method): Each press, release and move of the switch from now on, as an iterator of `InputEvent`. It runs until `close()`, the end of its `with` block or a lost link, which raises `LinkError`. Ctrl-C works while it waits.

### `Dongle`

A connected Portwright: the levels as attributes (`power`, `meter`, `usb`, `header`, `vio`, `uart`, `sbu`, `gpio`, `i2c`, `can`, `adc`, `pd`, `inputs`, `settings`, `leds`). Closes on `close()`, at the end of a `with` block, or when garbage-collected.

- `entry: DeviceInfo` (property): Where it was found: serial, USB path, label as listed.
- `serial: str` (property): The USB serial number (the chip UID in hex).
- `info() -> Info` (method): Variant, board, firmware, UID, label and last reset in one read.
- `firmware_version: str | None` (property): Firmware name and version, e.g. `"portwright 0.20.27"`; `None` when the firmware doesn't report it.
- `label: str` (attribute): The user label kept on the dongle (at most 32 bytes); `open("label")` finds it by this.
- `orientation: Orientation` (attribute): The cable orientation of the plug SBU lines (`"auto"`, `"normal"`, `"swapped"`), which the plug UART's TX and RX follow. It takes effect when a port opens; `"auto"` reads the lines' idle levels then.
- `power: Power` (property): Plug VBUS to the DUT (switch U601).
- `meter: Meter` (property): The power meter on the receptacle VBUS.
- `usb: Usb` (property): USB data (D+/D-) to the DUT (switch U701).
- `header: Header` (property): Header J701: its switched VBUS_SW and the relay.
- `vio: Vio` (property): VIO, the signal level of the SBU lines and header H1..H3.
- `swd: Swd` (property): SWD for a debugger: on the plug or the header, its clock, its release.
- `uart: Uarts` (property): The UARTs: `uart.plug` (SBU) and `uart.header` (H1/H2).
- `sbu: Sbu` (property): The plug SBU lines: what has them, their level and pull-ups.
- `gpio: Gpio` (property): The general-purpose pins: `gpio.plug.sbu1`, `sbu2` and `gpio.header.h0` to `h3`.
- `i2c: I2c` (property): The I2C buses, the dongle as master: `i2c.plug()` on the SBU lines and `i2c.header()` on the header.
- `can: CanPorts` (property): The CAN ports: `can.plug` (SBU) and `can.header` (H0, H3). The standard firmware raises `Unimplemented`.
- `adc: Adc` (property): The analog channels.
- `pd: Pd` (property): USB PD on the plug: what it sees on CC, and the dongle as a source.
- `inputs: Inputs` (property): The button and the switch of the dongle.
- `settings: Settings` (property): Settings kept in flash.
- `leds: Leds` (property): The LEDs.
- `close() -> None` (method): Closes the link; the object can't be used afterwards. Closing twice is fine.
