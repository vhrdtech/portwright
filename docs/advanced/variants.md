---
level: advanced
icon: lucide/arrow-left-right
---

# The two firmwares

Portwright has two firmwares, because one image doesn't have room for everything. Every board is shipped with the
standard firmware, which you can use from a browser with no setup. The lab firmware has CAN and holds in the place of the
network interface. This page shows what each of them has, how to see which one runs, and how to change from one to the other.

## What each one has

| | Standard | Lab |
|---|---|---|
| [Network interface](network.md): the start page in a browser, and the API over WebSocket and UDP | Yes | No |
| [CAN and CAN FD](can.md): `pw can`, and `pw.can` in Python | No | Yes |
| [Holds](holds.md): outputs that go off when the program that holds them is gone | No | Yes |
| Everything else: power, metering, the serial consoles, I2C, GPIO, ADC, SWD, and the USB hub | Yes | Yes |

Both are part of every release, with the same version number and the same signature check. With the lab firmware, you
use Portwright through `pw`, Python, or Rust over USB. A browser cannot reach it over the network interface.

The `pw info` and `pw fw version` commands show which firmware runs. In JSON, the field is `firmware_variant` in
`pw info` and `variant` in `pw fw version`. The field `variant` in `pw info` is something else: it names the
variant of the board.

A command that the running firmware lacks says so, and names the command that changes the firmware:

```console
--8<-- "docs/generated/advanced/variants/refused.txt"
```

## Changing the firmware

To change to the lab firmware, give `--variant lab` to `pw fw update`. The command first says what you gain and what
you lose. On a terminal, it then asks before it writes anything. A script answers in advance with `--yes`, as here:

```console
--8<-- "docs/generated/advanced/variants/switch.txt"
```

The lines that start with `portwright:` go to standard error. On a terminal, they appear before the download.

The way back is the same command with the other name:

```console
--8<-- "docs/generated/advanced/variants/back.txt"
```

Without `--yes`, and with nobody at a terminal to ask, the command stops with [[exit code]] 2 and writes nothing. With
`--all`, it asks one question for all [[dongle|dongles]] and names each one that changes.

The change is a normal [firmware update](../basic/firmware_update.md), so the plug's VBUS turns off while it runs. When
the [[dongle]] already runs a newer version than the latest release, the command leaves it alone. Add `--force` to
write the release anyway.

## What stays the same

An update without `--variant` always keeps the firmware that the dongle has. You therefore choose once, and later
updates need no option. The command also refuses a firmware file of the other kind, unless you name it with `--variant`.

The settings and the label stay as they are, in both directions. Both firmwares keep them in the same place in the
flash, which an update never writes. If one firmware has a setting that the other does not know, the other one keeps
its value, also when it saves settings of its own.

A board in the ROM bootloader has no running firmware, so it cannot say which one it had. The `pw fw first-flash`
command then writes the standard firmware and says so. To write the lab firmware there, add `--variant lab`.

!!! note

    The change between the two firmwares was tested without hardware. It has not run on a rev B board yet.
