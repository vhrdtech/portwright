---
level: advanced
icon: lucide/zap-off
---

# Power-cut and hotplug tests

A device in the field loses power at the worst moments: in the middle of a flash write, while its supply is still
ramping up, or for a fraction of a millisecond when a connector bounces. This page shows how to cut the VBUS of the
[[plug]] for a set time, at a set moment, and in dropouts as short as the power switch allows, so that you can test
how the [[device under test]] survives each of them.

The examples use a microcontroller board on the plug, with VBUS turned on by `pw power on`.

## Cutting power for a set time

`pw power cycle` turns plug VBUS off, waits, and turns it back on in the mode it was in. The `--off` option sets how
long VBUS stays off, 500 ms by default and 60 s at most. The command answers once VBUS is back, with its state:

```console
--8<-- "docs/generated/advanced/power_cut_tests/cycle.txt"
```

Portwright times the off period with a hardware timer, not the computer. The off time is the same on every run, even
when the computer is busy or the USB bus is slow.

## Cutting power at a set moment

A power-cut test often has to hit a point in the device's own work, for example 1 s after a command that starts a
flash write. Sending the cycle at that moment from the computer adds the delay of the USB bus and the operating
system, which varies by milliseconds. The `--after` option instead sends the cycle first and lets Portwright's timer
wait: VBUS goes off that long after the command, from 0 s to 60 s, and the same timer runs the off time:

```console
--8<-- "docs/generated/advanced/power_cut_tests/after.txt"
```

To hit a point in a test, start the command with `--after` and then start the device's work. Both commands then leave
the computer one after the other, and only the second one still has the computer's delay in it.

## Short dropouts

`pw power pulse` cuts VBUS for a short time, from 10 µs to 1 s, 1 ms by default. Both edges come from the hardware
timer, not from the scheduler. The command prints what the timer counted: how long the enable input of the power
switch stayed low (`off`), and how late the off edge came after its planned time (`late`). On a rev A dongle the off
edge comes 8 to 9 µs late, and `off` is 12 to 14 µs longer than asked, because the dongle checks the current limit
before it switches back on. A pulse of 100 µs therefore keeps the enable input low for about 113 µs, and the shortest
pulse for about 27 µs. The output below comes from the simulated dongle, which counts no delay:

```console
--8<-- "docs/generated/advanced/power_cut_tests/pulse.txt"
```

The device under test sees a longer dropout than `off`. The power switch, an AOZ1375, ramps VBUS back up slowly to
limit the inrush current into the device's capacitors. Its datasheet gives a typical turn-on delay of 1.6 ms from its
enable input to 10 % of the output, and another 0.4 ms to rise to 90 %. A pulse of any length therefore shows up on the
plug as a dropout of about 2 ms or more. VBUS also falls only as fast as the device's own load discharges its
capacitors, so a lightly loaded device may not see a short pulse at all.

`--after` works here as well, and `--format json` gives the counted times as numbers for a script:

```console
--8<-- "docs/generated/advanced/power_cut_tests/pulse_json.txt"
```

The command exits with code 0 when VBUS is back on after the pulse. A trip of the current limit or a fault of the power
switch leaves it off, and the command then exits with code 1.

## Limits

Only one timed cut runs at a time: a second `pw power cycle`, `pw power pulse`, or `pw usb cycle` while one runs is
refused. A cut needs VBUS on by its mode: with `pw power off` it is refused. Setting a new mode while a cut waits for
its `--after` time cancels the cut, and the command answers with the state that the new mode gives.

The `--after` option and `pw power pulse` need firmware that speaks wire revision w2.2 of the Portwright API
(`portwright_api` 0.9.0). With older firmware, `pw` refuses them before it sends anything, so an older firmware never
runs a cut at the wrong moment.
