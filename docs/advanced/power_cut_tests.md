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

The phone starts again at about 0.25 A and ramps its current up, as it does when you plug it in by hand. The off
time is an option such as `--off 50ms` or `--off 2s`. A short off time tests a short dropout, and a long one lets every
capacitor of the device discharge.

Portwright times the off period with a hardware timer, not the computer. The off time is therefore the same on every
run, even when the computer is busy or the USB bus is slow. The off time is 500 ms by default and
[[fact:vbus.power-cycle-off.max]] at most.

## Cutting the power at a set moment

A power-cut test often has to hit a point in the device's own work, for example 1 s after a command that starts a flash
write. Sending the cycle at that moment from the computer adds the delay of the USB bus and the operating system, which
varies by milliseconds. The option `--after` instead sends the cycle first and lets Portwright's timer wait. VBUS goes
off that long after the command, from 0 s to 60 s, and the same timer runs the off time. The examples in this section
and the next use a microcontroller board on the [[plug]], powered with `pw power on`:

```console
--8<-- "docs/generated/advanced/power_cut_tests/after.txt"
```

To hit a point in a test, start the command with `--after` and then start the device's work. Both commands then leave
the computer one after the other, and only the second one still has the computer's delay in it.

## Short dropouts

The command `pw power pulse` cuts VBUS for a short time, from 10 µs to 1 s, 1 ms by default. Both edges come from the
hardware timer, not from the scheduler. The command prints what the timer counted: how long the enable input of the
power switch stayed low (`off`), and how late the off edge came after its planned time (`late`). On a real [[dongle]],
each edge can come a few microseconds late, and these two values show by how much. The output below comes from the
simulated dongle, which counts no delay:

```console
--8<-- "docs/generated/advanced/power_cut_tests/pulse.txt"
```

The [[device under test]] sees a longer dropout than `off`. The power switch, an AOZ1375, waits before it turns on and
then ramps VBUS up slowly, to limit the inrush current into the device's capacitors. At 20 V, its datasheet gives a
typical turn-on delay of 1.6 ms from its enable input to 10 % of the output. The rise to 90 % takes another 0.4 ms. A
pulse of any length therefore shows up on the [[plug]] as a dropout of about 2 ms or more.

<figure class="vz-figure" id="fig:power-pulse-timing" markdown="0">
--8<-- "docs/figures/power_pulse_timing.svg"
<figcaption>A pulse of 1 ms at the switch's enable input, and VBUS at the plug, with the datasheet's typical times at
20 V. The device sees a dropout of about 3 ms.</figcaption>
</figure>

VBUS also falls only as fast as the device's own load discharges its capacitors, so a lightly loaded device may not see
a short pulse at all. Nobody has measured the times at 5 V and the delays of a real dongle yet. When a test depends on
them, measure the dropout at your device.

The option `--after` works here as well, and `--format json` gives the counted times as numbers for a script:

```console
--8<-- "docs/generated/advanced/power_cut_tests/pulse_json.txt"
```

The command exits with code 0 when VBUS is back on after the pulse. A trip of the current limit or a fault of the power
switch leaves it off, and the command then exits with code 1.

## Limits of timed cuts

Only one timed cut runs at a time: a second `pw power cycle`, `pw power pulse`, or `pw usb cycle` while one runs is
refused. A cut needs VBUS on by its mode: with `pw power off` it is refused. Setting a new mode while a cut waits for
its `--after` time cancels the cut, and the command answers with the state that the new mode gives.

The `--after` option and `pw power pulse` need firmware with `portwright_api` 0.9.0 or later. With older firmware,
`pw` refuses them before it sends anything, so an older firmware never runs a cut at the wrong moment.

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

<figure class="vz-figure" id="fig:power-cut-phases" markdown="0">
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

## Judging the recovery by the console

After a cut, the device has recovered when its console says so. The command `pw uart expect` waits for that line, and
its [[exit code]] gives the verdict. The code is 0 for the line, 1 for a line named with `--fail-on` (such as `panic`),
and 5 when the line does not come in time. Add `--power-cycle` and the command cuts the power itself after it has
started listening, so the first lines of the boot log are not lost. The [serial
console](../basic/serial_console.md#waiting-for-a-line-from-the-device) page shows the output. The console needs
[[VIO]], so run `pw vio set` once before the first round.

```bash
pw uart expect 'app: idle' --fail-on panic --power-cycle 200ms --timeout 5s --log "run-$i.log"
```

## Hotplug tests

A hotplug test checks that a device and its host survive the USB connection going away and coming back. A driver that
leaks a resource on each disconnect, or firmware that misses a bus reset, fails after some rounds. Portwright cuts the
USB data lines of its [[plug]] while the power stays on, so the test needs no person to pull the cable.

The command `pw usb cycle` cuts the data lines, connects them again, and with `--wait` waits until the computer lists
the device again, as [disconnecting USB data](../basic/usb_data.md) shows. The following script repeats it and stops at
the first round in which the device does not come back:

```bash
--8<-- "portwright_bench/scripts/hotplug.sh"
```

With the board powered (`pw power on`), five rounds take a few seconds:

```console
--8<-- "docs/generated/advanced/power_cut_tests/hotplug.txt"
```

Each time counts from the moment the data lines connect. It is the time that the computer and the board need to
enumerate. A time that grows from round to round points at a leak on one of the two sides. When the device does not
come back within 5 s, `pw usb cycle` exits with 5, and the script exits with 1.

Some faults survive a data reconnect, because the device keeps its power and with it its state. With `--with-power`,
`pw usb cycle` turns the VBUS of the [[plug]] off as well, as a real unplug does. In Python, the same round is
`pw.usb.cycle(off=1.0, wait_for="1209:0001")`, which returns the time in seconds.

## Try it: Pull the plug

The lab [Pull the plug at the worst moment](https://github.com/vhrdtech/portwright/tree/main/labs/power-cut-test) cuts
the power while a device writes its flash and checks that its data survives. The lab [Hot-plug
torture](https://github.com/vhrdtech/portwright/tree/main/labs/hotplug-torture) connects and disconnects a USB device a
thousand times.
