---
level: basic
icon: lucide/power
---

# Switching power

A device can hang, a firmware can need a clean start, and a test can run a hundred boots. Each of these needs the
device's power cut and restored. Portwright does this from the computer, so you never pull the cable. This page shows
how to turn the power of your device on and off, and how to power-cycle it with an exact off time.

## Where the switch sits

The [[device under test]] gets its power from VBUS, the 5 V line of the USB cable. Inside Portwright, VBUS from your
computer runs through a switch and then through the meter to the [[plug]]. The commands on this page work this
switch. A second switch sends the same VBUS to pin 10 of the header; [power from the header](header_power.md)
covers it.

<figure class="vz-figure" markdown="0">
--8<-- "docs/figures/power_path.svg"
<figcaption>The VBUS switch and the meter sit between your computer and the device. The header's VBUS_SW is taken
before the switch and does not pass the meter.</figcaption>
</figure>

The switch is off at power-up, after a reset, and while a debugger halts Portwright's microcontroller. A device on the
plug therefore stays without power until you turn it on. Three commands work the switch:

| Command | What it does |
|---|---|
| `pw power on` | Turns VBUS on and keeps it on while the computer's VBUS stays at or below 5.5 V. |
| `pw power off` | Turns VBUS off. |
| `pw power cycle` | Turns VBUS off, waits, and turns it on again in its previous mode. |

## Turning the power on and off

The examples on this page use a development board on the [[plug]]. The `pw power status` command shows both switches
and one meter reading. Then `pw power on` turns the plug's VBUS on, and `pw power meter` shows that the board now
draws current:

```console
--8<-- "docs/generated/basic/switching_power/on.txt"
```

The `pw power on` command reads the switch back after it writes it. If VBUS did not turn on, `pw` says why and exits
with a nonzero [[exit code]], so a script can stop there. The `pw power off` command turns VBUS off and checks it in
the same way.

A device that takes more than 5.5 V from a PD charger needs `--allow-voltage`. To cut the power when the device draws
too much current, add `--trip` with a current limit. [Limits and safety](../intro/limits.md) explains both options and
the [[power guard]] that enforces them.

## Power-cycling a device

The `pw power cycle` command does a power cycle in one step. Portwright's firmware times the off period, so the time is
exact even when the computer is busy. The command returns when VBUS is back on:

```console
--8<-- "docs/generated/basic/switching_power/cycle.txt"
```

The reading right after the cycle catches the board as it starts: for its first few milliseconds, it draws a large
current to charge its capacitors.

After the cycle, VBUS returns to the mode it had before, with the same limits. Two options change the cycle:

- `--off` sets the off time, from 0 s to 60 s; without it, the power stays off for 500 ms. An off time of 1 s or more
  counts down on the terminal while you wait.
- `--release-sbu` turns the [[plug]]'s sideband use (SBU) pins to high impedance before VBUS goes off.

The second option is for a device that keeps running without VBUS. The SBU pins can carry a serial console or a
debugger. A signal line that stays high can then feed a small device through its input protection.

To cut the power at a set moment, use `pw power cycle --after`. For a short dropout of 10 µs to 1 s, use
`pw power pulse`.
[Power-cut tests](../advanced/power_cut_tests.md) explains both and their limits.

## A power cycle needs the power on

A power cycle returns VBUS to its previous mode, so it only works while VBUS is on. With VBUS off, the [[dongle]]
refuses the cycle:

```console
--8<-- "docs/generated/basic/switching_power/off.txt"
```

[[Exit code]] 4 means that the dongle answered with an error. In a script, turn the power on first, or check
`pw power status` before the cycle.

## Power at start-up

Portwright keeps VBUS off when it starts, so that a device never gets power that you did not ask for. A bench that must
power its device as soon as the computer starts can change this. The `plug_vbus_at_boot` setting, set with
[`pw settings`](../reference/cli/settings.md), turns VBUS on at power-up. The [[power guard]] then checks the limits
that the setting gives, as it does after `pw power on`.

## Try it: the kill switch

The [kill switch](https://github.com/vhrdtech/portwright/tree/main/labs/kill-switch) lab puts a USB lamp or a
development board on the [[plug]]. You switch it off and on from the computer and power-cycle it with an exact off
time.
