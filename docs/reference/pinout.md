---
level: advanced
icon: lucide/circuit-board
---

# Pinout and specifications

This page lists the connectors of the [[dongle]] and its electrical limits. The values come from the [datasheet
(PDF)](../assets/portwright_datasheet.pdf), preview 0.4 of 8 December 2026. The datasheet is the document of record:
when the two differ, the datasheet wins.

!!! warning "Preliminary values"

    The datasheet describes revision B of the board as sent to production. No value on this page has been measured on
    revision B yet. Entries marked `TBD` are still open in the datasheet.

## Connectors

The [[dongle]] has four connectors. The [[receptacle]] J401 goes to the computer, and the [[plug]] J501 goes to the
[[device under test]]. The header J701 and the extension socket J702 are for wires and add-on boards.

### Plug J501, to the device

| Pin | Use |
|---|---|
| VBUS | Switched and metered, current in both directions. |
| D+, D− (A6, A7) | Hub port 2, through the data switch. |
| CC (A5) | Power Delivery controller UCPD2; pull-up or pull-down. Pull-up for the default USB current while Portwright gives the plug VBUS. Pull-down while Portwright runs from the plug alone. |
| VCONN (B5) | Analog input; 12 kΩ pull-up, 4.7 kΩ pull-down, or the 1 kΩ cable-emulation resistor with jumper JP201 closed. |
| SBU1, SBU2 (A8, B8) | UART, I2C, SWD, GPIO, analog input, or FDCAN; or hub port 4. |
| SuperSpeed pins (B6, B7) | Test pads only. |

### Receptacle J401, to the computer

| Pin | Use |
|---|---|
| VBUS | Powers the dongle and the device. |
| D+, D− | Hub upstream port, USB 2.0 Hi-Speed. |
| CC1, CC2 | Power Delivery controller UCPD1; sink or source. |
| SBU1, SBU2 | The dongle's own SWD port, so one dongle can flash another. |

### Header J701, 1×12, 2.54 mm

<figure class="vz-figure" id="fig:pinout-header" markdown="0">
--8<-- "docs/figures/header_pinout.svg"
<figcaption>The header J701, its pins coloured by kind as in the datasheet's pinout table.</figcaption>
</figure>

| Pin | Signal | Function |
|---|---|---|
| 1 | H0 | PB1, 3.3 V only: analog input, FDCAN2 TX. |
| 2 | H1 | PB3, VIO level: USART5 TX, I2C3 SCL, SWCLK of the SWD host, SPI1 SCK. |
| 3 | H2 | PB4, VIO level: USART5 RX, I2C3 SDA, SWDIO of the SWD host, SPI1 MISO. |
| 4 | H3 | PB5, VIO level: SPI1 MOSI, USART5 RTS or DE, FDCAN2 RX, target reset of the SWD host. |
| 5 | 3.3 V out | The board's 3.3 V. Never feed it from outside. |
| 6 | GND | |
| 7 | USB D+ | Hub port 3. |
| 8 | USB D− | Hub port 3. |
| 9 | GND | |
| 10 | VBUS_SW | The computer's VBUS, switched: 5 V, or up to 20 V after a Power Delivery contract. |
| 11 | RL1 | Isolated photo-MOS relay contact. |
| 12 | RL2 | Isolated photo-MOS relay contact. |

[[VIO]] is the signal level of the SBU pins and the header lines H1 to H3. It is off when Portwright starts, and
`pw vio set` sets it from 1.2 V to 3.3 V. `pw vio detect` sets it to the level of the device on the SBU pins. The
setting `vio_at_boot` brings it to a level at every start.

### Extension socket J702, 2×3, 2.54 mm

| Pin | Signal | Function |
|---|---|---|
| 1 | PD_IO | PA1: analog input, USART4 RX, TIM2; ESD-protected. |
| 2 | INHIBIT | High turns the load switch off. |
| 3, 4 | GND | |
| 5, 6 | VBUS | Between the load switch and the shunt. Current drawn here is not metered. |

## SBU pins by cable orientation

A USB-C [[plug]] fits either way round, so the function of the two SBU pins depends on the orientation setting.

| Mode | One way | Flipped |
|---|---|---|
| UART | SBU1 TX, SBU2 RX | SBU2 TX, SBU1 RX |
| I2C | SBU1 SCL, SBU2 SDA | SBU1 SDA, SBU2 SCL |
| SWD host | SBU1 SWCLK, SBU2 SWDIO | SBU1 SWDIO, SBU2 SWCLK |
| GPIO, analog input | Both lines | Both lines |
| USB (hub port 4) | SBU1 D+, SBU2 D− | SBU1 D−, SBU2 D+, after a hub restart |
| FDCAN | SBU1 RX, SBU2 TX | Not available |

## Absolute maximum ratings

Stress beyond these may damage the board.

