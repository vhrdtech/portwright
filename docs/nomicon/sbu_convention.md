---
level: nomicon
icon: lucide/arrow-left-right
---

# The SBU convention

This page teaches you to wire your own board so that one USB-C cable from Portwright gives it power, USB, a serial
console, and SWD. The board then needs no separate debug header, and its debug port stays closed to normal users.

A USB-C connector has two SBU pins, SBU1 and SBU2. Normal USB does not use them, so Portwright carries
its own signals there: a UART, I2C, or SWD. The convention below says how a device board connects these pins, so
that every Portwright can reach every such board in the same way.

## The rules of the convention

A board that follows the convention keeps four rules:

- **Two functions, one at a time.** SBU1 and SBU2 carry either SWD or a UART, chosen by the board. They never carry
  both at once.
- **Closed by default.** An analog switch on the board connects the SBU pins to the microcontroller. The switch
  is off unless Portwright asks for it, so a charger or a computer never reaches the debug port.
- **Opened over CC.** Portwright asks through the two CC lines of the cable, in a way that no
  charger or computer does.
- **Either way round.** The board's own pins are fixed. Portwright finds the [[plug]] orientation and swaps its lines to
  match.

## Wiring the receptacle

[[fig:sbu-wiring]] shows the parts on the device board, from the [[receptacle]] to the microcontroller:

<figure class="vz-figure" id="fig:sbu-wiring" markdown="0">
--8<-- "docs/figures/sbu_wiring.svg"
<figcaption>Comparators on both CC lines turn on the analog switch, which connects SBU1 and SBU2 to the microcontroller.
The pull-down on SWCLK lets Portwright find the plug orientation.</figcaption>
</figure>

Wire the receptacle's SBU pins to these signals of the board:

| Pin | SWD | UART |
|---|---|---|
| SBU1 | SWCLK | The board's TX |
| SBU2 | SWDIO | The board's RX |

These names hold for the receptacle with the [[plug]] in one way. With the plug turned over, Portwright sees them on
the other pins and swaps its own lines.

Route SBU1 and SBU2 as short as you can and away from VBUS. Protect the CC and SBU pins against electrostatic discharge,
as any pin of a connector. The analog switch, the comparators, and the pull-ups run from the board's own supply, so they
work only while the board has power.

## Opening the switch over CC

Every USB-C device has a pull-down resistor of 5.1 kΩ, called Rd, on each CC line. A charger or a computer pulls one
CC line up, the one that the cable connects. It never pulls up both, so a switch that needs both CC lines high stays
off.

While an SWD session runs, Portwright pulls both CC lines of its [[plug]] up, as the source of a USB-C debug accessory
does. The stronger pull-up is on the line A5 of the plug and the weaker one on B5. The CANnify Micro board (B129A)
shows the circuit. It has a comparator on each CC line, and an AND gate turns the switch on when both comparators see a
high level. Against the 5.1 kΩ resistors of the board, A5 reaches about 1.7 V and B5 about 1.0 V, so choose a threshold
below both. The comparators of the CANnify Micro board switch at 0.7 V.

Portwright releases the CC lines when the session ends, and also when its own firmware fails or restarts. The session of
a debugger that was killed ends about 5 seconds after the plug's power goes off. A driven CC line would otherwise feed
an unpowered board through its comparator inputs.

Outside a session, Portwright pulls up A5 alone while it gives the plug VBUS, as a USB-A to USB-C cable does. B5 stays
open, so the switch stays off.

Two limits remain:

- Only an SWD session drives both CC lines. The plug UART does not, so a board that opens its UART over CC gets no
  console yet.
- Pulling both CC lines up is the only way to ask. A choice per board is planned but not built.

## Letting Portwright find the orientation

Portwright finds the [[plug]] orientation by itself for a board that follows the convention. The way depends on the
function:

| Function | What the board needs | What Portwright does |
|---|---|---|
| SWD | A pull-down of 10 kΩ on SWCLK, and the microcontroller's pull-up on SWDIO | Reads both SBU pins before it drives them. The line that reads low is SWCLK. |
| UART | A TX that idles high | Listens first. The SBU pin that is high is the board's TX. |

The pull-down on SWCLK costs nothing in normal use, since the switch is off. Without it, set the orientation by
hand, as [SWD over USB-C](../advanced/swd.md#the-plug-orientation) shows.

## Choosing signal levels

Portwright runs the SBU pins at the [[VIO]] level, for the UART, I2C, and SWD alike. You set VIO from
[[fact:operating.vio.min]] to [[fact:operating.vio.max]] with `pw vio set`, so the SBU path of a new board needs no
level shifter: connect the analog switch to the microcontroller's pins directly and set VIO to their I/O voltage. A
board whose I/O runs below [[fact:operating.vio.min]] or above [[fact:operating.vio.max]] still needs a level shifter.
The limits of every SBU pin are in [Limits and safety](../intro/limits.md).

## Checking a new board

On the first prototype, check three things in both [[plug]] orientations:

1. Turn the board on with `pw power on`, and run `pw sbu status`. It shows which function uses the SBU pins.
2. Connect a debugger, as [SWD over USB-C](../advanced/swd.md) shows. While it runs, `pw swd orientation` names the
   orientation that Portwright found.
3. Open the console with `pw uart open`, or open the USB serial port of Portwright in a terminal program, and check
   that the board's output arrives.

## Try it: Make your board Portwright-ready

The lab [Make your board Portwright-ready](https://github.com/vhrdtech/portwright/tree/main/labs/sbu-convention)
walks through the same steps for a board of your own.
