---
level: advanced
icon: lucide/package
---

# The Rust library

The crate `portwright_core` is the library behind `pw`, the Python package, and the graphical app. A Rust program that
uses it reaches every part of the [[dongle]] that the firmware has. The Python package does not cover some of these
parts yet: the USB PD source, the general-purpose pins, I2C, the analog inputs, and SWD. This page shows how to add the
crate, how its calls are shaped, and how to test a program without a dongle.

## Adding the crate

The crate is not on crates.io yet. Add it from the repository, together with tokio, the async runtime that it
runs on, and anyhow for the example's errors:

```console
$ cargo add --git https://github.com/vhrdtech/portwright portwright-core
$ cargo add tokio --features macros,rt
$ cargo add anyhow
```

The crate is called `portwright-core` in `Cargo.toml` and `portwright_core` in Rust code. Its version is the version
of `pw` in the same repository.

## How the calls are shaped

A `Dongle` is one open connection. It has one method per part of the [[dongle]], which the library calls a level:
`plug()`, `meter()`, `header()`, `device()`, `leds()`, `hub()`, `swd()`, `adc()`, and `uart(side)`, `i2c(side)`, and
`gpio(side)` for the plug's or the header's side. Each level has an async method per item of the firmware's API. For
example, `dongle.plug().vbus().await` reads the state of the [[plug]]'s VBUS.

<figure class="vz-figure" id="fig:core-layers" markdown="0">
--8<-- "docs/figures/core_layers.svg"
<figcaption>Every program calls the same library. With the feature <code>mock</code>, the library also serves a
simulated dongle.</figcaption>
</figure>

Every call returns `portwright_core::Result`. The values are the firmware's own types from `portwright_core::api`,
with units: a voltage is a `Volt`, and `to_f64()` gives it in volts. The module `portwright_core::vbus` builds the
VBUS modes from plain numbers. For example, `vbus::auto(5.5, 1.0)` is the Auto mode with 5.5 V and 1 A, the mode that
`pw power on --trip 1A` sets.

## A first program

This program does what the Python example on the page [Python in full](python_in_full.md) does. It looks for a trip
current that lets a board start, then reads the inrush peak from the totals:

```rust title="examples/trip_finder.rs"
--8<-- "portwright-core/examples/trip_finder.rs:run"
```

The function `readings` observes the meter. An observer is a subscription: the [[dongle]] sends a new value every
`interval`, and `recv_event()` waits for the next event. The observer stops when the program drops it. Besides an
update, an observer gives these events:

| Event | Means |
|---|---|
| `Update` | A new value |
| `Disconnected` | The USB link went down. |
| `Resumed` | The link is back, and the updates go on. |
| `Dropped` | The program read too slowly, and the host lost some updates. |
| `Ended` | The dongle ended the subscription. |

The function `main` opens the dongle and prints the result:

```rust title="examples/trip_finder.rs"
--8<-- "portwright-core/examples/trip_finder.rs:main"
```

`Dongle::open(None)` opens the only connected [[dongle]]. A command-line argument parses into a `Selector`, which picks
a dongle the same way as `pw --device`. The function `portwright_core::device::list()` lists the dongles without opening
them. With the board from the page [Trip limits and higher voltages](pd_limits.md) on the [[plug]], the program prints:

```console
--8<-- "docs/generated/advanced/rust_library/trip_finder.txt"
```

## Errors

A `portwright_core::Error` names what went wrong, in the same categories as the [[exit code]] of `pw`:

| Variant | When |
|---|---|
| `NoDevice` | No dongle matches the selector, or more than one does. |
| `Device` | The dongle refused the call. `device_kind()` gives the category, such as `WrongState` or `InUse`. |
| `Unimplemented` | The firmware does not have this item yet. `is_unimplemented()` checks for it. |
| `Timeout` | The dongle did not answer in time. |
| `Incompatible` | The firmware connects, but lacks or changed what was asked for. |
| `Mismatch` | The firmware is too old or too new to connect. The `Mismatch` says which side is older and what to update. |
| `Link` | The USB link failed, or the dongle was unplugged. |

An observer's `recv_event()` returns an error of the WireWeaver client instead, the protocol library under
`portwright_core`. The example therefore returns `anyhow::Result`, which takes both.

## Testing without a dongle

With the feature `mock`, the crate includes a simulated [[dongle]], `portwright_core::mock::MockDevice`. It runs in the
same process and serves the same API as the firmware. `MockDevice::start_scene()` puts a device on its [[plug]]: a
phone, a booting board, or an I2C sensor. Add the crate a second time as a development dependency with the feature:

```console
$ cargo add --dev --git https://github.com/vhrdtech/portwright portwright-core --features mock
```

The trait `portwright_core::mock::MockDeviceExt` adds `open()`, which connects a `Dongle` to the mock. A program that
talks to `portwright_api` without `portwright-core` uses the crate `portwright_mock` alone.

The output of the program on this page comes from this test, which runs the same function against the booting board:

```rust
--8<-- "portwright_bench/tests/it/book_advanced.rs:mock"
```

The scene's clock is simulated. It moves while a program observes the meter, and when the test calls
`mock.advance(duration)`. The method `mock.set_host_vbus(volts)` sets the computer's VBUS, so a test can check what a
program does after an over-voltage trip.

## Several programs on one dongle

A program tells the [[dongle]] what kind of program it is, with `portwright_core::set_client_kind()` before it opens a
dongle. A command-line tool such as `pw` is `ClientKind::Cli`, and a program that runs for hours is
`ClientKind::Service`. The kind decides which program gives the dongle up when another program asks for it. A
command-line tool hands it to the local WireWeaver server, so both programs can use it at the same time.

## Try it: Many clients at once

The lab [Many clients at once](https://github.com/vhrdtech/portwright/tree/main/labs/many-clients) uses one Portwright
from two `pw` commands, Python, and a network client at the same time.
