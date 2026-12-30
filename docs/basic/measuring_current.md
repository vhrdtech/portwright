---
level: basic
icon: lucide/gauge
---

# Measuring current

The current a device draws tells you what it is doing. A phone that charges draws more than one that is full, and a
board that hangs often draws a steady current where it should blink. This page shows how to take one reading, watch the
current over time, and add up the charge and energy that a device takes.

## What the meter measures

The meter sits in VBUS between the VBUS switch and the [[plug]]. It measures the current through a 5 mΩ resistor, from
[[fact:meter.current-range.min]] to +[[fact:meter.current-range.max]]. The current is positive when it flows toward the
device and negative when the device feeds the computer.

<figure class="vz-figure" id="fig:meter-path" markdown="0">
--8<-- "docs/figures/power_path.svg"
<figcaption>The meter measures everything that flows between the VBUS switch and the device. The header's VBUS_SW
does not pass it.</figcaption>
</figure>

Each reading has three values:

| Value | Unit | What it is |
|---|---|---|
| Voltage | V | VBUS on the computer's side of the switch |
| Current | mA | The current through the meter, positive toward the device |
| Power | mW | The voltage times the current |

Portwright averages each reading over a short window, 10 ms by default. A single reading is therefore not thrown off
by the noise of one measurement.

## One reading and a stream of readings

The `pw power meter` command takes one reading. The `pw power watch` command prints readings one after another, here
every 500 ms. The `pw power totals` command adds up what the device took. The device is a phone that charges at about
1.4 A:

/// cast | The phone's charging current, read by `pw power meter`, `pw power watch` and `pw power totals`
    recording: docs/generated/basic/measuring_current/phone.cast
    transcript: docs/generated/basic/measuring_current/phone.txt
    label: cast:phone-current
///

The first column of `pw power watch` is the time since its first reading. The command prints a reading every 200 ms
unless you set another `--interval`. It runs until you press Ctrl+C or until it has printed `--count` readings.

Two options change what the stream carries:

- `--on-change` prints a reading only when the voltage or the current moves by more than a set step, 20 mV or 10 mA
  by default. A device that rests produces few lines, and every change still shows.
- `--samples` prints every measurement of the converter, about 1400 per second, without the averaging window. Each
  line carries the [[dongle]]'s own time stamp.

The `pw power plot` command shows the same readings as live charts in the terminal. It suits a long look at a device
better than a scrolling list of numbers.

## Short events and the totals

A device that starts up changes its current within milliseconds. Here, a development board gets its power, and
`pw power watch` reads it every 20 ms during its first 200 ms:

```console
--8<-- "docs/generated/basic/measuring_current/boot.txt"
```

The board first draws about 31 mA in its bootloader and then about 88 mA when its application starts. The totals show a
peak of 620 mA that no line of the stream shows. This is the inrush current, which charges the board's capacitors in
the first 2 ms after power-on.

The totals catch the inrush because Portwright keeps them itself, from every measurement, and not from the readings
that `pw` prints. They hold these values:

- The charge in mAh
- The energy in mWh
- The highest current in either direction
- How long the totals have been counting

## Counting from a known start

The totals count from Portwright's start. To measure one task, such as a charge, a boot, or a test run, reset the
totals first with `--reset`:

```console
--8<-- "docs/generated/basic/measuring_current/totals.txt"
```

In these 6 s, the phone took 2.35 mAh and 11.65 mWh. The charge and the energy are net values: current that flows
back toward the computer counts against them.

The `pw power measure` command does the reset and the reading in one step, around a command or for a set time.
[Energy per operation](../advanced/energy_per_operation.md) shows how to use it.

## Readings for a script

The text output suits people. A script reads the same values as JSON, one object per line with `--format jsonl`:

```console
--8<-- "docs/generated/basic/measuring_current/jsonl.txt"
```

Each object gives the time in seconds, the voltage in volts, the current in milliamperes, and the power in milliwatts.
[Output formats and exit codes](output_and_exit_codes.md) explains the formats that every `pw` command shares.

## Try it: Phone charging

The lab [How much does my phone charge with?](https://github.com/vhrdtech/portwright/tree/main/labs/phone-charging)
charges a phone through Portwright. You watch the voltage, current, and power while it charges and measure how much
energy went in.