| Parameter | Min | Max | Unit | Notes |
|---|---|---|---|---|
| VBUS, either port | −0.3 | 22 | V | Steady. The 20 V TVS conducts from 22.2 V; the switch part is rated 28 V. |
| VBUS current through the switch | | 5 | A | The switch part's rating. The board is rated for 3 A; above 3 A not verified. |
| CC, SBU, either connector | −0.3 | 24 | V | |
| D+, D−, either connector | −0.3 | 6 | V | |
| J701 H0 to H3 | −22 | 22 | V | Steady, powered or not. |
| J701 pins 11, 12, relay | | 60 | V | |
| Storage temperature | −40 | 85 | °C | `TBD` |
| ESD, CC and D+/D−, either connector | | ±8 | kV | IEC 61000-4-2 contact. |
| ESD, SBU, either connector | | ±6 | kV | IEC 61000-4-2 contact. |

## Recommended operating conditions

| Parameter | Min | Typ | Max | Unit | Notes |
|---|---|---|---|---|---|
| Computer VBUS | 4.5 | 5.0 | 20 | V | Above 5.5 V only on request. |
| VBUS current through the switch | | | 3 | A | Either direction. The power guard refuses a trip current above 3.3 A. |
| VIO, SBU and header H1 to H3 level | 1.2 | | 3.3 | V | Set by the DAC with `pw vio set`; off at start-up unless `vio_at_boot` is set. |
| Voltage on J701 H0 to H3 | −20 | | 20 | V | No time limit. |
| Voltage on CC, SBU | 0 | | 20 | V | Above 5.5 V (CC) or 4.3 V (SBU) the protector opens. |
| VIO load | −20 | | 30 | mA | |
| Load on J701 pin 5, 3.3 V out | | | 300 | mA | |
| Operating temperature | 0 | | 50 | °C | `TBD` |

## State at reset or unpowered

Every enable line has a pull resistor to its off state. While the microcontroller is in reset or without power, the
board is in this state:

| Part | State |
|---|---|
| Plug VBUS | Off. |
| Header VBUS_SW | Off. |
| Relay | Open. |
| Hub | Runs on its own: the computer still sees the hub and the device. |
| Device USB data | Connected to the hub. |
| SBU1, SBU2 | Not driven, pull-ups off. |
| Header H0 to H3 | Microcontroller pins as inputs; with the dongle unpowered, the protection blocks both directions. |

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

| Parameter | Min | Typ | Max | Unit | Notes |
|---|---|---|---|---|---|
| Voltage | | | 20 | V | Over-voltage cut-off at 24 V. |
| Current, either direction | | | 3 | A | The rating of the board. |
| Trip current of the power guard | | | 3.3 | A | The rating with a margin; a higher trip current is refused. |
| Current limit, computer to device | | | | | None in hardware: the power guard, and the switch opens on a short circuit. |
| Current limit, device to computer | 5.45 | 6.2 | 6.9 | A | In hardware, the switch's own; latches off. |
| On resistance | | 23 | | mΩ | 18 mΩ switch and 5 mΩ shunt. |
| Guard reaction (firmware) | | 15 | | ms | One ADC update. |
| Power cycle off time | 0 | | 60 | s | |

## Power meter

| Parameter | Min | Typ | Max | Unit | Notes |
|---|---|---|---|---|---|
| Current range | −6.6 | | 6.6 | A | Positive towards the device. |
| Current resolution | | 3.2 | | mA | 12-bit ADC before oversampling. |
| Voltage range, both VBUS | 0 | | 23.6 | V | Divider ÷7.17. |
| Voltage resolution | | 5.8 | | mV | |

## Sideband, SWD, and header IO

| Parameter | Min | Typ | Max | Unit | Notes |
|---|---|---|---|---|---|
| SBU level, VIO | 1.2 | | 3.3 | V | Set with `pw vio set`. |
| Plug UART, sending and receiving | | | 8 | MBd | Simulated at VIO 1.2 V, 1.8 V, and 3.3 V. Not measured. |
| Plug I2C clock | | | 400 | kHz | Simulated at VIO 1.2 V, 1.8 V, and 3.3 V. Not measured. |
| SBU pull-ups, device side | | 2.2 | | kΩ | To VIO, switched. |
| SBU pull-ups, MCU side | | 3.3 | | kΩ | To 3.3 V, switched. |
| SWD clock, plug | | | 3 | MHz | Bit-banged, at every VIO. Not measured on this board. |
| SWD clock, header | | | 3 | MHz | 2.5 MHz near VIO 2.5 V and below 1.57 V. Calculated from a simulation, not measured. |
| Fault voltage, any header line | −20 | | 20 | V | No time limit. |
| Fault current, H1 to H3 | 9 | 10 | 11.5 | mA | Limiter, 0 to 55 °C. |
| Pull-ups, H1 to H3 | | 1.8 | | kΩ | Dongle side, switched. |
| Relay contact current | | | 550 | mA | 5 Ω maximum. |
| Relay contact voltage | | | 60 | V | Isolated from the board. |

The datasheet continues with tables for UART, I2C, SPI, analog inputs, GPIO and PWM, and USB Power Delivery, and a
mechanical section.
