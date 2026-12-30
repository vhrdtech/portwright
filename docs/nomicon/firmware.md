---
level: nomicon
icon: lucide/cpu
---

# Inside the firmware

Portwright's firmware is a Rust program for its microcontroller, an STM32G0B1 with an Arm Cortex-M0+ core at 64 MHz. It
switches and measures power, runs the buses on the [[plug]] and the header, and answers `pw` over USB. This page
explains how the firmware starts and which tasks it runs, in what order they get the processor, and how it serves the
API that `pw` calls. The sources are in `fw/portwright/` of the repository.

## Async tasks on one core

The firmware is built on Embassy, a framework for async Rust on microcontrollers. Each job of the firmware is a task. A
task is an async function that runs until it waits for something, such as a timer, an interrupt, or a message from
another task. While a task waits, an executor runs the next task that is ready. An executor is the loop that picks the
tasks; when no task is ready, it puts the core to sleep until an interrupt arrives.

A task gives up the core only at an `.await`. So a task that computes for a long time without waiting holds up every
other task on its executor. This is why work that must never be late runs at a higher priority, as the next section
shows.

## Three levels of priority

The firmware runs its work at three levels. A higher level interrupts a lower one at any moment:

<figure class="vz-figure" id="fig:firmware-tasks" markdown="0">
--8<-- "docs/figures/firmware_tasks.svg"
<figcaption>Interrupt handlers come first, then the PD task on its own executor, then every other task. The server
task serves the API levels on the right.</figcaption>
</figure>

| Level | What runs there | Why there |
|---|---|---|
| Priority 0 | Interrupt handlers of USB, UCPD, DMA, the time driver, and the timer `TIM2` | These must answer the hardware within microseconds. |
| Priority 1 | `pd_task`, on an interrupt executor of its own | PD messages have strict deadlines for their answers. |
| Thread mode | Every other task | Their work can wait a few milliseconds. |

UCPD is the microcontroller's PD hardware. The PD task runs on an interrupt executor: an executor that runs inside an
otherwise unused interrupt, so a task in thread mode cannot hold it up. The timer `TIM2` times the edges of
`pw power pulse` and `pw power cycle`. Its interrupt sets the switch's enable pin and nothing else, so an edge comes at
most a few microseconds late.

## How the firmware starts

A start begins in the boot page, a program of its own in the first 2 KiB of the flash (`fw/boot_page`). It decides
between the firmware and the ROM bootloader:

- It checks whether the last start asked for the ROM bootloader.
- It checks the header in front of the firmware. After a power-on, it also checks the whole firmware against the
  checksum in the header, which takes up to 40 ms. A later start skips this and takes less than 0.1 ms.
- It counts the starts that did not reach a healthy state.
- It starts the watchdog, a timer that resets the microcontroller unless the firmware resets the timer in time.

Every fault in the boot page ends in the ROM bootloader. The decision is a function in the crate `portwright_boot`, and
the tests run the built program on an emulated processor.

The firmware's `main` function runs next, before any task exists. It saves the state of the pins as the reset left
them. Then it starts the thread-mode executor with one task, `boot`. This task brings the rest of the firmware up in a
fixed order:

1. It reads why the last reset happened, and the crash record if there is one.
2. It sets the clocks: 64 MHz for the core, 48 MHz for USB, trimmed by the computer's USB frames, and 32 MHz for the
   ADC.
3. It starts the LED task and turns every power switch off.
4. It starts the ADC task, which feeds the [[power guard]], and the tasks of the button and of the reboot.
5. It configures the USB hub. The microcontroller's own USB sits behind the hub, so nothing reaches the computer
   before this step.
6. It opens the settings in flash, starts the UART and I2C tasks, and sets up the PD source, which stays off.
7. It starts USB and the WireWeaver server, the task that answers `pw`.

If the firmware fails to reach a healthy start three times in a row, the boot page starts the ROM bootloader
instead, as [the firmware update page](../basic/firmware_update.md) describes. A start counts as healthy once the
computer has configured the USB device, or after 10 s for a [[dongle]] that only charges.

## The tasks

Each module of `fw/portwright/src/` owns one part of the board and runs one task for it:

