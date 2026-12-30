---
level: basic
icon: lucide/shield-alert
---

# Limits and safety

Portwright sits in the power path between your computer and the [[device under test]]. Whatever voltage the
computer puts on VBUS reaches the device when the switch is on, and whatever current the device draws flows through
Portwright. This page lists what Portwright can take, which way power can flow, and what the [[power guard]] does
when a device goes over a limit. Read it before you connect a device that draws more than a phone or has its own
supply. The same goes for a charger that offers more than 5 V.

## What Portwright does at power-up

Every switch that can harm a device starts off. At power-up and after a reset, Portwright is in this state:

| Part | State |
|---|---|
| VBUS on the plug | Off |
| VBUS_SW on the header | Off |
| Relay on the header | Open |
| USB hub | Runs, so the computer still sees the hub |
| USB data to the device | Connected |

Pull resistors on the board hold the switches in this state, so it does not depend on the firmware. After a crash
or a firmware update, the device stays without power until you turn the power on again. The one exception is a
setting that you make yourself: `plug_vbus_at_boot` turns the [[plug]]'s VBUS on at power-up, through the same guard.

[[VIO]], the supply of the signal lines, is off at every start too. The setting `vio_at_boot` brings it to a level that
you choose. When VIO does not get to the level, it stays off.

If you debug Portwright's own firmware, a debugger can halt the microcontroller at any time. The [[power guard]] does
not run then. VBUS_SW, the relay, and the USB data switch stay as they were. The firmware sets up a timer to turn the
plug's VBUS off in a halt, but this is not verified on a board. Before you halt the microcontroller with a device
connected, turn off the plug's VBUS and VBUS_SW, and open the relay.

## Voltage limits

A plain USB port supplies 5 V. A PD charger can raise VBUS to 9 V, 15 V, or 20 V after it negotiates with a device.
Portwright runs from [[fact:operating.computer-vbus.min]] to [[fact:operating.computer-vbus.max]] on the [[receptacle]],
so it works on either kind of supply. A 5 V device on the [[plug]], however, must not see 20 V.

For this reason, `pw power on` only turns the plug's VBUS on while the computer's VBUS stays at or below 5.5 V. When
the computer's VBUS rises above that limit, the [[power guard]] cuts the device's power. You raise the limit on purpose
with `--allow-voltage`, for a device that takes a higher voltage:

```console
$ pw power on --allow-voltage 20V
```

The option `--allow-voltage` takes at most 21 V. Above that, only the board's own protection acts. A suppressor diode on
each VBUS line absorbs short spikes from plugging in. The VBUS switch opens by itself when VBUS rises above 24 V. Do not
apply more than [[fact:abs.vbus.max]] to either connector.

## Current limits

Portwright is a [[fact:operating.vbus-current.max]] device: its VBUS path carries no more than that in either direction.
The meter measures from [[fact:meter.current-range.min]] to +[[fact:meter.current-range.max]], positive when the current
flows toward the device. The two directions are protected differently:

| Direction | Protection |
|---|---|
| Computer to device | The power guard, and in hardware a cut above [[fact:vbus.comparator-threshold.typ]] by default, within about [[fact:vbus.comparator-cut.typ]]. The switch itself only opens on a short circuit. |
| Device to computer | The power guard, and in hardware the switch, which limits the current to about [[fact:vbus.current-to-computer.typ]] by itself and turns off. |

The [[power guard]] takes a trip current of up to 3.3 A, the rating of [[fact:operating.vbus-current.max]] with a
margin. It refuses a higher one with [[exit code]] 4 and leaves VBUS as it was:

```console
--8<-- "docs/generated/intro/limits/rating.txt"
```

The [[power guard]] checks the voltage and the current about every [[fact:vbus.guard-reaction.typ]]. This is fast enough
for a device that draws too much or a charger that changes its voltage, but it is not a fuse. A short circuit on the
device's side reaches the switch's own short-circuit protection first.

<figure class="vz-figure" id="fig:vbus-protection" markdown="0">
--8<-- "docs/figures/vbus_path.svg"
<figcaption>The suppressors and the switch protect the device by themselves, with no software involved. The power
guard adds the limits that you set.</figcaption>
</figure>

## The power guard

The [[power guard]] is the part of the firmware that checks each new measurement against the limits of the mode. It
cuts VBUS when one of them is exceeded. The [[plug]]'s VBUS has three modes:

| Mode | What it does | Command |
|---|---|---|
| Off | VBUS is off. | `pw power off` |
| On | VBUS is on while the computer's VBUS stays at or below a voltage limit, 5.5 V by default. | `pw power on` |
| Auto | VBUS is on until the voltage, the current in either direction, or the power exceeds its limit. | `pw power on --trip 2A` |

The phone from [your first hour](first_hour.md) charges at about 1.4 A. With a trip current of 1 A, the power guard cuts
its power within one measurement, and the status shows why:

```console
--8<-- "docs/generated/intro/limits/trip.txt"
```

