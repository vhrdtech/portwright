---
level: advanced
icon: lucide/battery-charging
---

# Energy per operation

A battery-powered device lasts as long as its energy allows, and each operation spends some of it: a start-up, a
radio transmission, a photo. The energy of one operation is a number you can compare between firmware versions, and a
test can fail when a new version spends more. Portwright's meter adds up the energy of the device on its [[plug]], so
you can read it for any stretch of time.

## Totals from the command line

The meter keeps totals: the charge, the energy, and the peak current since the last reset. The command
`pw power totals --reset` sets them to zero, and `pw power totals` reads them. Here the totals cover the start-up of
the example board:

```console
--8<-- "docs/generated/advanced/energy_per_operation/totals.txt"
```

The JSON output has four fields. The Python package reads the same totals, in SI units:

| Field of the JSON output | Python attribute | What it holds |
|---|---|---|
| `charge_mah` | `charge` in C, `charge_mah` | The charge that flowed into the device since the reset |
| `energy_mwh` | `energy` in J, `energy_wh` | The energy the device took since the reset |
| `peak_current_ma` | `peak_current` in A | The highest current since the reset |
| `since_s` | `since` in s | The time since the reset, counted by the dongle |

The 0.381 mWh in the transcript are 1.37 J, since 1 mWh is 3.6 J. The time of 7 s includes the time between the
commands, so the board spent part of this energy idle. The peak of 620 mA is the board's start-up current, which lasts
about 2 ms.

## Measuring a command

The command `pw power measure` zeroes the meter's totals, lets the operation run, and reads the totals again. The
numbers therefore cover exactly that span: the time, the energy, the charge, the peak current, and the mean current
and power.

The operation is a command, given after `--`. Portwright waits for the command to end, and `pw` exits with the
command's own [[exit code]], so a script still sees a failed operation. The command's output goes to standard error,
which keeps standard output for the result.

```console
$ pw power measure -- ./send-one-message.sh
```

When no command on the computer marks the span, measure a fixed time instead:

```console
--8<-- "docs/generated/advanced/energy_per_operation/for.txt"
```

One run varies, so run the operation several times and use the mean. The option `--repeat` does that and prints each
run and their mean:

```console
--8<-- "docs/generated/advanced/energy_per_operation/repeat.txt"
```

With `--format json`, the runs and the mean come as one object in SI units, with the command's exit code in each
run. The fields are `energy_j`, `charge_c`, `peak_current_a`, `mean_current_a`, and `mean_power_w`.

The same measurement in Python is `meter.measure(duration)`, or a `with` block around the operation:

```python
with pw.meter.measuring() as m:
    do_the_operation()
print(m.result.energy, m.result.mean_power)
```

The meter has one set of totals, and a measurement zeroes them. Do not run two measurements, or a measurement and
`pw power totals`, at the same time.

## Subtracting the idle energy

The totals count all the energy, including what the board spends while it does nothing. To get the energy of the
operation alone, subtract the idle energy for the same time:

> energy of the operation = energy measured − idle power × time

The script below measures a start-up five times. Each time, it measures the energy of the first 1.2 s after power-on.
Then it measures the next 2 s, when the board is idle. The second measurement gives the idle power:

```python title="energy_per_boot.py"
--8<-- "portwright-py/examples/energy_per_boot.py:main"
```

The function `energy_for` resets the totals, waits, and reads them again. The time `totals.since` comes from the
[[dongle]], so it is exact even when the computer is slow to answer. The output of a run on the example board:

```console
--8<-- "docs/generated/advanced/energy_per_operation/energy_per_boot.txt"
```

<figure class="vz-figure" id="fig:energy-baseline" markdown="0">
--8<-- "docs/figures/energy_baseline.svg"
<figcaption>The energy of the start-up window holds the idle power as well. The idle window measures that power, and the
script subtracts it for the 1.2 s of the start-up.</figcaption>
</figure>

The board spends about 528 mJ in its first 1.2 s. At its idle power of 218 mW, 262 mJ of that would be spent anyway,
so the start-up itself costs about 266 mJ. The standard deviation shows how much the runs differ. A large standard
deviation means the operation does not take the same path every time, or that the time window cuts it off early.

## How exact the result is

The meter measures the current in steps of [[fact:meter.current-resolution.typ]], before it averages many samples into
one reading. Its offset, the reading at no current, is about [[fact:meter.current-offset.typ]] after calibration: an
estimate in the rev B datasheet until boards are measured. An offset adds the same error to every reading, so it adds
energy in proportion to the time.

Subtracting the idle energy also subtracts most of that error, because the idle measurement has the same offset. The
result is more exact than either total on its own. For an absolute number, first read the current with the power of the
[[plug]] off. That reading is the offset, and you can subtract it from every reading.

The time window has to cover the whole operation. Cut it too short and the result misses energy; make it longer and
the subtraction removes the extra idle time again. Make the window a little longer than the operation needs.

## Try it: Energy per operation

The lab [Energy per operation](https://github.com/vhrdtech/portwright/tree/main/labs/energy-per-operation) measures an
operation of your own device. It turns the result into a test that fails when a new firmware spends more.
