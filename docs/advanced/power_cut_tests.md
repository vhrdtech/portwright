---
level: advanced
icon: lucide/zap-off
---

# Power-cut and hotplug tests

A device in the field loses its power at any moment: a user pulls the cable, a battery runs flat, a charger fails. If
the firmware writes its flash at that moment, the next start can find half-written data. A power-cut test cuts the power
at many random moments and checks each time that the device still starts. Portwright switches the power of the device on
its [[plug]]. A script can therefore run such a test a thousand times, with no person at the bench.

## Cutting the power from the command line

The command `pw power cycle` turns the VBUS of the [[plug]] off, waits for the off time, and turns it on again. It
returns once the power is back, so the next command sees the device starting. Here a phone charges again after a cut of
1 s:

```console
--8<-- "docs/generated/advanced/power_cut_tests/cycle.txt"
```

The phone first draws about 1 A and then settles at about 1.4 A, as it does when you plug it in by hand. The off
time is an option such as `--off 50ms` or `--off 2s`. A short off time tests a short dropout, and a long one lets every
capacitor of the device discharge.

## A power-cut test in Python

A useful test cuts the power at a different moment of the start-up each time. The script below starts the board,
waits a random time between 0 and 1.2 s, and cuts the power. Then it lets the board start again and checks its idle
current:

```python title="power_cuts.py"
--8<-- "portwright-py/examples/power_cuts.py:main"
```

Each round does these steps:

1. Cycles the power, so the board starts fresh.
2. Waits a random time within the start-up, reads the current at that moment, and cycles the power again. This is the
   cut.
3. Waits 1.2 s for the board to start up after the cut.
4. Takes the mean of 10 readings over 1 s and compares it with the board's idle current.

The `seed` argument makes the random moments repeatable. With the same seed, a failure that you found once comes back
at the same moment of the start-up, so you can debug it. A run of eight rounds on the example board:

```console
--8<-- "docs/generated/advanced/power_cut_tests/power_cuts.txt"
```

<figure class="vz-figure" markdown="0">
--8<-- "docs/figures/power_cut_phases.svg"
<figcaption>The example board's current during its start-up, and the eight cuts of the run above. No cut fell into the
bootloader's first 120 ms.</figcaption>
</figure>

The current at the cut shows where the board was in its start-up. The example board draws about 30 mA in its bootloader
during the first 120 ms, then about 88 mA while its application starts. Until 1.1 s it calibrates its radio, with bursts
of 150 mA.

In these eight rounds, no cut fell into the bootloader. A test that never cuts during a phase has not tested that
phase. Look at the spread of the cut moments, not only at the last line.

Run as a script, `power_cuts.py` does 1000 rounds of about 3 s each, so a run takes about an hour:

```python
--8<-- "portwright-py/examples/power_cuts.py:open"
```

## Judging the recovery by the current

The test decides whether the board recovered from its idle current alone. A board that hangs usually draws a different
current than a board that runs. It may restart again and again, or stop in its bootloader. The current is a coarse
signature, though: firmware that hangs at the same current as its idle loop passes this test.

If the board prints a message when it starts, record its [serial console](../basic/serial_console.md) during the run
as well. Then compare the number of start messages with the number of rounds.

## Cutting only the USB data

A hotplug test checks that a device and its host survive the USB connection going away and coming back. Portwright can
cut the USB data lines of its [[plug]] while the power stays on:

```console
--8<-- "docs/generated/advanced/power_cut_tests/usb.txt"
```

The phone keeps drawing 1.4 A while its data lines are cut, because VBUS stays on. After `pw usb connect`, the computer
finds the device again, as if it had been plugged in. A hotplug test repeats the two commands, or `pw.usb.disconnect()`
and `pw.usb.connect()` in Python. After each round, it checks that the device appears again, for example in the output
of `lsusb`.

## Try it

Lab 20, [Pull the plug at the worst moment](https://github.com/vhrdtech/portwright/tree/main/labs/power-cut-test),
cuts the power while a device writes its flash and checks that its data survives. Lab 19,
[Hot-plug torture](https://github.com/vhrdtech/portwright/tree/main/labs/hotplug-torture), connects and disconnects a
USB device a thousand times.
