---
level: basic
icon: lucide/usb
---

# Disconnecting USB data

A USB device can go away at any moment: a user pulls the cable, a connector wears out, or the device resets. Your
driver and your application should cope with this, and a test shows whether they do. Portwright disconnects a
device's data lines on command, while its power stays on.

## What the data switch does

USB 2.0 carries its data on two lines, D+ and D−. On their way from Portwright's hub to the [[plug]], they pass a data
switch. The switch has two states:

| State | What the computer sees |
|---|---|
| Connected | The device, as if it were plugged in directly. |
| Cut | No device, as if you had pulled the cable. |

When the switch closes again, the computer enumerates the device: it reads its descriptors and loads its driver.
[The USB hub](hub.md) shows where the switch sits among the hub's ports.

The data switch does not touch VBUS, so a device keeps running while its data lines are cut.

## Cutting and restoring the data lines

The `pw usb disconnect` command opens the data switch, and `pw usb connect` closes it again. Here the device is a phone
that charges. With its data lines cut, it disappears from the computer but still draws its 1.4 A:

```console
--8<-- "docs/generated/basic/usb_data/disconnect.txt"
```

The `pw usb status` command shows the state of the switch, and `pw power status` shows it on the `data` line of the
[[plug]].

## When the data lines are connected

The data switch is closed at power-up and after every reset of Portwright. A device on the [[plug]] therefore talks to
the computer as soon as it has power, without a command. The switch changes only on your command:

- `pw usb disconnect` and `pw usb connect` set it.
- `pw power on`, `pw power off`, and `pw power cycle` leave it as it is.
- A reset of Portwright closes it again.

A device whose data lines you cut therefore stays disconnected through a power cycle.

## Only USB 2.0 passes

Portwright connects only the USB 2.0 lines of the [[plug]]. The SuperSpeed lines of USB 3 end at test pads on the
board. A USB 3 device therefore runs at USB 2.0 speed through Portwright, at most 480 Mbit/s.

## Try it: unplug without unplugging

The [usb-unplug](https://github.com/vhrdtech/portwright/tree/main/labs/usb-unplug) lab puts a flash drive, a
keyboard, or a development board on the [[plug]]. You make it vanish from the computer and come back, and you watch
how the operating system and your application cope.
