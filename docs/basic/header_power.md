---
level: basic
icon: lucide/plug-zap
---

# Power from the header and the relay

Some benches need more than one switched supply, or a button that a script can press. The header J701 on Portwright's
side has two outputs for this. VBUS_SW on pin 10 is a second switched supply, and the relay on pins 11 and 12 is an
isolated contact. [[fig:header-wiring]] shows both in use, and this page shows what to watch out for.

<figure class="vz-figure" id="fig:header-wiring" markdown="0">
--8<-- "docs/figures/header_power.svg"
<figcaption>VBUS_SW and a ground pin power a small fan. The relay contact sits across the reset button of another
board.</figcaption>
</figure>

Both outputs have their parts at the receptacle end of the board, as [[fig:header-parts]] shows. The header's VBUS
switch sits just below the end of the header, and the relay sits in the corner below it.

/// board | b153
    view: header
    caption: The header's VBUS switch and the relay sit at the receptacle end of the board.
    label: fig:header-parts
///

## What VBUS_SW is

VBUS_SW is your computer's own VBUS. It branches off before the main VBUS switch and passes a second switch of its own,
as [[fig:power-path]] on switching power shows. The header's ground pins, 6 and
9, are its return.

VBUS_SW differs from the [[plug]]'s VBUS in what Portwright measures and checks:

| | Plug VBUS | VBUS_SW |
|---|---|---|
| Voltage | The computer's VBUS: 5 V, or up to [[fact:operating.computer-vbus.max]] after a PD negotiation | The same |
| Current measured | Yes, by the meter | No |
| What the [[power guard]] checks | Voltage, and current and power in Auto mode | Voltage, and a change of it by more than 2 V |

VBUS_SW is not a regulated 5 V supply, and nothing in Portwright limits its current. Connect only a load that you know,
such as a small fan or a second board. Check its wiring before you turn VBUS_SW on.

## Switching VBUS_SW

VBUS_SW is off at power-up. The `pw header vbus on` command turns it on and warns that VBUS_SW is not a regulated
supply, with the voltage that it now carries. The warning goes to the terminal's error stream, so a script that reads
the output does not see it. Here a development board on the [[plug]] is still unpowered, and `pw power status` shows
the two switches side by side:

```console
--8<-- "docs/generated/basic/header_power/vbus.txt"
```

Like `pw power on`, the command keeps VBUS_SW on only while the computer's VBUS stays at or below 5.5 V. Above that
limit, the firmware turns it off. To allow more, give the limit with `--allow-voltage`, for example
`--allow-voltage 9V` for a fan that runs from a 9 V PD supply. A new PD voltage also turns VBUS_SW off within that
limit: the firmware cuts it when the computer's VBUS moves more than 2 V from its level at switch-on. The command has
no `--trip` option, because the current of VBUS_SW is not measured.

## Pressing a button with the relay

The relay is a photo-MOS relay: a light-emitting diode switches a transistor contact on the far side of an isolation
barrier. The two contact pins have no electrical connection to Portwright. You can therefore wire them across a button
on another device, whatever that device's ground and supply are.

A common use is the reset button or the boot button of a development board. Connect pins 11 and 12 across the button.
Closing the relay then does what a finger on the button does:

```console
--8<-- "docs/generated/basic/header_power/relay.txt"
```

The relay is open at power-up. Its contact has these limits:

| Limit | Value |
|---|---|
| Voltage | Up to [[fact:abs.relay.max]] |
| Current | Up to [[fact:header.relay-current.max]] |
| Resistance when closed | Up to 5 Ω |

These limits suit buttons, boot straps, and power keys. A load that needs a low resistance, such as a motor or a
supply rail, does not suit the relay.

!!! warning "The relay stays closed when your program stops"

    The relay stays closed when the program that closed it stops or crashes. No time limit opens it, unlike the
    [plug's power](switching_power.md#turning-the-power-off-after-a-time). Do not let the relay switch a heater, a pump,
    or anything else that must not run without a person nearby.

## After a reset

The switches of VBUS_SW and the relay sit on a port expander that resets together with Portwright's microcontroller.
After a reset, a crash, or a firmware update, VBUS_SW is off and the relay is open again, without help from the
firmware.

## Try it: The relay and the header's power

The lab [The relay and the header's power](https://github.com/vhrdtech/portwright/tree/main/labs/relay-and-header-power)
wires the relay across a button on another device and presses it from the computer. It then powers a small fan from
VBUS_SW.
