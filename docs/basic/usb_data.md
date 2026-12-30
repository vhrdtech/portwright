---
level: basic
icon: lucide/usb
---

# Disconnecting USB data

A USB device that stops answering often needs to be unplugged and plugged in again. Portwright does this for you
without touching the cable. It has a switch on the two USB data lines (D+ and D−) that run to the [[plug]]. With it,
Portwright cuts the data connection to the [[device under test]] while VBUS stays on.

This page shows how to cut and connect the data lines. It also shows a whole unplug in one command, which reports
how long the computer took to find the device again.

The examples use a microcontroller board on the plug. Its firmware starts a USB device with the vendor and product ID
`1209:0001`, which is how `lsusb` lists it.

## What the data switch does

On their way from Portwright's hub to the [[plug]], the data lines pass the data switch. The switch has two states:

| State | What the computer sees |
|---|---|
| Connected | The device, as if it were plugged in directly. |
| Cut | No device, as if you had pulled the cable. |

When the switch closes again, the computer enumerates the device: it reads its descriptors and loads its driver.
[[fig:usb-hub]] shows where the switch sits among the ports of Portwright's hub, which [the USB hub](hub.md) explains.

<figure class="vz-figure" id="fig:usb-hub" markdown="0">
--8<-- "docs/figures/usb_hub.svg"
<figcaption>The data switch sits on port 2 of the hub, between the hub and the device on the plug. Ports 1, 3, and 4
do not pass it. The SBU pins have a switch of their own, which connects them either to port 4 or to the
microcontroller.</figcaption>
</figure>

## Cutting and connecting the data lines

The command `pw usb status` shows whether the data lines reach the device. The command `pw usb disconnect` cuts them,
and `pw usb connect` connects them again:

```console
--8<-- "docs/generated/basic/usb_data/switch.txt"
```

To the computer, a cut looks like an unplug: the device disappears from its list of USB devices. The device itself
keeps its power, so a board keeps running and a phone keeps charging.

## When the data lines are connected

The data switch is closed at power-up and after every reset of Portwright. A device on the [[plug]] therefore talks to
the computer as soon as it has power, as it would without Portwright. The switch changes only on your command:

- `pw usb disconnect`, `pw usb connect`, and `pw usb cycle` set it.
- `pw power on`, `pw power off`, and `pw power cycle` leave it as it is.
- A reset of Portwright closes it again.

A device whose data lines you cut therefore stays disconnected through a power cycle.

## Unplugging and plugging in again

The command `pw usb cycle` cuts the data lines, waits, and connects them again. Portwright times the off period itself,
so it is exact even when the computer is busy. The `--off` option sets how long data stays cut, 500 ms by default and 60
s at most.

With `--wait`, the command then watches the computer's list of USB devices until the device appears again, and prints
how long that took. The time counts from the moment data is connected, so it is the time the computer and the device
need to enumerate:

```console
--8<-- "docs/generated/basic/usb_data/cycle.txt"
```

A device appears again with a new address on its bus. For this reason, `pw usb cycle` counts only a device that the
computer lists after the cycle started, not one that was there all along.

## A real unplug, power included

Some faults survive a data reconnect, because the device keeps its power and with it its state. The option
`--with-power` turns the [[plug]]'s VBUS off for the same time as well, as a real unplug does. The device starts again
from power-on, so it takes longer to appear:

```console
--8<-- "docs/generated/basic/usb_data/with_power.txt"
```

VBUS must be on for this (`pw power on`, see [switching power](switching_power.md)), because the cycle returns it to
the mode it was in. While VBUS is off, Portwright also disconnects the SBU pins, so that nothing on them powers the
device from the side. VBUS comes back before the data lines connect, in the same order as when you plug in a cable.

## When the device does not come back

The `--timeout` option sets how long `--wait` waits, 5 s by default. When the device does not appear in that time,
the command says so and exits with code 5:

```console
--8<-- "docs/generated/basic/usb_data/timeout.txt"
```

A script can run the cycle in a loop and stop at the first time the device does not come back. The
[exit codes](../reference/exit_codes.md) page lists every code `pw` returns.

## Only USB 2.0 passes

Portwright connects only the USB 2.0 lines of the [[plug]]. The SuperSpeed lines of USB 3 end at test pads on the
board. A USB 3 device therefore runs at USB 2.0 speed through Portwright, at most [[fact:usb.speed-external.typ]].

## A second USB link on the SBU pins

Some boards have a second USB device, such as a debug probe, on the SBU pins of their USB-C connector. The command
`pw sbu usb on` connects the [[plug]]'s SBU pins to port 4 of Portwright's hub, so the computer sees both devices
through one cable. While the SBU pins carry USB, the console, I2C, SWD, and `pw gpio` cannot use them:

```console
--8<-- "docs/generated/basic/usb_data/sbu_usb.txt"
```

The link does not need [[VIO]]. The command `pw sbu usb off` ends it and leaves any other function on the SBU pins alone.
This was not tested on a board yet. The lab [Two USB links in one
cable](https://github.com/vhrdtech/portwright/tree/main/labs/usb-over-sbu) shows the steps.

## Try it: Unplug without unplugging

The lab [Unplug without unplugging](https://github.com/vhrdtech/portwright/tree/main/labs/usb-unplug) puts a flash
drive, a keyboard, or a development board on the [[plug]]. You run `pw usb cycle` in a loop, and you watch how the
operating system and your application react each time the device disappears and comes back.
