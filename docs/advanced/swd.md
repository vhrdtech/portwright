---
level: advanced
icon: lucide/bug-play
---

# SWD over USB-C

This page teaches you to flash and debug a microcontroller through the USB-C plug that also powers it, with the cable in
either orientation.

SWD is the two-wire debug port of Arm microcontrollers. One wire, SWCLK, carries the clock, and the other, SWDIO,
carries the data in both directions. A [[debug probe]] connects the computer to these two wires. Through it, a debugger
halts the core, reads and writes memory, and writes the flash.

Portwright is such a probe. It puts SWD on the two SBU pins of its [[plug]]. A board that routes its SWD pins to the
SBU pins of its USB-C [[receptacle]] can therefore be debugged through the connector that powers it. In this chapter,
the [[target]] is the microcontroller on the [[device under test]] that the probe reaches. The examples use the bench's
simulated board, an STM32G0B1 with 144 KiB of RAM.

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

Switch the [[target]] on with `pw power on` before you connect. A target without power does not answer, and the probe
needs its supply to detect the [[plug]] orientation. The probe also has limits that a separate debug probe may not
have:

- SWD only: no JTAG and no SWO.
- No reset line, so a connection under reset is not possible. For firmware that turns its SWD pins off early, cut the
  power with `pw power cycle` and connect right after the start.
- A clock of up to about 3 MHz, because Portwright drives SWD from its own processor, bit by bit.
  [Testing the debug link](swd_memtest.md) finds the fastest clock that works on your cable and board.
- Signal levels from 1.2 V to 3.3 V only. Set [[VIO]] to the target's I/O voltage with `pw vio set`, as
  [setting the signal level](../basic/serial_console.md#setting-the-signal-level) shows.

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

With `auto`, Portwright finds the orientation each time a debugger connects. It pulls both lines up weakly for 1 ms
and reads them. On a board made for `auto`, a pull-down resistor on SWCLK holds that line low against the weak
pull-up, and SWDIO reads high. The line that reads low therefore leads to SWCLK. When both lines read the same,
Portwright uses `normal`.

The detection needs a powered [[target]]. On a target without power, the pull-ups push a small current through the
protection diodes of its pins into its supply rail, and both lines read low. A board that connects SWD to its SBU pins
through a switch also needs its supply to turn that switch on.

!!! warning "Not on rev B yet"
    On a rev B board, the firmware does not run the detection yet. The detection reads the target through its analog
    switch, and the firmware does not yet drive the CC lines that turn that switch on, as the
    [SBU convention](../nomicon/sbu_convention.md#opening-the-switch-over-cc) explains. So `auto` always uses
    `normal`: set `swapped` by hand when the plug is turned over.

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

## Sharing the SBU pins

The two SBU pins of the [[plug]] carry one function at a time: SWD, the plug UART, or I2C. A debugger cannot connect
while a serial console holds the pins, and a console cannot open during a debug session. The command `pw sbu status`
shows the function that holds them. To read a board's console while you debug it, connect the console to the header
UART.

When a debugger ends its session, Portwright releases SWCLK and SWDIO to high impedance, so they drive nothing. A
debugger that is killed, for example by the timeout of a test runner, does not end its session. The pins then stay
driven, and `pw swd release` releases them:

```console
--8<-- "docs/generated/advanced/swd/release.txt"
```

Run it in a test script before you cut the board's power. Otherwise a driven SWD line can power the board partly through
its pins, which leaves it in an undefined state instead of off. The command `pw sbu release` does the same for every
function on the SBU pins at once.

## Try it: Flash and debug over USB-C

The lab [Flash and debug over the USB-C cable](https://github.com/vhrdtech/portwright/tree/main/labs/swd-over-usb-c)
flashes a board through its USB-C connector with probe-rs and reads its log. It does so in both orientations of the
[[plug]].