| Task | Module | What it does |
|---|---|---|
| `adc_task` | `adc.rs` | Runs the ADC, makes the meter's readings and totals, and calls the [[power guard]] about every [[fact:vbus.guard-reaction.typ]]. |
| `power_task` | `power.rs` | Runs timed power cycles and sends their answers. |
| `vio_task` | `vio.rs` | Switches [[VIO]], and the path of the SBU pins with it. |
| `server_task` | `ww/mod.rs` | Answers requests, sends observed properties and streams, and moves the log into its store. |
| `usb_task` | `ww/mod.rs` | Runs the USB bus and its control endpoint. |
| `dap_task` | `cmsis_dap.rs` | Runs the CMSIS-DAP interface that a debugger uses for SWD. |
| `acm_task` | `acm.rs` | Moves the bytes of the USB serial port to and from the plug UART. |
| `plug_uart_task`, `header_uart_task` | `sbu_uart.rs`, `uart.rs` | Run the serial ports on the plug and the header. |
| `i2c_task` | `i2c.rs` | Runs the I2C buses. |
| `pd_task` | `pd/mod.rs` | Runs the PD source on the plug. |
| `watchdog_task` | `hub.rs` | Configures the hub again after a brown-out reset it but not the microcontroller. |
| `led_task`, `button_task` | `led.rs`, `button.rs` | Drive the LEDs and read the button. |
| `healthy_task`, `reboot_task` | `boot.rs` | Mark a start healthy, and restart into the ROM bootloader on request. |
| `feed_task` | `boot.rs` | Resets the watchdog's timer every second. A firmware that hangs for about 8 s is restarted. |

The SBU pins reach the microcontroller through two circuits: a push-pull one that drives a line high and low, and an
open-drain one for I2C that only pulls it low. The module `sbu_path.rs` connects one of them at a time. Between two
functions it first disconnects everything, waits until the I/O expander confirms that, and only then connects the next
one. So two outputs never drive the same line.

The [[power guard]] has no task of its own. The ADC task calls it with each new measurement, so the guard never sees a
measurement late, and never misses one.

Logic that needs no hardware lives in the crate `portwright_board`, which also builds for the computer. The modes and
states of the power switches, the hub's configuration, and the PD source's answers are there, with unit tests that
`just test` runs. The firmware modules hold the pins and the timing around that logic.

## The API on WireWeaver

The firmware and `pw` talk through WireWeaver, a framework for APIs between computers and devices. The API is written
once, as Rust traits in the crate `portwright_api`. A macro reads these traits and generates the code on both sides. The
firmware gets the dispatcher, and `portwright-core` gets the typed client that `pw`, the Python package, and your own
programs use.

The root trait `PortwrightApi` has one level per part of the [[dongle]], shown on the right of
[[fig:firmware-tasks]]. A level holds three kinds of items:

- **Methods**, calls with arguments and a result, such as `reset_totals()`.
- **Properties**, values to read and, where allowed, to write. An observed property sends a new value whenever it
  changes, such as the meter's `reading`.
- **Streams**, a sequence of records, such as `pd_log`, the log of PD messages.

The level of the meter has methods and properties. Each item carries its documentation, and the attributes say
what the item does: `#[effect(destructive)]` marks a method that discards data.

```rust title="portwright_api/src/lib.rs"
--8<-- "portwright_api/src/lib.rs:power_meter"
```

In the firmware, each level has its own module in `fw/portwright/src/ww/`, with one handler per item. The macro
`ww_codegen!` in `ww/mod.rs` generates the code that decodes a request and calls the handler. An item that the
firmware does not implement yet answers `Unimplemented`.

## Versions of the API

The crate's name and version identify the API on the wire. The `pw device info` command shows the API version of the
firmware next to its own version:

```console
--8<-- "docs/generated/nomicon/firmware/info.txt"
```

Most changes to the API keep old and new programs working together, such as a new method or a new optional argument.
WireWeaver's evolution rules say which changes do, and the command `just api-check` compares the API with saved
snapshots of each version. A change that breaks the wire starts a new wire line, as explained on
[the firmware update page](../basic/firmware_update.md#updating-a-firmware-on-an-older-wire-line).

The firmware also carries a compressed description of its whole API. Generic WireWeaver tools read it, so
`ww introspect` lists every level and item of a connected [[dongle]] without knowing Portwright.

## Finding out what the firmware did

The firmware keeps three records that help when something goes wrong. Each comes through the device level of the
API, which every WireWeaver device implements in the same way:

| Record | Command | What it holds |
|---|---|---|
| Log | `pw device log` | The firmware's log messages, in RAM that a reset does not clear. |
| Counters | `pw device counters` | Counts of rare events, such as guard trips and switch faults. |
| Crash record | `pw device reset-cause` | Why the firmware last started, and the state at a crash. |

The log uses defmt, a compact log format: the firmware sends numbers instead of text, and `pw` rebuilds the text with
the firmware's ELF file. The counters work the same way. [Crash reports](../advanced/crash_reports.md) shows the
crash record of a real crash.
