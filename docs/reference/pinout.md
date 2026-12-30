---
level: advanced
icon: lucide/circuit-board
---

# Pinout and specifications

This page lists the connectors of the [[dongle]] and its electrical limits. The tables and most of the
numbers come from the product's fact files, which the [datasheet (PDF)](../assets/portwright_datasheet.pdf) is made from
too.

!!! warning "Preliminary values"

    The values describe revision B of the board as sent to production. No value on this page has been measured on
    revision B yet. In the notes, *simulated*, *calculated*, and *estimate* say how a number was found. A bold
    **TBD** marks a value that is still open, or a number that is written but not decided.

## Connectors

The [[dongle]] has four connectors. The [[receptacle]] J401 goes to the computer, and the [[plug]] J501 goes to the
[[device under test]]. The header J701 and the extension socket J702 are for wires and add-on boards.

### Plug J501, to the device

/// facts | j501
///

In this table, Rp is a pull-up resistor, Rd a pull-down resistor, and Ra the resistor of a cable with its own chip. The
[[plug]]'s CC pin has Rp for the default USB current while Portwright gives the plug VBUS. It has Rd while Portwright
runs from the plug alone. Ra is on the VCONN pin only with the jumper JP201 closed.

### Receptacle J401, to the computer

/// facts | j401
///

### Header J701, 1×12, 2.54 mm

<figure class="vz-figure" id="fig:pinout-header" markdown="0">
--8<-- "docs/figures/header_pinout.svg"
<figcaption>The header J701, its pins coloured by kind as in the datasheet's pinout table.</figcaption>
</figure>

/// facts | j701
    columns: pin, signal, function
///

The SWD host can use the header too: H1 is SWCLK, H2 is SWDIO, and H3 is the target's reset. Never feed the 3.3 V
output from outside, because it is the board's own supply.

[[VIO]] is the signal level of the SBU pins and the header lines H1 to H3. It is off when Portwright starts, and
`pw vio set` sets it from [[fact:operating.vio.min]] to [[fact:operating.vio.max]]. `pw vio detect` sets it to the level
of the device on the SBU pins. The setting `vio_at_boot` brings it to a level at every start.

### Extension socket J702, 2×3, 2.54 mm

/// facts | j702
///

A high level on INHIBIT turns the load switch off without the microcontroller. The power meter does not see a current
that you draw from the VBUS pins of this socket.

## SBU pins by cable orientation

A USB-C [[plug]] fits either way round, so the function of the two SBU pins depends on the orientation setting.

/// facts | sbu-modes
///

## Absolute maximum ratings

Stress beyond these may damage the board.

/// facts | abs
///

The board is rated for less current than its switch. Its rating is in the next table, and nobody has verified the board
above it.

## Recommended operating conditions

/// facts | operating
///

The power guard refuses a trip current above 3.3 A, the rating with a margin. VIO is off at start-up unless
`vio_at_boot` is set.

## State at reset or unpowered

Every enable line has a pull resistor to its off state. While the microcontroller is in reset or without power, the
board is in this state:

/// facts | reset
///

## State while a debugger halts the microcontroller

A halt is not a reset. The firmware stops, its power guard included, and most parts keep their state. Turn plug VBUS
off before a halt, because its row is not verified on a board:

| Part | State |
|---|---|
| Plug VBUS | Off by design, not verified: a timer of the microcontroller drives the enable low. When the core continues, the firmware turns VBUS off and shows a fault. |
| Header VBUS_SW | As it was. |
| Relay | As it was. |
| Hub | Runs on its own. |
| Device USB data | As it was. |
| SBU1, SBU2 | As they were. |
| Header H0 to H3 | As they were. |

## VBUS switch

/// facts | vbus
///

The board limits the current in hardware in both directions, but not in the same way. From the device to the computer,
the load switch limits the current itself, at about [[fact:vbus.current-to-computer.typ]], and latches off. From the
computer to the device, the load switch only opens on a short circuit. There, a comparator of the microcontroller
watches the current. It cuts VBUS within about [[fact:vbus.comparator-cut.typ]] when the current goes above a threshold,
[[fact:vbus.comparator-threshold.typ]] by default, and it needs no firmware to do so. The [[power guard]] in the
firmware adds the limits that you set, in both directions.

## Power meter

/// facts | meter
///

## Sideband, SWD, and header IO

### SBU pins

/// facts | sbu
///

### SWD probe

/// facts | swd
///

The header reaches the same clock, except near a VIO of 2.5 V and below 1.57 V, where it reaches 2.5 MHz. These numbers
are calculated from a simulation, not measured.

### Header lines and relay

/// facts | header
///

## UART

/// facts | uart
///

## I2C

/// facts | i2c
///

The datasheet continues with tables for SPI, analog inputs, GPIO and PWM, USB Power Delivery, USB, and FDCAN, and a
mechanical section.
