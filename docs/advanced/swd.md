---
level: advanced
icon: lucide/bug-play
---

# SWD over USB-C

This page teaches you to flash and debug a microcontroller through the USB-C plug that also powers it, with the cable in
either orientation. A board without SWD on its USB-C connector takes four jumper wires to the header instead, as [SWD on
the header](#swd-on-the-header) shows.

SWD is the two-wire debug port of Arm microcontrollers. One wire, SWCLK, carries the clock, and the other, SWDIO,
carries the data in both directions. A [[debug probe]] connects the computer to these two wires. Through it, a debugger
halts the core, reads and writes memory, and writes the flash.

Portwright is such a probe. It puts SWD on the two SBU pins of its [[plug]]. A board that routes its SWD pins to the
SBU pins of its USB-C [[receptacle]] can therefore be debugged through the connector that powers it. In this chapter,
the [[target]] is the microcontroller on the [[device under test]] that the probe reaches. The examples use the bench's
simulated board, an STM32G0B1 with 144 KiB of RAM.

!!! note "Not tested on the current board yet"
    The firmware drives SWD on revision B of the board, but it has not run on one yet. The limits below come from the
    design and from measurements on revision A.

## Portwright as a debug probe

Portwright speaks CMSIS-DAP v2, the [[debug probe]] protocol that Arm publishes. The probe is one interface of
Portwright's own USB device, with the vendor and product ID `c0de:cafe`. It needs no driver, and on Linux the [[udev
rule]] from the [installation page](../reference/installation.md) covers it. Tools that speak CMSIS-DAP use it like any
other probe: probe-rs, OpenOCD, and pyOCD.

With probe-rs, select the probe by its ID and name the chip:

```console
$ probe-rs list
$ probe-rs run --probe c0de:cafe --chip STM32G0B1CETx firmware.elf
```

The first command lists the probes that probe-rs sees, Portwright among them. The second writes the firmware to the
flash, starts it, and prints its log. The other commands of probe-rs, such as `attach` and `gdb`, take the same
`--probe c0de:cafe`. With more than one Portwright connected, add the serial number: `--probe c0de:cafe:SERIAL`.

Before you connect, set [[VIO]] to the target's I/O voltage with `pw vio set` and switch the [[target]] on with
`pw power on`. VIO supplies Portwright's side of the SBU pins and is off after a start unless the setting
`vio_at_boot` gives a level, and without it the debugger only reports that it cannot connect. The command
`pw vio detect` finds the voltage only when the target holds an SBU pin high. A target without power does not answer,
and the probe needs its supply to detect the [[plug]] orientation. The probe also has limits that a separate debug
probe may not have:

