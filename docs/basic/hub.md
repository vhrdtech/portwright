---
level: basic
icon: lucide/network
---

# The USB hub

One cable from your computer carries two things to Portwright: the link to Portwright itself and the data of the
device on the [[plug]]. A USB hub inside Portwright splits that cable into four ports. This page shows what each port
connects to, and how to find Portwright and your device on the computer.

## The four ports

The hub is a USB 2.0 hub with four downstream ports. Your computer connects to its upstream port through Portwright's
[[receptacle]], as [[fig:hub-ports]] shows.

<figure class="vz-figure" id="fig:hub-ports" markdown="0">
--8<-- "docs/figures/usb_hub.svg"
<figcaption>Port 1 serves Portwright's own microcontroller. The other three ports lead out of Portwright: to the
device, to the header, and to the plug's SBU pins.</figcaption>
</figure>

| Port | Connects to | Speed |
|---|---|---|
| 1 | Portwright's microcontroller, the device that `pw` talks to | [[fact:usb.speed-mcu.typ]] |
| 2 | D+ and D− of the [[plug]], through the [data switch](usb_data.md) | [[fact:usb.speed-external.typ]] |
| 3 | Pins 7 (D+) and 8 (D−) of the header J701 | [[fact:usb.speed-external.typ]] |
| 4 | The plug's SBU1 and SBU2 pins, when they are switched to USB | [[fact:usb.speed-external.typ]] |

Port 1 runs at Full Speed, [[fact:usb.speed-mcu.typ]], which is plenty for control, the meter, and a serial console. The
hub carries that traffic to the computer at [[fact:usb.speed-external.typ]], so it takes little of the bandwidth that
your device shares with it.

Port 3 lets you connect a second USB device with bare wires, for example a board with no USB connector of its own.
Use the ground pins 6 and 9 of the header next to it. The [pinout](../reference/pinout.md) lists every header pin.

## The hub runs without the firmware

The hub configures itself from resistors on the board when it gets power, without Portwright's firmware. The computer
therefore sees the hub and the device on the [[plug]] while the microcontroller is blank or halted by a debugger. The
same holds while it runs its bootloader for a firmware update.

## Checking the hub

The `pw hub status` command shows whether the hub works, how often the firmware has recovered it since Portwright
started, and why it was last lost. A hub can lose its configuration, for example after a short drop of its supply.
The firmware then recovers it by itself, and `pw hub recover` does the same on request. Portwright and everything
behind it leave USB for about 2 s while this happens.

```console
--8<-- "docs/generated/basic/hub/status.txt"
```

## Finding Portwright and your device

Every USB device on a computer has a USB path. It starts with the bus number, followed by the port number at each hub
on the way, joined by dots. The `pw device list` command shows Portwright's USB path:

```console
--8<-- "docs/generated/basic/hub/path.txt"
```

In `3-2.1`, the 3 is the bus, the 2 is the computer's port, and the 1 is the port of Portwright's hub. Everything
behind the same [[dongle]] shares the start of the path, `3-2` here, and the last number names the port:

| Path | What sits there |
|---|---|
| `3-2.1` | Portwright's microcontroller, always on port 1 |
| `3-2.2` | The device on the [[plug]] |
| `3-2.3` | A device on the header pins |
| `3-2.4` | A USB link on the plug's SBU pins |

On Linux, `lsusb -t` prints the whole USB tree. Look for the hub with four ports: Portwright is on its port 1, and your
device is on its port 2. With [several dongles](several_dongles.md) on one computer, the paths tell you which device
sits behind which dongle.

## Try it: Hello Portwright

The lab [Hello Portwright](https://github.com/vhrdtech/portwright/tree/main/labs/hello) connects Portwright to a
computer and checks that the computer sees it. It then gives the [[dongle]] a name, so that later labs know which one is
which.
