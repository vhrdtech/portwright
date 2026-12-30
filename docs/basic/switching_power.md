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

<figure class="vz-figure" id="fig:power-path" markdown="0">
--8<-- "docs/figures/power_path.svg"
<figcaption>The VBUS switch and the meter sit between your computer and the device. The header's VBUS_SW is taken
before the switch and does not pass the meter.</figcaption>
</figure>

The switch is off at power-up and after a reset, so a device on the plug stays without power until you turn it on.
Four commands work the switch:

| Command | What it does |
|---|---|
| `pw power on` | Turns VBUS on and keeps it on while the computer's VBUS stays at or below 5.5 V. |
| `pw power off` | Turns VBUS off. |
| `pw power off-in` | Turns VBUS off after a time that Portwright counts. |
| `pw power cycle` | Turns VBUS off, waits, and turns it on again in its previous mode. |

## Turning the power on and off

The examples on this page use a development board on the [[plug]]. The `pw power status` command shows both switches
and one meter reading. Then `pw power on` turns the plug's VBUS on, and `pw power meter` shows that the board now
draws current:

```console
--8<-- "docs/generated/basic/switching_power/on.txt"
```

The `pw power on` command waits about 0.1 s after the switch closes, until the [[power guard]] has judged the device's
current, and then reads the switch back. If VBUS did not turn on or a limit cut it, `pw` says why and exits with a nonzero
[[exit code]], so a script can stop there. After a cut because of the current, it also prints the peak current that it
measured. A limit can still cut VBUS later, when the device draws more: `pw power status` shows that. The `pw power off`
command turns VBUS off and reads it back.

A device that takes more than 5.5 V from a PD charger needs `--allow-voltage`. To cut the power when the device draws
too much current, add `--trip` with a current limit. With `--trip-delay`, the limit does not apply for a moment after the
switch-on, while the device's input capacitors charge. [Limits and safety](../intro/limits.md) explains these options and
the [[power guard]] that enforces them.

### Turning the power off after a time

A script can stop in the middle of the night, and the device on the [[plug]] then stays on until somebody looks. With
`--for`, Portwright turns the plug off by itself after a time from 1 s to 24 h. The time starts before the power comes on,
so the device is never on without this limit. The `pw power off-in` command sets the time again:

```console
--8<-- "docs/generated/basic/switching_power/for.txt"
```

Portwright counts the time itself. It turns the plug off also when the script has ended, or when the computer no longer
answers. A long test can therefore set a short time and renew it in its loop with `pw power off-in`. If the test stops, the
power goes off soon after. This command only changes the time. It leaves the switch and its limits as they are.

At the end of the time, Portwright stops the [USB PD source](../advanced/pd_source.md) if it runs, and turns VBUS off. A
power cycle that runs at that moment does not turn VBUS on again. The status then gives the reason:

```console
--8<-- "docs/generated/basic/switching_power/time_up.txt"
```

Four things end the time early, and the plug then has no time limit:

- `pw power off` turns the power off now.
- `pw power on` without `--for` turns the power on to stay. The command tells you when it ended a time.
- `pw power off-in never` ends the time and leaves the power as it is.
- A restart of Portwright turns the power off, as always.

The time is for the plug only. VBUS_SW and the relay on the header have none.

### What a USB-C device sees

A device with a USB-C connector looks for more than VBUS. It starts only when it also finds a pull-up resistor, called
Rp, on the CC line of the connector. Portwright shows this pull-up while it gives the plug VBUS and removes it when VBUS
goes off, so a USB-C device attaches as it does on a USB-A to USB-C cable.

The value of the pull-up tells the device how much current it may take. Portwright always announces the default USB
current: 500 mA for a USB 2.0 device and 900 mA for a USB 3 device. To announce more, use the [USB PD
source](../advanced/pd_source.md).

## Power-cycling a device

The `pw power cycle` command does a power cycle in one step. Portwright's firmware times the off period, so the time is
exact even when the computer is busy. The command returns when VBUS is back on and the [[power guard]] has judged the
current, as after `pw power on`:

```console
--8<-- "docs/generated/basic/switching_power/cycle.txt"
```

After the cycle, VBUS returns to the mode it had before, with the same limits. Two options change the cycle:

- `--off` sets the off time, from [[fact:vbus.power-cycle-off.min]] to [[fact:vbus.power-cycle-off.max]]; without it,
  the power stays off for 500 ms. An off time of 1 s or more counts down on the terminal while you wait. An off time
  below about 28 ms takes 28 ms, because the [[power guard]] measures VBUS with the switch off before it turns the power
  on again.
- `--release-sbu` turns the [[plug]]'s SBU pins to high impedance before VBUS goes off.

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

## Try it: Kill switch

The lab [Kill switch](https://github.com/vhrdtech/portwright/tree/main/labs/kill-switch) puts a USB lamp or a
development board on the [[plug]]. You switch it off and on from the computer and power-cycle it with an exact off time.