- SWD only: no JTAG and no SWO.
- No reset line on the plug, so a connection under reset is not possible there. For firmware that turns its SWD pins off
  early, cut the power with `pw power cycle` and connect right after the start, or use [the header](#swd-on-the-header),
  which has a reset line.
- A clock from 10 kHz to about [[fact:swd.clock.max]], because Portwright drives SWD from its own processor, bit by bit.
  Portwright lowers a faster request to what it can do, and `pw swd orientation` shows the clock in use. [Testing the
  debug link](swd_memtest.md) finds the fastest clock that works on your cable and board.
- Signal levels from [[fact:operating.vio.min]] to [[fact:operating.vio.max]] only, as [setting the signal
  level](../basic/serial_console.md#setting-the-signal-level) shows.

## The plug orientation

A USB-C [[plug]] fits either way round. The board has SWCLK on one SBU pin of its [[receptacle]] and SWDIO on the
other. With the plug in one way, Portwright's SBU1 meets the board's SBU1. With the plug turned over, it meets the
board's SBU2. Portwright must therefore drive SWCLK on whichever of its own pins meets the board's SWCLK pin.

<figure class="vz-figure" id="fig:swd-orientation" markdown="0">
--8<-- "docs/figures/swd_sbu_orientation.svg"
<figcaption>With the plug turned over, the plug crosses the two lines, and Portwright crosses them back: SWCLK reaches
the board's SWCLK pin in both orientations.</figcaption>
</figure>

The orientation is a setting with three values:

| Value | SBU1 | SBU2 | When to use it |
|---|---|---|---|
| `auto` (default) | detected | detected | A board with a pull-down resistor on SWCLK |
| `normal` | SWCLK | SWDIO | A board without the pull-down, with the plug in one way |
| `swapped` | SWDIO | SWCLK | A board without the pull-down, with the plug turned over |

With `auto`, Portwright finds the orientation each time a debugger connects. It drives neither line for 1 ms and reads
both. On a board made for `auto`, a pull-down resistor holds SWCLK low, and the pull-up in the target's SWDIO pin holds
SWDIO high. The line that reads low therefore leads to SWCLK. When both lines read the same, Portwright uses `normal`.

The detection needs a powered [[target]], because the pull-up on SWDIO runs from its supply. A board that connects SWD to its SBU pins
through a switch also needs its supply to turn that switch on.

The command `pw swd orientation` shows the setting, and on the line `in use` the orientation of the session that runs:

```console
--8<-- "docs/generated/advanced/swd/idle.txt"
```

While a debugger is connected, `in use` names the orientation that the detection found and the SWD clock. The SBU pins
then have the function `swd`:

```console
--8<-- "docs/generated/advanced/swd/in_use.txt"
```

A new setting takes effect at the next connection, and `auto` brings the detection back:

```console
--8<-- "docs/generated/advanced/swd/setting.txt"
```

Everything on the SBU pins shares the setting, so `pw sbu orientation` shows and sets the same value. The
[serial console](../basic/serial_console.md) flips its transmit and receive lines in the same way.

## Asking the board for its debug port

Some boards connect SWD to the SBU pins only when the CC lines ask for it, so that the debug port stays closed in
normal use. During an SWD session, Portwright therefore presents itself on the CC lines of its [[plug]] as the source
of a USB-C debug accessory: it pulls both CC lines up. The page [The SBU
convention](../nomicon/sbu_convention.md#opening-the-switch-over-cc) describes the circuit on the board's side.

The CC lines have one user at a time, too. While the USB PD source runs, or while Portwright itself takes its power
from the plug, a session leaves the CC lines alone. A board that waits for them then keeps its debug port closed, and
the debugger finds no target. In the other direction, the PD source does not start during an SWD session. Switching
the plug's power on or off during a session does not affect the CC lines.

Outside a session, Portwright pulls up one CC line while the plug's power is on, as [Switching
power](../basic/switching_power.md#what-a-usb-c-device-sees) explains. A board with a USB-C controller chip may already
have accepted Portwright as an ordinary power source by then, and may keep its debug port closed. If the debugger finds
no target on such a board, cycle the plug's power during the session.

## Recovering a second Portwright

The receptacle of a Portwright carries the SWD port of its own microcontroller on the SBU pins. A second Portwright on
the [[plug]] of the first one is therefore a target like any other, with the chip name `STM32G0B1CETx`:

```console
$ pw vio set 3.3
$ pw power on
$ probe-rs run --probe c0de:cafe:SERIAL --chip STM32G0B1CETx firmware.elf
```

The second board only needs power. Its firmware takes no part, so a firmware that hangs, or that restarts again and
again, does not prevent the recovery. Two limits remain:

- The reset pin does not reach the receptacle, so a connection under reset is not possible.
- A firmware that turns off its own SWD pins cannot be reached while it runs. The second board connects its SBU pins up
  to 10 ms after its power comes on, which is usually too late to stop such a firmware. Hold its button at power-up to
  start the bootloader in its ROM instead, as [Updating the firmware](../basic/firmware_update.md) explains.

## Sharing the SBU pins

The two SBU pins of the [[plug]] carry one function at a time: SWD, the plug UART, or I2C. A debugger cannot connect
while a serial console holds the pins, and a console cannot open during a debug session. The command `pw sbu status`
shows the function that holds them. To read a board's console while you debug it, move one of the two to the header: the
console to the header UART, or SWD as the next section shows.

When a debugger ends its session, Portwright releases SWCLK and SWDIO to high impedance, so they drive nothing. A
debugger that is killed, for example by the timeout of a test runner, does not end its session. The pins then stay
driven, and `pw swd release` releases them:

```console
--8<-- "docs/generated/advanced/swd/release.txt"
```

Run it in a test script before you cut the board's power. Otherwise a driven SWD line can power the board partly through
its pins, which leaves it in an undefined state instead of off.

If you forget it, Portwright ends the session itself after 5 seconds in which the plug's power is off and the debugger
sends nothing. A debugger that was only waiting then gets an error for its next command and has to connect again. While
the plug's power is on, a silent session never ends by itself, so you can leave a program halted in GDB for as long as
you like. A board that never got power from the plug during the session has a limit of 30 minutes instead.

The command `pw sbu release` does the same for every
function on the SBU pins at once.

## SWD on the header

Many boards have their SWD pins on a small connector or on test pads, not on the SBU pins of their USB-C
[[receptacle]]. For such a board, move SWD to the header J701 and connect it with four jumper wires:

| Header pin | Signal | Board |
|---|---|---|
| 2 | H1 | SWCLK |
| 3 | H2 | SWDIO |
| 4 | H3 | Reset, often named NRST; optional |
| 6 | GND | GND |

The command `pw swd port` selects the place, and Portwright keeps the setting over a restart:

```console
--8<-- "docs/generated/advanced/swd/header.txt"
```

The debugger needs no other change: it connects to the same probe with the same command. Only one session runs at a
time, and Portwright refuses a new port while a session runs. The command `pw swd port plug` moves SWD back to the
[[plug]].

The header differs from the plug in four ways:

- **Reset**: H3 is the reset line of the [[target]]. Portwright only pulls it low or lets go of it, so the board's own
  reset button keeps working. With this line, a debugger can connect under reset, for example with
  `probe-rs run --connect-under-reset`. That reaches a board whose firmware turns off its SWD pins. Portwright takes H3
  only when the debugger uses the reset, so without the reset wire you can use H3 for something else.
- **Console**: the SBU pins stay free. A console on the plug UART therefore runs next to the debugger. The header UART
  and the header I2C bus use H1 and H2 too, so they answer that SWD has the pins until the session ends.
- **Orientation and CC**: the header pins cannot be turned over, and Portwright leaves the CC lines alone.
- **Clock**: H1 and H2 carry the [[fact:swd.clock.max]] of the plug at 3.3 V and at 1.8 V. Near 2.5 V and at 1.2 V,
  Portwright lowers the clock to about 2.5 MHz. These limits are calculated from a simulation of the header pins, not
  measured.

[[VIO]] is the signal level here as well. Set it to within 5 % of the board's I/O voltage, because `pw vio detect`
measures only the SBU pins. Below 3.0 V, Portwright switches on its pull-up resistors at H1 to H3 for the session.

Switch the board on before you connect, and end the session before you switch it off. While a debugger works, SWCLK and
SWDIO can feed a small current into a board without power. Between two accesses, both lines are low and feed nothing. A
debugger that is killed leaves H1 and H2 to the session for 30 minutes at most, whatever the plug's power does. The
command `pw swd release` frees them at once.

## Try it: Flash and debug over USB-C

The lab [Flash and debug over the USB-C cable](https://github.com/vhrdtech/portwright/tree/main/labs/swd-over-usb-c)
flashes a board through its USB-C connector with probe-rs and reads its log. It does so in both orientations of the
[[plug]], and over jumper wires from the header.