A cut is latched: VBUS stays off until you set a mode again, even when the current is back under the limit. The red
LED blinks while VBUS is cut. Setting a mode again re-arms the power guard, here with a limit the phone stays under:

```console
--8<-- "docs/generated/intro/limits/rearm.txt"
```

The command `pw power on` waits about 0.1 s for the first measurements, so it reports a cut in this time itself and exits
with code 1.

A device draws a short, high current when it is switched on, because its input capacitors charge. This can trip a low
limit. The option `--trip-delay 50ms` keeps the power guard from judging the current in the first 50 ms after each
switch-on. The other protections act at once. [Trip limits](../advanced/pd_limits.md#waiting-for-the-inrush-with-a-trip-delay)
explains the delay.

The latch is on purpose. A device that draws too much often does so because of a fault, and turning it on again by
itself could make that fault worse.

## Power that flows backward

Power does not only flow from the computer to the device. A power bank, a phone that charges other phones, or a
board with its own supply can drive VBUS from the device side. This is called [[back-feeding]]. Portwright
handles it in three ways:

- **Portwright itself** runs from whichever side has VBUS. A device on the [[plug]] that can supply 5 V, such as a
  phone or a power bank, starts Portwright and keeps it running without a computer on the [[receptacle]]. The next
  section describes this case.
- **With the switch on**, a device that drives VBUS can feed current into the computer. The meter shows this current as
  negative. An Auto mode limits it to your trip current. In every mode, the switch itself limits it to about
  [[fact:vbus.current-to-computer.typ]] and then turns off.
- **With the switch off**, nothing flows from the device to the computer on VBUS. Portwright refuses to turn the
  switch on while the device's VBUS is more than 1 V above the computer's, and `pw power on` names both voltages.
  [The power path](../nomicon/power_path.md) explains this check and its limits.

The signal pins also tolerate a powered device while Portwright has no power. The plug's SBU pins and the header's
lines H0 to H3 are high impedance then. A device can keep driving them, and no current flows into Portwright.

## Running from the plug alone

USB-C has a rule for who supplies power. A device that wants power connects a pull-down resistor, called Rd, to the
configuration channel (CC) line. A supply turns VBUS on only while it sees Rd.

Portwright decides this at every start. With VBUS on the [[receptacle]], it shows no Rd on the [[plug]], so it never
asks your device for power. Without it, Portwright shows Rd on the plug and runs from the device at 5 V. The LEDs, the
button, the saved settings, and the protection work in this state. There is no computer, so `pw` cannot reach it.

If you connect a computer later, USB works as usual. The device keeps the role it had, and Portwright refuses to turn
the plug's VBUS on: `pw power on` reports that the device on the plug supplies VBUS. The setting
`plug_vbus_at_boot` is skipped at such a start. The setting `vio_at_boot` applies, and VIO then takes its current from
the device as well, about 30 mA more. This is an estimate, not a measurement.

A weak supply could give way when VIO comes up. Portwright would then lose its power, start again, and repeat this
without end. This follows from the design, and nobody has seen it on a board. To get out of it, disconnect the device,
connect Portwright to a computer, and run `pw settings set vio_at_boot off`.

What happens next depends on which side you disconnect:

| Change | Result |
|---|---|
| The device stops supplying, the computer stays | Portwright runs from the computer. It removes Rd, and you can turn the plug's VBUS on. |
| The computer is disconnected, the device still supplies | Portwright runs from the device. |
| The device starts to supply while a computer is connected | Nothing changes: Portwright shows no Rd. |
| The computer is disconnected while Portwright supplies the device | Portwright turns off. If the device then offers power, Portwright starts from it. |
| Both are disconnected | Portwright turns off. |

A device that only takes power cannot run Portwright. In a chain of two Portwrights, the second one gets its power on
its receptacle, from the plug of the first. Turn the first one's plug VBUS on to start the second.

This behaviour has not been tested on a board yet.

## Limits of the header

The header connects to your bench with bare wires, so its pins have limits of their own:

| Pin | Limit |
|---|---|
| H0 to H3 | [[fact:operating.header-io.min]] to [[fact:operating.header-io.max]] from outside without a time limit, powered or not. H1 to H3 work at the [[VIO]] level that you set, from [[fact:operating.vio.min]] to [[fact:operating.vio.max]]; H0 works at [[fact:header.level-h0.typ]] only. |
| 3.3 V out | Up to [[fact:operating.header-3v3-load.max]]. Never connect a supply to this pin: it is the board's own 3.3 V rail. |
| VBUS_SW | The computer's own VBUS, up to [[fact:operating.computer-vbus.max]] after a PD negotiation. Turning it on prints the present voltage, and more than 5.5 V needs `--allow-voltage`. |
| RL1, RL2 | An isolated contact for up to [[fact:abs.relay.max]] and [[fact:header.relay-current.max]]. |

The [pinout](../reference/pinout.md) lists the other electrical limits, and the
[datasheet](../assets/portwright_datasheet.pdf) has the full tables.
