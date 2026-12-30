---
level: advanced
icon: lucide/shield-alert
---

# Trip limits and higher voltages

The page on [limits and safety](../intro/limits.md) introduced the [[power guard]] and a trip at 1 A. This page shows
how to choose each limit for a real device. It also shows what happens when the computer's VBUS rises above 5 V, and how
a script finds out why the power was cut. Use it before you power a device that takes more than 5 V, or one whose
current you do not know yet.

## The three limits of the Auto mode

In the Auto mode, the [[power guard]] compares each measurement with three limits. It cuts the [[plug]]'s VBUS when one
of them is exceeded, and it reports which one:

| Limit | Set with | Reported as |
|---|---|---|
| Voltage of the computer's VBUS | `--allow-voltage`, 5.5 V by default | `over-voltage` |
| Current, in either direction | `--trip` | `over-current` |
| Power | The voltage limit times the current limit | `over-power` |

Above 22 V on either side of the switch, the guard cuts VBUS in every mode and reports `VBUS above 22 V, too much for
the board`.

The hardware also cuts VBUS in every mode when the device draws more than [[fact:vbus.comparator-threshold.typ]], the
default threshold, within about [[fact:vbus.comparator-cut.typ]], and it reports `over-current, cut in hardware`. [The
power path](../nomicon/power_path.md) explains it.

The command `pw power on --trip 1A` gives a power limit of 5.5 W, so the power limit never trips before the voltage or
the current limit. The current limit applies to both directions, so a device that [[back-feeds]] the computer trips it
too. The On mode, `pw power on` without `--trip`, has only the voltage limit.

## Choosing a trip current

A device draws much more current in the first milliseconds after it is switched on than when it runs. Its input
capacitors charge, and its regulators start. This short peak is the inrush current. A trip current between the
running current and the inrush peak cuts the device every time you switch it on.

The board in the `booting-board` mock scene runs at about 40 mA. A trip current of 0.3 A looks safe, but the board
does not start:

```console
--8<-- "docs/generated/advanced/pd_limits/inrush_trip.txt"
```

To find the peak, switch the board on with a high trip current and read the totals. The peak is the highest current
since the totals were last reset:

```console
--8<-- "docs/generated/advanced/pd_limits/inrush_ok.txt"
```

<figure class="vz-figure" id="fig:inrush-limits" markdown="0">
--8<-- "docs/figures/smoke_current.svg"
<figcaption>The booting board draws 620 mA for 2 ms while it starts, then less than 150 mA. A trip current of 0.3 A
cuts it at the start, and a trip current of 1 A lets it run.</figcaption>
</figure>

The peak is 621 mA. A trip current of 1 A leaves room for this inrush and still cuts a device that draws far more
than it should. Choose the trip current above the inrush peak and below the current that the device's fuse or its
copper can carry.

## Waiting for the inrush with a trip delay

A trip current above the inrush peak can be far above what the device draws when it runs. To keep the trip current low,
add a trip delay with `--trip-delay`. This is a time after each switch-on in which the [[power guard]] does not judge the
current or the power. With 50 ms, the same board starts at 0.3 A:

```console
--8<-- "docs/generated/advanced/pd_limits/inrush_delay.txt"
```

The delay goes from 0 s to 1 s, and it is 0 s without the option. It has these rules:

- **Everything else acts at once.** An over-voltage, a device with VBUS above the computer's, the hardware cut at
  [[fact:vbus.comparator-threshold.typ]], and the protection of the switch itself do not wait.
- **Every switch-on starts it again.** This includes the end of `pw power cycle` and `pw power pulse`. A new limit that you
  set while VBUS is on does not start it.
- **The totals keep the peak.** The command `pw power totals` shows the inrush, also when it did not trip.
- **The guard judges whole measurements.** It gets one about every [[fact:vbus.guard-reaction.typ]], with the peak
  current of that time. The first one that it judges is the first that began after the delay. A current that is still
  too high therefore cuts VBUS one or two measurements after the delay. A delay shorter than one measurement lasts until
  the end of the measurement that it ends in. It then covers the first [[fact:vbus.guard-reaction.typ]] or so, whatever its exact
  value.

Choose the delay a little longer than the inrush. During the delay, a device with a fault can draw up to
[[fact:vbus.comparator-threshold.typ]]. For most devices, 50 ms is enough.

## When the computer's VBUS rises

The computer's side does not always stay at 5 V. A lab supply on the [[receptacle]] can raise VBUS to 9 V or more while
the device on the [[plug]] runs. So can a PD charger that negotiates a higher voltage. The [[power guard]] sees the new
voltage within one measurement and cuts the plug's VBUS. Here the computer's VBUS rose to 9 V:

```console
--8<-- "docs/generated/advanced/pd_limits/over_voltage.txt"
```

The text output shows `tripped (over-voltage)`, and the JSON output has the same reason in `plug.vbus.tripped`. A script
reads the reason from there instead of parsing the text. While VBUS is above the limit, the command `pw power on` is
refused with [[exit code]] 4. A script therefore cannot switch 9 V onto a 5 V device by mistake.

## Allowing a higher voltage

Some devices take more than 5 V, for example a board with its own regulator that accepts 12 V. For such a device,
raise the voltage limit with `--allow-voltage`. Set it to the highest voltage that the device takes, not to the
highest voltage that the supply can reach:

```console
--8<-- "docs/generated/advanced/pd_limits/allow_voltage.txt"
```

The power limit follows: 12 V times 1 A gives 12 W. When the supply then rises to 15 V, above the new limit, the
[[power guard]] cuts VBUS again:

```console
--8<-- "docs/generated/advanced/pd_limits/over_voltage_15v.txt"
```

The option `--allow-voltage` takes at most 21 V. Above that, only the board's own protection acts, as the page on
[limits and safety](../intro/limits.md) describes. Do not apply more than [[fact:abs.vbus.max]] to either connector.

## Limits on the header

The header's switched VBUS, VBUS_SW, has only the voltage limit. Its current is not measured, so the command
`pw header vbus on` takes `--allow-voltage` but has no `--trip`. The page on
[power from the header](../basic/header_power.md) shows how to wire it.

## Try it: The first 50 milliseconds

The lab [The first 50 milliseconds](https://github.com/vhrdtech/portwright/tree/main/labs/inrush) captures the inrush
current of a device that you switch on and uses it to set the trip current.
