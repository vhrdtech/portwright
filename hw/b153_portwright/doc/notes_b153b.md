# B153B design notes

Why rev B is wired as it is; the schematic cites a note by id (`see N3`). Ids are never reused; a note that no longer
applies is ~~struck~~ with the reason. 🔍 bench check pending, ⚠️ protects board, host or DUT.

Ids such as s22 or s27 name circuit simulations, and T1 to T3 name bench checks. Neither set is published yet.

Receptacle J401 (host), plug J501 (DUT). MCU U201 STM32G0B1CET6, symbol `VHRD_MCU_ST_STM32G0:STM32G0B1CETx`: markers
`H` `OD` `PU` `PD` `I` `Rd` = ROM bootloader state, `-DB` / `-DBC` = dead-battery CC / its enable, `SK` = sink only.
Hub U301 USB2514B, symbol `VHRD_Interface_USB:USB2514B_Bi`: `S` strap, `PD` / `PU` internal pull.

Sources: DS13560 r6, RM0444 r6, AN2606 r71, AN5225 r7, TPD6S300A SLVSEL8, USB Type-C R2.0
(Tables 4-24, 4-31 to 4-34, Appendix B), USB251xB DS00001692E and errata DS80000627D.

## N1 · ROM bootloader pin states ⚠️

USB DFU through the receptacle works from a blank MCU and with BOOT0. The ROM sets these at entry, unconditionally
(read from the ROM and measured, T3); nothing else, SWD untouched:

| Pins | ROM state |
|---|---|
| USART1 PA9/PA10, USART2 PA2/PA3 | AF, pull-up; PA9, PA2 driven high |
| I2C1 PB6/PB7, I2C2 PB10/PB11 | open drain, pull-up |
| SPI1 PA4–PA7, SPI2 PB12–PB15 | AF, pull-down; PA6, PB14 driven high |
| FDCAN1 PD0/PD1 | AF, pull-up; PD1 driven high |
| USB PA11/PA12 | input, no pull |
| UCPD1 PA8/PB15 | sink Rd, strobed (not in AN2606) |
| UCPD2 PD0–PD3 | untouched: dead-battery Rd stays, gated by DBCC |

- ⚠️ No enable on an `H` pin (PA2, PA6, PA9, PB14, PD1).
- Leaving for the application, the ROM resets GPIOA–D and UCPD1: CC has no Rd until firmware strobes (N7).

## N2 · Dead battery on both connectors

- A TPD6S300A per connector shows its own 5.1k Rd while unpowered; with VPWR up it closes its CC switch (5.7–9.5 ms)
  and drops that Rd. The G0's dead-battery Rd (5.1k + FET gated by DBCC) covers the gap: on from power-on until
  `UCPDx_STROBE` (T1); only a power-on reset brings it back (T3).
- Unpowered, DBCC follows CC and CC sits near the FET threshold: 0.69 V default host, 1.04 V 1.5 A host (T1).
- Model: `spec/diagrams/cc_dbcc_model.kicad_sch` (after AN5225 Fig. 16, 18).
- Both TPD VPWR on `+3V3_LDO`.
- Both TPD `~FLT` and U601 `~PWR_FLT` wired-OR on an expander input (N12), 10K up: report only. The OVP needs no
  firmware: s23 / s28 pass every fault case with the firmware hung, and the TPD recloses by itself.

## N3 · Receptacle: UCPD1

- TPD RPD_G1 → C_CC1, RPD_G2 → C_CC2. CC1 → 100R → PA8, CC2 → 100R → PB15. SBU → SWD; D1/D2 → hub upstream.
- PA9 → PA8 through 100k (R210); PA10 → PB15 shorted. Resistor on PA9 only: the ROM drives PA9 high.
- Measured (Nucleo, T1), PA9 → PA8 through 100k:

  | Host (Rp to 3.3 V) | unpowered: CC / DBCC | ROM: CC / DBCC | vRd window |
  |---|---|---|---|
  | default (36k) | 0.69 / 0.62 V | 0.53 / 3.24 V | 0.25–1.50 V |
  | 1.5 A (12k) | 1.04 / 0.94 V | 1.05 / 3.26 V | 0.45–1.50 V |

  Model within 20 mV; 3 A (calculated) 1.7 V of 2.45 V. DBCC leakage ~1 µA. Link 22k1 and up passes, 10k fails a
  1.5 A host in the ROM (1.63 V).
- No fixed Rd on the receptacle: the ROM's UCPD1 sink keeps VBUS through DFU.
- 🔍 TPD-to-G0 Rd hand-off at power-up (T2).
- ⚠️ No low-voltage TVS on connector-side CC; CC caps 50 V.

