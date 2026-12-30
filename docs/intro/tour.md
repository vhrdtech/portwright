---
level: basic
icon: lucide/map
---

# A tour of the board

Portwright is a board of 54.1 × 37.3 mm with a connector at each short end and a header along one long edge. This
page shows what sits on each side of the board and what you connect there. [[fig:board-sides]] shows the top of
the board, with the [[plug]] on the left.

/// board | b153
    view: tour
    caption: The plug end faces the device under test, the receptacle end faces your computer, and the header gives the same signals to wires on a bench.
    label: fig:board-sides
///

## The plug goes into the device

The USB-C [[plug]] sticks out of the left end of the board and goes straight into the USB-C port of the
[[device under test]]. Everything the device gets from Portwright passes through this plug:

- **VBUS**, the USB supply line, through a switch and the power meter. The switch is off until you turn it on.
- **USB data** (D+ and D−), from port 2 of the hub, through a switch that connects or cuts it.
- **CC**, the configuration channel that USB-C uses to agree on power, to a PD controller.
- **The SBU pins**, two spare pins of the USB-C connector. Portwright uses them for a serial console, I2C, or
  SWD.

The two metal tabs beside the plug are mounting holes. They hold the board in a fixture or a case, so the plug does
not carry the weight of the cables.

## The receptacle takes the cable from your computer

The USB-C [[receptacle]] at the right end takes a cable from your computer. Portwright runs from the computer's VBUS on
this connector, and the computer sees Portwright as a USB hub with up to four devices behind it:

| Hub port | Device behind it |
|---|---|
| 1 | The Portwright microcontroller, which `pw` talks to |
| 2 | The device under test, through the plug |
| 3 | Whatever you wire to the USB pins of the header |
| 4 | A second USB link to the device, on the plug's SBU pins |

The computer also sees the [[device under test]] as an ordinary USB device. A phone that charges through Portwright
still shows up as a phone, and a development board still shows up with its serial port.

## The header connects wires on your bench

The 1×12 header along the top edge has a 2.54 mm pitch, so jumper wires and a ribbon cable fit it. It gives a bench
setup the same kind of control that the [[plug]] gives a USB-C device. [[fig:header-pins]] shows each pin
with its signal name, coloured by its kind as in the datasheet.

<figure class="vz-figure" id="fig:header-pins" markdown="0">
--8<-- "docs/figures/header_pinout.svg"
<figcaption>The header J701. Pins 1 to 4 are the signal lines H0 to H3; the others carry power, ground, USB, and the
relay contact.</figcaption>
</figure>

The table says what you connect to each group of pins:

| Pins | Signals | What you connect |
|---|---|---|
| 1 to 4 | H0 to H3 | Serial, I2C, SPI, CAN, or an analog input, on lines that withstand [[fact:operating.header-io.min]] to [[fact:operating.header-io.max]] |
| 5 | 3.3 V out | A small sensor or level shifter, up to [[fact:operating.header-3v3-load.max]] |
| 6, 9 | GND | The ground of your setup |
| 7, 8 | USB D+, D− | A USB device without a USB-C port, on hub port 3 |
| 10 | VBUS_SW | A load that runs from the computer's VBUS, through a switch |
| 11, 12 | RL1, RL2 | The reset button or boot pin of a board, through an isolated relay contact |

VBUS_SW carries the computer's own VBUS. It is 5 V from a plain port, but a charger that negotiates a higher voltage
can raise it to [[fact:operating.computer-vbus.max]]. The [limits page](limits.md) says what each pin can take. The
[pinout](../reference/pinout.md) gives the microcontroller pin and every function of each line.

## Controls and lights at the plug end

The [[plug]] end of the board also holds a push button, a slide switch, and two LEDs:

- The red LED shows the plug's VBUS: on while it is on, off while it is off, and blinking after the [[power guard]]
  cut it.
- The green LED breathes slowly while the firmware runs.
- The firmware reads the button and the slide switch, and `pw input watch` prints each press and each move of the
  switch. Giving the button an action, such as a power cycle of the device, is planned.

Both LEDs blink together when you ask a Portwright to identify itself, so you can tell one [[dongle]] from another on a
bench with several.

## The extension socket

The 2×3 socket next to the [[plug]] takes a PD extension board. It carries the switched VBUS, an input that turns the
VBUS switch off without the microcontroller, and one microcontroller pin. The
[datasheet](../assets/portwright_datasheet.pdf) lists its pins.
