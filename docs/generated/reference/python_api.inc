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

### `Info`

`Dongle.info()`: the device contract in one read. What the firmware doesn't report yet is `None`.

- `variant: str` (attribute): Board variant from the hub: `"Main"`, `"Plus"` or `"Unknown"`.
- `firmware: str | None` (attribute): `"portwright 0.20.27"`.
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

State of a VBUS switch: `state` is `"off"`, `"on"`, `"fault"` (latched by the switch; switching on again re-arms it), `"tripped"` (cut by the firmware, `trip_reason` says why) or `"unknown"` (a newer firmware's).

- `state: Literal['off', 'on', 'fault', 'tripped', 'unknown']` (attribute)
- `trip_reason: Literal['over_voltage', 'over_current', 'over_power', 'above_rating', 'hardware_over_current', 'vbus_changed', 'unknown'] | None` (attribute): `"over_voltage"`, `"over_current"`, `"over_power"`, `"above_rating"` (VBUS above 22 V), `"hardware_over_current"` (the comparator's cut), `"vbus_changed"` (header only: the computer's VBUS moved over 2 V) when tripped.
- `on: bool` (property): VBUS is switched on.
- `tripped: bool` (property): The firmware cut it (a limit of the mode was exceeded).

### `VbusPulse`

What `power.pulse()` did: the state after it, and the edges as the dongle's timer counted them (FW-32).

- `status: VbusStatus` (attribute)
- `off: float` (attribute): How long the switch's enable was low, s. The DUT sees a longer dropout: the switch's turn-on comes on top.
- `late: float` (attribute): How late the off edge came, s.

### `VbusMode`

How the firmware drives a VBUS switch. Build one with `VbusMode.off()`, `VbusMode.on(max_voltage=5.5)` or `VbusMode.auto(max_voltage, max_current)`; `mode` is `"off"`, `"on"`, `"auto"` or `"unknown"`, the limits in V, A, W where the mode has them.

- `static off() -> VbusMode` (method)
- `static on(max_voltage: float=5.5) -> VbusMode` (method): On while VBUS stays under `max_voltage`.
- `static auto(max_current: float, max_voltage: float=5.5) -> VbusMode` (method): On, cut when VBUS goes over `max_voltage` or the current over `max_current` (A).
- `mode: Literal['off', 'on', 'auto', 'unknown']` (property)
- `max_voltage: float | None` (property)
- `max_current: float | None` (property)
- `max_power: float | None` (property)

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

- `on(max_voltage: float=5.5, trip: float | None=None) -> VbusStatus` (method): Switches VBUS on: `ForceOn` up to `max_voltage` (V), or with `trip` (A) `Auto`, cut above that current.
- `off() -> VbusStatus` (method)
- `cycle(off: float=0.5, release_sbu: bool=False, after: float | None=None) -> VbusStatus` (method): Off for `off` s, then back to the mode it was in; `release_sbu` takes the SBU lines to Hi-Z first so nothing on them back-powers the DUT. With `after` the off edge comes that many s after the call, timed by the dongle (firmware with wire w2.2). Answers once VBUS is back.
- `pulse(off: float=0.001, after: float | None=None) -> VbusPulse` (method): A VBUS dropout of `off` s, 10e-6 to 1, `after` s from the call, both edges from the dongle's timer. Answers once VBUS is back, with the edges as the timer counted them.
- `state: VbusStatus` (property): The switch's state now.
- `mode: VbusMode` (attribute): The mode the firmware drives it in.

### `MeterWatch`

The iterator of `meter.watch()`.

- `close() -> None` (method): Stops observing.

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
- `window: float` (attribute): Averaging window of a reading, in s (1 ms to 1 s); not kept over a reset, `settings.meter_window` is.
- `deadband: Deadband` (attribute): What counts as a change for `watch(on_change=True)`.

### `Usb`

USB data (D+/D-) to the DUT through switch U701, as `pw usb` drives it; VBUS is `power`.

- `connected: bool` (attribute): USB data reaches the DUT.
- `connect() -> bool` (method): Connects USB data; answers `connected` as read back.
- `disconnect() -> bool` (method): Cuts USB data without touching VBUS; answers `connected` as read back.
- `cycle(off: float=0.5, with_power: bool=False, wait_for: str | None=None, timeout: float=5.0) -> float | None` (method): Cuts USB data for `off` s and connects it again, an unplug without touching the cable (CLI-26); `with_power` turns plug VBUS off for the same time too. With `wait_for` (`"1209:0001"`) it then waits up to `timeout` s until the OS lists that device again and answers the seconds it took, raising `Timeout` when it doesn't; without, it answers `None` once data is back.

### `Header`

Header J101: its switched VBUS_SW and relay U101, as `pw header` drives them.

- `relay: bool` (attribute): Relay U101 closed.
- `vbus: VbusStatus` (property): VBUS_SW's state now.
- `vbus_mode: VbusMode` (attribute)
- `vbus_on(max_voltage: float=5.5, trip: float | None=None) -> VbusStatus` (method): Switches VBUS_SW on, as `power.on` does the plug's.
- `vbus_off() -> VbusStatus` (method)

### `Vio`

VIO, the signal level of the plug SBU lines and header H1..H3 (H0 stays 3.3 V), as `pw vio` sets it: 1.2 to 3.3 V, or 0 for off, as after a start.

- `level: float` (attribute): The level in V, 0 while it is off. Setting it returns once VIO is there and applies to every function on SBU and to H1..H3; 0 switches it off. A level outside `range`, or one VIO does not get to, raises `DeviceError`.
- `range: tuple[float, float]` (property): The lowest and highest level this board takes, in V.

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
- `reset() -> None` (method): Every setting and the label back to defaults; factory data stays.

### `Leds`

The power and status LEDs.

- `identify(seconds: float=5.0) -> None` (method): Blinks the LEDs for `seconds` so the dongle can be found on a bench.

### `Dongle`

A connected Portwright: the levels as attributes (`power`, `meter`, `usb`, `header`, `uart`, `settings`, `leds`). Closes on `close()`, at the end of a `with` block, or when garbage-collected.

- `entry: DeviceInfo` (property): Where it was found: serial, USB path, label as listed.
- `serial: str` (property): The USB serial number (the chip UID in hex).
- `info() -> Info` (method): Variant, board, firmware, UID, label and last reset in one read.
- `firmware_version: str | None` (property): Firmware name and version, e.g. `"portwright 0.20.27"`; `None` when the firmware doesn't report it.
- `label: str` (attribute): The user label kept on the dongle (at most 32 bytes); `open("label")` finds it by this.
- `orientation: Orientation` (attribute): The cable orientation of the plug SBU lines (`"auto"`, `"normal"`, `"swapped"`), which the plug UART's TX and RX follow. It takes effect when a port opens; `"auto"` reads the lines' idle levels then.
- `power: Power` (property): Plug VBUS to the DUT (switch U601).
- `meter: Meter` (property): The power meter on the receptacle VBUS.
- `usb: Usb` (property): USB data (D+/D-) to the DUT (switch U701).
- `header: Header` (property): Header J101: its switched VBUS_SW and the relay.
- `vio: Vio` (property): VIO, the signal level of the SBU lines and header H1..H3.
- `uart: Uarts` (property): The UARTs: `uart.plug` (SBU) and `uart.header` (H1/H2).
- `settings: Settings` (property): Settings kept in flash.
- `leds: Leds` (property): The LEDs.
- `close() -> None` (method): Closes the link; the object can't be used afterwards. Closing twice is fine.
