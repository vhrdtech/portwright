---
level: basic
icon: lucide/usb
---

# Disconnecting USB data

A USB device that stops answering often needs to be unplugged and plugged in again. Portwright does this for you
without touching the cable. It has a switch on the two USB data lines (D+ and D−) that run to the [[plug]], so it can
cut the data connection to the [[device under test]] while VBUS stays on. This page shows how to cut and connect the
data lines, and how to run a whole unplug with one command that also reports how long the computer took to find the
device again.

The examples use a microcontroller board on the plug. Its firmware starts a USB device with the vendor and product ID
`1209:0001`, which is how `lsusb` lists it.

## Cutting and connecting the data lines

`pw usb status` shows whether the data lines reach the device. `pw usb disconnect` cuts them, and `pw usb connect`
connects them again:

```console
--8<-- "docs/generated/basic/usb_data/switch.txt"
```

To the computer, a cut looks like an unplug: the device disappears from its list of USB devices. The device itself
keeps its power, so a board keeps running and a phone keeps charging. Data is connected at power-up, so a device on
the plug works as it would without Portwright.

## Unplugging and plugging in again

`pw usb cycle` cuts the data lines, waits, and connects them again. Portwright times the off period itself, so it is
exact even when the computer is busy. The `--off` option sets how long data stays cut, 500 ms by default and 60 s at
most.

With `--wait`, the command then watches the computer's list of USB devices until the device appears again, and prints
how long that took. The time counts from the moment data is connected, so it is the time the computer and the device
need to enumerate:

```console
--8<-- "docs/generated/basic/usb_data/cycle.txt"
```

A device appears again with a new address on its bus. For this reason, `pw usb cycle` counts only a device that the
computer lists after the cycle started, not one that was there all along.

## A real unplug, power included

Some faults survive a data reconnect, because the device keeps its power and with it its state. `--with-power` turns
the plug's VBUS off for the same time as well, as a real unplug does. The device starts again from power-on, so it
takes longer to appear:

```console
--8<-- "docs/generated/basic/usb_data/with_power.txt"
```

VBUS must be on for this (`pw power on`, see [switching power](switching_power.md)), because the cycle returns it to
the mode it was in. While VBUS is off, Portwright also disconnects the SBU lines, so that nothing on them powers the
device from the side. VBUS comes back before the data lines connect, in the same order as when you plug in a cable.

## When the device does not come back

The `--timeout` option sets how long `--wait` waits, 5 s by default. When the device does not appear in that time,
the command says so and exits with code 5:

```console
--8<-- "docs/generated/basic/usb_data/timeout.txt"
```

A script can run the cycle in a loop and stop at the first time the device does not come back. The
[exit codes](../reference/exit_codes.md) page lists every code `pw` returns.