## N4 · Plug: A5 on UCPD2, B5 on resistors

PD in debug accessory mode runs on plug CC1 (A5): the target picks the higher CC (Type-C R2.0 B.2.6). So A5 gets
the UCPD; PD2/PD3 is the only CC/DBCC pair the ROM leaves alone (N1), hence `PLUG_CC1` on pin `UCPD2_CC2`.

- A5: TPD RPD_G1 → C_CC1 (RPD_G2 → GND), 100R → PD2, PD3 shorted to PD2. Unpowered and in the ROM: one Rd.
- B5 (`PLUG_CC2`): 100R → PB2 (ADC1_IN10, FT, ROM-untouched), 12K Rp via Q202 (`PLUG_RP_DA_EN` PA15), R211 4K7 Rd via
  PF1 open drain (`PLUG_CC2_RD_EN`).
- PD0/PD1 drive the LEDs: off the CC lines since the ROM pulls PD0 up and drives PD1 high (PD0's Rd on).

| Mode | A5 | B5 |
|---|---|---|
| Sink (also unpowered, ROM) | dead-battery Rd, then UCPD Rd | open |
| Debug accessory, sink (Rd/Rd) | UCPD Rd | PF1 low |
| … oriented, after attach | UCPD Rd | PB2 low (100R ≤ Ra) |
| Debug accessory, source, oriented (B-2 default-power row) | UCPD Rp 3 A (330 µA) | Q202 on (12K) |
| Both high (B129-style) | UCPD Rp 3 A, or PD2 high after the strobe | Q202 on, or PB2 high |

- A source in the debug-accessory states drives no VCONN (§4.5.2.2.17/18), so PB2 low is safe as Ra.
- B129A: A5 1.7 V, B5 1.0 V against its 5K1 (needs > 0.7 V).
- Rd: R211 4K7 + R504 100R + PF1 ≈ 4.83 kΩ, inside 5.1 kΩ ± 10 %.
- R220 1K DNP ∥ R211 (Ra for e-marker emulation). Stuffed, PF1 low shows 1K ∥ 4K7 + 100R ≈ 0.93 kΩ (Ra
  0.8–1.2 kΩ): a sourcing DUT powers VCONN on B5, firmware answers SOP' as a 5 A cable, and the DUT may source
  above 3 A through Portwright. Costs: no Rd on B5 (Rd/Rd debug accessory lost on that board); with VCONN up
  (≤ 5.5 V), PB2 stays a digital input (FT, not analog mode) and PF1 sinks ~6 mA. Unstuffed on the pilot.

## N5 · DBCC pin as a GPIO

Only when its CC has no dead-battery duty: DBCC high turns that CC's 5.1k Rd on until the strobe. PD1 (LED) high in
the ROM puts 5.1k on PD0 (LED): harmless.

## N6 · 100R between each TPD system side and the MCU ⚠️

A CC/SBU short to VBUS reaches the system side for 70–80 ns at 8 V typ before the TPD opens (SLVSEL8). 100R per line
limits the pin current to ~25 mA. CC pins PA8, PB15, PD2 FT_c, PB2 FT_ea; SWD PA13/PA14 VDD + 4 V.

- 100R adds 0.1k to the 5.1k Rd (in its 10 %), negligible for BMC.
- 🔍 BMC edges and CC levels with the 100R on rev B.

## N7 · Firmware keeps the dead-battery Rd until UCPD is a sink ⚠️

embassy's `init()` strobes both UCPDs by default: the Rd goes and the host drops VBUS within 20 µs (T1).

- `enable_ucpd1_dead_battery = true`, `enable_ucpd2_dead_battery = true`.
- First thing in `main` (PAC): UCPD as sink (ANAMODE, CC enable), then strobe (RM0444 §38.4.6).
- After any reset but power-on, and after the ROM hands over, CC has no Rd until that strobe; a source may drop VBUS
  within 0–20 ms (Table 4-31). A long NRST press may still drop it.

## N8 · Hub boots by itself (strap mode) ⚠️

CFG_SEL[1:0] latch on RESET_N rising: 00 strap mode (self-powered, individual switching and sensing), 01 SMBus. With
both low the hub enumerates with the MCU blank, dead or in the ROM, so DFU reaches the host.

| Pin | Strap | Rev B |
|---|---|---|
| SCL / CFG_SEL0 | 0 | 100K to GND (R309), 10K to `HUB_I2C_EN` (R308) |
| HS_IND / CFG_SEL1 | 0 | 100K to GND (R305) |
| SDA / NON_REM1 | 0 | 100K to GND (R302), 10K to `HUB_I2C_EN` (R301) |
| SUSP_IND / NON_REM0 | 1 | 100K up (R304); 100K down DNP (R311) if compound misbehaves |
| PRTPWR / BC_EN, OCS_N | — | open: internal pull-down (no BC) / pull-up (no OC) |

- NON_REM = 01: port 1 (MCU) non-removable, hub reports compound.
- No port disable strap: needs D+ and D- both pulled up.
- RESET_N: 100K up (R303) + 2× 100 nF (C314, C315), high at ~20 ms (errata module 3; covers tRT33 400 µs). PC13 open
  drain through 1K (R310): PC13 may only sink (VBAT switch).
- The hub keeps running through MCU resets and the ROM.
- Downstream D+/D- straight in layout: strap mode has no port swap (FW-46).
- FILT: C304/C308 100 nF, C306/C310 DNP (datasheet: ≤ 0.1 µF or open; EVB-USB2514B-FS DNP'd 1 µF).
- Y301 (CL 8 pF): C301/C302 12 pF. 🔍 frequency on rev B.

## N9 · Hub SMBus bit-banged on PC14/PC15

The ROM pulls PB10 up (I2C2) and drives PB14 high (SPI2 MISO): on the old hub pins SCL reads ~2.2 V and selects
SMBus. PC14 (SCL) / PC15 (SDA), open drain: ROM-untouched, sink only and 2 MHz / 30 pF suit I2C.

- `HUB_I2C_EN` on PF0 (ROM-untouched, floats after reset: bus low); idle high 3.0 V (10K / 100K).
- Firmware: PC13 low, `HUB_I2C_EN` high, release RESET_N (SMBus latched), block-write config ≤ 100 kHz with clock
  stretching, attach.
- VBAT on VDD (PC13–15 are powered through it). Never LSE / RTC outputs (survive all but power-on, take PC14/15)
  nor HSE (takes PF0/PF1).

## N10 · Hub VBUS_DET from receptacle VBUS ⚠️

Tied to 3.3 V, the hub pulls D+ up whenever the board has power: run from the plug side (N2) it back-drives an
unpowered host. `+VBUS_RCPT` reaches 20 V after PD, so no plain divider fits 4.4–20 V.

- R312 100K from `+VBUS_RCPT`, R307 100K to GND, D301 RB751S40 to `+3V3_LDO`: 2.2 V at 4.4 V (VIH 2.0 V), ~3.5 V at 20 V,
  ~0.13 mA into the rail.

## N11 · Supply: 3.8 V buck, 3.3 V LDO

- U801 FB 75K0 / 20K0 gives 3.80 V (AP64060WU-7, VFB 0.800 V). The 3.8 V rail keeps margin above the LDO. L801 10 µH (AP64060 Eq. 5 at 20 V in).
- Hub, MCU (3.6 V max), TPD VPWR and header J701 pin 5 on `+3V3_LDO`.
- LDO ≥ 500 mA, SOT-23-5 IN-GND-EN-NC-OUT: TLV75533PDBVR.
- Board ~200 mA (hub 80 mA + 25 mA per active port, MCU ~20 mA); the header gets the rest of U801's 600 mA.
- A header short browns out MCU and hub; a separate header LDO (EN on a GPIO) if the board gets the room.
- 🔍 LDO dropout < 0.5 V at full load, its dissipation; at VBUS 4.4 V U801 (4.5 V min) runs out of headroom and the
  LDO holds 3.3 V down to ~3.55 V in.

## N12 · MCU pin map, I2C expander ⚠️

18 GPIOs were free (PF2 stays NRST); the SBU, header and VIO need about 26, so slow outputs go to an I2C expander
TCA6408ARGTR on the hub bus
PC14/PC15 (N9): ADDR to GND (0x20, hub 0x2C), RESET to NRST (the G0 pulls NRST low on every reset), INT open.

Every I/O pin, LQFP48 order. ROM column as N1: `H` driven high, `PD` / `PU` pull, `OD` open drain, — untouched.

| Pin | ROM | Net | Use |
|---|---|---|---|
| PC13 | — | `~HUB_RESET` | open drain via R310, sink only (N8) |
| PC14 | — | `INT_I2C_SCL` | hub SMBus + expander, bit-banged (N9) |
| PC15 | — | `INT_I2C_SDA` | hub SMBus + expander |
| PF0 | — | `HUB_I2C_EN` | bus pull-ups (N9) |
| PF1 | — | `PLUG_CC2_RD_EN` | open drain, 4K7 Rd on B5 (N4) |
| PF2 | — | NRST | + expander RESET |
| PA0 | — | `VIO_S` | VIO readback, ADC IN0 |
| PA1 | — | `PD_EXT_IO` | PD extension: ADC IN1, USART4_RX, TIM2_CH2 |
| PA2 | H | `SBU2_DIR` | 10K up: high = A to B (receive) |
| PA3 | PU | `VBUS_RCPT_S` | ADC IN3, COMP2_INP2 |
| PA4 | PD | `VIO_SP` | DAC1_OUT1 |
| PA5 | PD | `VBUS_PLUG_S` | ADC IN5 (TT pin: divider keeps it under VDD) |
| PA6 | H | `CP_PWM` | TIM3_CH1 → U901 74LVC1G17, 10K down: pump stopped in the ROM |
| PA7 | PD | `USER_SW_BTN` | |
| PB0 | — | `PLUG_I_S` | ADC IN8, COMP3_INP0 (U602) |
| PB1 | — | `GPIO_H0` | header: FDCAN2 TX, ADC IN9 |
| PB2 | — | `PLUG_CC2` | B5 ADC IN10, Ra (N4) |
| PB10 | OD PU | `SBU1_GPIO_OD` (LSF B) | I2C2 SCL, ADC IN11, SPI2 SCK |
| PB11 | OD PU | `SBU2_GPIO_OD` (LSF B) | I2C2 SDA, ADC IN15, SPI2 MOSI |
| PB12 | PD | `MCU_PU_EN` | MCU-side pull-ups: SBU (3.3K) and the header full lines (3× 1.8K, N14) |
| PB13 | PD | `PWR_EN` | U601 |
| PB14 | H | `SBU1_DIR` | 10K up: high = A to B (receive) |
| PB15 | Rd | `RCPT_CC2` | UCPD1 CC2 (N3) |
| PA8 | Rd | `RCPT_CC1` | UCPD1 CC1 (N3) |
| PA9 | H | DBCC1 | 100K to PA8 (N3) |
| PA10 | PU | `RCPT_CC2` | DBCC2, tied to PB15 |
| PA11 | — | `USB_D-` | hub port 1 |
| PA12 | — | `USB_D+` | hub port 1 |
| PA13 | — | `SWDIO` | receptacle SBU |
| PA14 | — | `SWCLK_BOOT0` | receptacle SBU |
| PA15 | — | `PLUG_RP_DA_EN` | Q202, 12K Rp on B5 (N4) |
| PD0 | PU | `LED_RED` | |
| PD1 | H | `LED_GREEN` | |
| PD2 | — | `PLUG_CC1` | UCPD2 CC (N4) |
| PD3 | — | `PLUG_CC1` | DBCC2, tied to PD2 |
| PB3 | — | `GPIO_H1` | header: USART5 TX, I2C3 SCL, SPI1 SCK |
| PB4 | — | `GPIO_H2` | header: USART5 RX, I2C3 SDA, SPI1 MISO |
| PB5 | — | `GPIO_H3` | header: SPI1 MOSI, FDCAN2 RX |
| PB6 | OD PU | NT201 to `SBU2_GPIO_OD` | I2C1 SCL, flipped |
| PB7 | OD PU | NT202 to `SBU1_GPIO_OD` | I2C1 SDA, flipped |
| PB8 | — | `SBU1_GPIO_PP` (LXC1T45) | USART3 TX (`SWAP` flips), FDCAN1 RX |
| PB9 | — | `SBU2_GPIO_PP` (LXC1T45) | USART3 RX, FDCAN1 TX |

Expander (inputs after reset: each line has its own pull to its off state):

| Pin | Net | Use |
|---|---|---|
| P0 | `RELAY_EN` | |
| P1 | `VBUS_HDR_EN` | |
| P2 | `SBU_TO_USB` | U906 select |
| P3 | `DATA_CUT` | U502 S |
| P4 | `~FLT` | input: both TPD `~FLT` + U601 `~PWR_FLT` (N2) |
| P5 | `SBU_OD_EN` | LSF EN: output low isolates, input (high-Z) enables on its 200K bias; never driven high |
| P6 | `VIO_DISCH` | Q708B + 330R VIO to GND, 10K up: on at reset, firmware releases it |
| P7 | `SBU_PU_EN` | target-side 2.2K to VIO through PMOS back to back (Q902 + Q903/Q904) |

Polled, INT open: a fault shorter than the poll is missed on TCA6408A. Hard
protection needs no flag (TPD OVP, U601 limit, COMP3 cut). The header has no pull-ups.

- Push-pull: 2× SN74LXC1T45, SBU on A, MCU on B. DIR high (ROM, 10K up) = A to B = receive,
  so the LXC never drives the line by default and needs no enable. Firmware drives a line (DIR low) only with
  `SBU_PU_EN` off and `SBU_OD_EN` low.

- Target-side pull-ups: Q902 (drain on VIO) shares its source with Q903/Q904 (drains to R929/R932), so the body diodes block both ways (BKF-3).
- Gates (PU_GH) pulled up to +3V3_LDO by R928 10K, Q905 pulls them down: off with Vgs ≥ ~+0.2 V up to the D904/D905 clamp, on with Vgs = −VIO (≤ 44 Ω each at −1.2 V).
- With the pull-ups off or VIO off, SBU sees no path into VIO; only the TPD's 8 V let-through (< 100 ns) turns them on briefly.

- `PWR_EN` stays on the MCU for a hardware cut (RM0444 Tables 97, 98, TIM1 break): PB0 `PLUG_I_S` (U602) is
  COMP3_INP0,
  the threshold DAC channel 2 internal only (mode 011, PA5 stays an ADC input) or VREFINT steps; COMP3 out → TIM1 BRK
  (`BKCMP3E`); PB13 is TIM1_CH1N, held on (forced active), break → idle / high-Z → R601 off. ~100 ns comparator
  and break, INA181 bandwidth dominates (~1-2 µs). PA3 `VBUS_RCPT_S` is COMP2_INP2, same break for OV / UV.
  TIM1 is reserved for it. 🔍 U602 senses U601's output current.
- I2C works in both plug orientations in hardware: firmware takes the orientation from CC and enables I2C2 (native)
  or I2C1 (flipped). 1 MHz and target mode either way (FT_f pins).
- UART swaps with `SWAP`; SWD host and SPI on SBU are bit-banged in the flipped orientation; FDCAN native only.
- Expander traffic needs `HUB_I2C_EN` high (10K up); never while hub RESET_N rises (it would latch SMBus, N8): wait
  ~30 ms after power-on, or hold PC13 low.
- At reset every GPIO is analog: DIR holds by its 10K; LSF EN floats on its 200K until the ROM or firmware pulls it
  low, with AUX ~3.1 V and VIO 0 V (isolated, s27).
- `~HUB_RESET` stays on PC13: on the expander, a strap-mode reset would have to drop `HUB_I2C_EN` right after the
  releasing write (the bus pull-ups are the straps, N8).

## N13 · VIO supply (io_protection s27) ⚠️

- PA4 DAC → U904 TLV9061 → BC847BPN follower → R911 0R47 → VIO, 1.2–3.3 V, +30 / −20 mA; NPN collector on +3V8_DCDC.
- Gain 1.15: R907 2K2 ∥ R910 4K7 (1.50K, s27 R2825), R906 10K (R2826). PA4 at 2.87 V for 3.3 V (98 mV headroom at VDDA −3 % with the errors).
  Full scale 3.57–3.68 V: firmware clamps the code at 3.4 V.
- Aux `+VAUX`: `CP_PWM` (PA6) → U901 74LVC1G17 on +3V3_LDO (R901 10K down: pump stopped at reset) → R902 → C902
  100 nF → D902 + D903 RB751S40 doubler from +3V8_DCDC; C903 4.7 µF reservoir (0402 10 V: ≥ 1 µF effective at 6.6 V is what s27 needs). AUX ~5.4–6.0 V, D2841 (s27)
  regulates, V_OPA ~5.05 V. The buffer takes the edge peak, so the pin's 15 mA limit doesn't apply.
- R902 100R (s27 R2810): buffer peak 26–30 mA (LVC 32 mA rated). A duty ramp can't cap the edge peak.
- Firmware: DAC first, then the PWM; stop `CP_PWM` whenever PA4 is released or VIO is off (with it running, the
  AUX biases hold VIO at 0.23–0.38 V). PWM stopped: the pass FETs and LSF isolate the lines.
- `VIO_S` (PA0) reads back the VIO we generate; the target level is read on the line pins with the pull-ups off.
- U904 TLV9061IDCKR: s27 simulated the TLV9062, the dual of the same family and datasheet. 🔍 PM on rev B.
- 🔍 Phase margin at −20 mA 41–46°; a lower R2828 doesn't help (17–22° worst at 220–680R). C903 4.7 µF not simulated.

## N14 · Header IO: 3 full lines + 1 lite line, ±20 V (target ±22 V) ⚠️

J701 PB3/PB4/PB5 (USART5 TX/RX, I2C3 SCL/SDA, SPI1 SCK/MISO/MOSI) on full
lines (io_protection s30: s24 with three lines on one shared gate reference); PB1 (FDCAN2 TX, ADC) on a lite line
(s22 as simulated). Whole header ±20 V; two PESD2CANFD24V-T duals cover the four lines. Fallback 2 full (PB3/PB4) +
2 lite. 🔍 s30 in simulation (io-prot-s24-3line).

Target rating ±22 V (20 V nominal + 10 %), scaled from the ±20 V sims, 🔍 on the real board:
lite RL22 ~386 mW (0.5 W part); full-line FET Vds ~25.3 V of 30 V; full-line FET heat at a steady fault
~220–255 mW against Ptot 260 mW: needs the copper around Q703.

Characteristics as planned (io_protection README: full line from s21 / s24, 🔍 s30 still running; lite line s22):

| | Full line (PB3/PB4/PB5) | Lite line (PB1) |
|---|---|---|
| Fault | ±20 V steady and hot plug, any pin state; limiter ~10 mA (9–11.5 mA, 0–55 °C) | ±20 V; RL22 1.2k takes it (319 mW at −20 V, 0.5 W part) |
| Unpowered | off both ways | off both ways |
| Target levels | VIO 1.2–3.3 V (1.65 V targets at 3 Mbaud) | 3.3 V only; 1.8 V targets protected, not driven |
| C added, line idle high | 13 pF (3.1 pF unpowered, 58 pF line low) | 27.2 pF (3.0 pF unpowered) |
| UART | 3.3 V target: 8 Mbaud transmit, 4 Mbaud receive (8 at some corners); 1.8 V: 4 Mbaud (3 Mbaud at 1.65 V); 2.5 V: receive below 3 Mbaud | 3 Mbaud (1 % mask margin); 4 / 8 Mbaud not offered |
| SPI | 20 MHz at 3.3 V, 10 MHz at 1.8 V (push-pull: only the up-translated receive edge limits it) | not offered |
| I2C | target's own pull-ups (none on the header): 400 kHz at every level; 1 MHz at 3.3 V with ≥ ~2.2K (a 1K pull-up lifts the low to 0.65–0.74 V through the line's series R) | no (VOL = 3.3 V × 1.59k / (1.59k + Rpu): 0.45 V at 10K) |
| Pull-ups | MCU side 1.8K via `MCU_PU_EN` (needed for up-translation to targets below 3.3 V); none on the target side | none |
| Sense | pull-ups off: the pin follows the target's level up to ~VIO (gate VIO + Vth); read as a digital level | — (no pull-ups; reads like any input) |
| ADC | the line would pass 0..~VIO, but PB3/PB4/PB5 have no ADC channel (target level is measured on the SBU pins, N13) | PB1 ADC_IN9: 0..3.0 V at SMP ≥ 39.5 cycles |
| Back-feed into an unpowered target | ~0.9 mA with the MCU pull-up on (accepted: detect, turn off) | 62–67 µA with the MCU pull-up on |
| Pump stopped (reset, ROM) | 🔍 s30 | passes a 3.3 V high at ~2.5–2.95 V (s29) |
| Other | VIO sinks the shared bias, ~100 µA (150–200 µA worst); FET Vds 23.3 V worst steady of 30 V | input pin −0.6 V on a negative fault (warning, < 5 mA injection) |
| Open | cold negative fault (s21: −0.36 V at 0 °C, RP 100R in s24 to fix), RB751S40 clamp, s30 run | — |

Lite line (PB1), s22:
- From the connector: half a PESD2CANFD24V-T → RL 1.2k 0805 anti-surge → NX3020NAKS pass FET, gate at 3V3 + Vth
  from the dual's other half (470K bias, 1 nF) → RB751S40 to GND → RP R702 330R → MCU pin. Unpowered, off both ways.
- Limits: 3.3 V only, UART up to 3 Mbaud, ADC 0..3.0 V at SMP ≥ 39.5 cycles, I2C only with weak pull-ups.
- ±10 V alternative studied (s29: SLESD8D12C, RL 1.1k 0603, BAS40-02L): cheaper, but a 20 V short kills the
  TVS; not used.

- MCU-side pull-ups (s24's R2534 / R2584, PMG): 1.8K per full line from the MCU-side node (between RP and the
  pin) to PB12 `MCU_PU_EN`, shared with the SBU pull-ups (N12). Driven high: 3.3 V pull-ups on SBU and header
  together; high-Z: off, the MCU senses the target's level (`sense`). No separate GPIO is free.

- Full-line pin clamp (s24's D2560/D2561, BAT54 in the sims): RB751S40 on the board, the same part as the lite line.
  🔍 Not simulated on the full line yet: cold negative fault (pin above −0.3 V at 0 °C) and the data margins (s21
  saw it change the receive mask); check on the final pass.

Both line kinds:
- Gate bias from `+VAUX` (s22/s24 used +5 V; needs ≥ 3V3 + Vth max ≈ 4.8 V, `+VAUX` ≥ 5.4 V in s27). The pump runs
  whenever the board is up. Pump stopped (reset, ROM): `+VAUX` ≈ 3.5 V through D1001; the lite line still passes a
  3.3 V target's high at 2.5–2.95 V (s29), protected.
- 🔍 Full lines sink their shared bias into VIO: ~100 µA, 150–200 µA worst (VAUX 6.6 V, VIO 1.2 V). With the LSF
  bias this holds VIO up when commanded to 0 (strip: ~0.55 V); `VIO_DISCH` (330R) brings it to ~40–85 mV.
- J701 order: `+VBUS_HDR` away from USB3 D+/D-; USB3 pair between GND pins (e.g. 6 GND, 7 D+, 8 D-, 9 GND,
  10 `+VBUS_HDR`, 11 RL1, 12 RL2).
- Silk: "IO ±20 V", "VBUS ≤ 20 V". Firmware: header VBUS off by default; above 5 V only on an explicit request.
- Full lines: VIO must be within 5 % of the target's level (io_protection README "VIO tolerance sweep"); the lite
  line (PB1) has no such limit, its gate reference does not see VIO at all.
- Don't bias VIO low on purpose to speed up receive: it doesn't (io_protection README "VIO offset vs receive rate"), and it costs transmit margin instead, worst at 1.2 V.
- One FET part per board for Q703/Q706/Q708/Q710/Q711: pass Q710 (H line 1), Q703B + Q711B (2), Q706 (3); references Q708A, Q711A, Q703A (GREF_1..3); Q708B is `VIO_DISCH`. The references track the pass
  FETs' Vth (±100 mV in s31), so FETs of two part numbers are never mixed, not even across reels.
  Schematic field `Match` = "GPIO-FET" on the five; Q705 (lite line, reference and pass in one package) is free.

- R720/R728/R737 22R ∥ R742/R743/R744 22R (11 R) and R913/R914 22R (N12 push-pull translators): BOM-line merges to reuse stocked values.
- Re-simulated as `--set` overrides (io_protection README "s31" and "s28", 11 Nov 2026): no new fails.

## N15 · Firmware notes

- Pump first: `CP_PWM` (PA6) runs whenever the board is up; start it before raising VIO or enabling the LSF
  (VREF_B ≥ VIO + 0.8 V needs `+VAUX`). Pump stopped: VIO sags, header lines pass only ~2.5–2.95 V (N13, N14).
- `VIO_DISCH` (P6): on at reset; release before raising VIO (else a 10 mA preload); set it when VIO goes to 0
  (floor ~40–85 mV from the bias currents).
- `SBU_OD_EN` (P5): open drain only, never driven high; after release the LSF bias needs ~20 ms (200K × 100 nF).
- LXC DIR low (transmit) only with `SBU_PU_EN` off and `SBU_OD_EN` low (N12).
- `MCU_PU_EN` (PB12): SBU 3.3K and header 3 × 1.8K pull-ups together; high-Z to read a target's level. Sources up
  to ~5.5 mA into the header lines.
- `PD_EXT_IO` (PA1, DB_INT): enable the internal pull-down early.
- R220 fitted (Ra): while VCONN is up keep PB2 a digital input, not analog; PF1 sinks ~6 mA (N4).
- PB1 (lite line) ADC: SMP ≥ 39.5 cycles, 0..3.0 V. PB3–PB5 have no ADC; target level is read on the SBU pins.
- Header VBUS: off by default; above 5 V only on an explicit request with a host warning; off on PD Accept.
- INA181 (FW-9): offset at 0 A at VBUS 5 and 20 V, interpolated by the measured VBUS (PA3 / PA5); one gain point
  at 2–3 A. Leaves ~±20 mA.
- U601 limit (R605 + R608 = 51.7K, ~5.45–6.9 A) acts only VINT → plug; the other direction needs the firmware guard.

## N16 · Plug Ra for e-cable emulation (Q501)

Off as built; a user opts in with JP201. No spare MCU pin, so it borrows LED_RED.

Makes Portwright, plugged straight into a DUT, look like an e-marked cable.

- B5 only: a plug has one CC (A5); B5 is the plug's VCONN pin, where a cable's Ra and e-marker sit, whatever the
  orientation. The DUT sees Ra on its other CC and, if it is a source or DRP, drives VCONN and sends SOP'.
- U501 CC2 system side → R505 1K → Q501 BSS138W → GND. Gate `PLUG_RA_EN`: R506 10K pull-down, JP201 to LED_RED (PD0).
  JP201 open: FET off, nothing on B5. Bridged: firmware drives LED_RED as RA_EN; the red LED shows Ra on.
- Unlike R220 (N4), keeps the 4K7 Rd on B5 for the Rd/Rd debug accessory, and needs no PF1 sink current.
- On the TPD system side: Ra is seen only while U501 is powered and enabled (OVP FET closed).
- VCONN (≤ 5.5 V) then reaches PB2 through U501 and R504: keep PB2 a digital input, not analog (N4, N15).
- No receptacle Ra: through a C-to-C cable the far source never sees it (each plug's B5 ends at its own Ra or
  e-marker; only the CC wire runs through).
- ~~Receptacle VCONN strap (e-marker cable tester): +3V8_DCDC → JP401 → 22R → RB751S40 → U401 CC2 system side.~~
  Dropped 12 Nov 2026: without the comms USB on that port it is of little use; moved to the PD daughter board.

## N17 STM32 G0 _N variant

PC6 must be driven low, PC7 high or left high-Z. This is to support both variants for better sourcing options.

## N18 · PA7: slide switch and button on one ADC pin

`USER_SW_BTN` (PA7): R217 10K up to +3V3_LDO, C207 100 nF filter (τ 1 ms), SW201 slide switch to R218 470K, SW202
button to R219 10K. The button also drives Q204 → BOOT0 (N12).

| Slide switch | Button | PA7 |
|---|---|---|
| off | released | 3.30 V |
| on | released | 3.23 V |
| off | pressed | 1.65 V |
| on | pressed | 1.63 V |

- R218 470K, not 75K: with 75K the switch put Q204 at Vgs −0.39 V, its Vth, and a few µA lifted BOOT0 through R209
  1M (worse warm, Vth −2 mV/°C). At 470K Vgs is −0.07 V.
- Thresholds: > ~3.265 V switch off, ~2.4–3.265 V switch on, < ~2.4 V button pressed. ~86 counts between the two
  released states; average 4–8 samples.
- Firmware:
  - The switch can't be read while the button is held (17 mV apart): keep the last switch state, read again on
    release and report a change then. Outside code sees the switch as usual, a change made with the button held
    arrives at release.
  - Debounce: a press or release sweeps PA7 through the "switch on" band (C207). Take a new switch state only after
    it is stable ~5–10 ms.
  - Started with the button already held: switch state unknown until release; report the last saved state or
    unknown. Held at power-on boots the ROM instead (nBOOT_SEL = 0).

## N19 · VBUS overvoltage: TVS, U601 OVP, firmware guard ⚠️

U601 AOZ1375DI is rated 3.4–23 V operating, 28 V abs max on VBUS/VINT/CSP/CSN; D401/D501 clamp VBUS.

- D401/D501 SMF20A (was SMF22A): VBR 22.2 V min, 32.4 V at 6.2 A (10/1000 µs), several makers, same footprint.
  Above 28 V only at amps: hot-plug ringing (a few A for µs, damped by C601/C607 10 µF) stays around 26–28 V.
  Flat clamps that hold 28 V (TI TVS2200, ST ESDA24P140, Semtech TDS2211P) are single-source: not used.
- SMF20A leakage: 1 µA max at 20 V; at 21 V (20 V PD + 5 %) unspecified, tens of µA worst case, ~1 mW.
- Avalanche TVS do not latch; never use a snap-back ESD/thyristor part on VBUS (holding voltage below VBUS latches).
- U601 OVP is 24 V (R602 10K, ≤ 20K; Table 1 has only 24 / 17.4 / 10.4 / 6.4 V), above the 23 V operating maximum.
- Firmware guard: watch VBUS_RCPT_S (PA3) and VBUS_PLUG_S (PA5); above ~22 V for a few ms, drop U601 EN and the
  header VBUS (Q702), log it, report to the host. Covers a slow or misbehaving source between 23 and 24 V; not a
  transient (ms, not µs).
- 🔍 Bench: hot-plug a 20 V PD charger with a 1–2 m cable on J401 and a 20 V source on J501, scope VBUS at U601.

