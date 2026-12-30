---
level: nomicon
icon: lucide/route
---

# The power path

The power path is the copper and the parts between the computer's VBUS and the [[device under test]]'s VBUS. It switches
the device's power, limits it, and measures it. This page follows the path through the board and explains each part. It
says what the part does by itself, what the firmware adds, and where the numbers on the earlier pages come from.

## The parts on the path

VBUS enters at the [[receptacle]], passes a load switch and a shunt resistor, and leaves at the [[plug]]. A load
switch is a chip with power transistors inside that connects or disconnects a supply line on command. A shunt is a
resistor with a small, exact value: the voltage across it tells the current through it. [[fig:power-switch]] shows
the path and the parts that set its behaviour:

<figure class="vz-figure" id="fig:power-switch" markdown="0">
--8<-- "docs/figures/power_switch.svg"
<figcaption>The load switch U601 switches VBUS, and the resistors and capacitors on its pins set its limits. The
shunt R606 and the amplifier U602 measure the current for the microcontroller.</figcaption>
</figure>

[[fig:vbus-path]] shows where the load switch, the shunt, and the amplifier sit on the board, if you want to find
them with a probe:

/// board | b153
    view: vbus
    caption: The load switch U601, the shunt R606, and the amplifier U602 sit in the plug half of the board.
    label: fig:vbus-path
///

| Part | Value | What it does |
|---|---|---|
| D401, D501 | SMF20A | Suppressor diodes: absorb the voltage spikes of plugging in a cable. |
| U601 | AOZ1375DI-02 | Load switch: switches VBUS and opens on overvoltage, a short circuit, or overheating. |
| R606 | 5 mΩ, 1 W | Shunt: carries the full VBUS current. |
| U602 | INA181, gain 50 | Amplifies the voltage across the shunt for the microcontroller. |
| R801, R802 | 10 kΩ, 1.62 kΩ | Divider: brings the receptacle VBUS into the microcontroller's input range. |

The load switch has a pin named `VBUS` on the computer's side and a pin named `VINT` on the device's side. The shunt
sits between `VINT` and the plug, so the meter sees every current that reaches the device or comes back from it.

## Turning the switch on and off

The switch conducts while its enable pin `EN` is high. The microcontroller drives `EN` through the signal `PWR_EN`, and
a 10 kΩ pull-down, R601, holds `EN` low whenever nothing drives it. So the device's VBUS stays off at power-up and during
a reset, as [the page on limits](../intro/limits.md) promises.

A debugger that halts the microcontroller is a different case, because the pins keep their levels then. `PWR_EN` is the
output of a timer, and the firmware sets this timer to disable its outputs while the core is halted. The timer then
drives `PWR_EN` low, and the device's VBUS goes off. This is not verified on a board, so turn the device's VBUS off
before you halt the microcontroller.

When the core runs again, the timer can drive `PWR_EN` high. The firmware therefore compares this timer with a second
one that runs on during a halt. When the two disagree, the firmware turns VBUS off within about 14 ms, and
`pw power status` shows a fault until you turn VBUS on again. The firmware misses a halt when the debugger stops the
second timer too, or when the halt lasts within 20 µs of a multiple of 65.536 ms.

A transistor, Q601, also pulls `EN` low when the `INHIBIT` pin of the extension socket is high, so an add-on board can
force VBUS off.

The switch turns on slowly on purpose. A device's input capacitors draw a large current when VBUS appears at once,
and that surge can reset the computer's port. Two capacitors on U601's soft-start pin set how fast VBUS rises: C604
(1 nF) and C606 (330 pF). The datasheet gives the rise time for a supply of V volts and a capacitance C as
t = (V / 24 V) × (C / 2.3 pF) µs. With 1.33 nF, this gives:

| VBUS | Rise time |
|---|---|
| 5 V | About 0.12 ms |
| 20 V | About 0.5 ms |

Before the rise, the switch waits. The datasheet measures about 1.6 ms from `EN` to the start of the rise, at 20 V
with 1 nF and a 68 µF load. You see both times in `pw power pulse`: the dropout lasts longer than the time VBUS is
off, because VBUS has to rise again.

<figure class="vz-figure" id="fig:switch-pulse-timing" markdown="0">
--8<-- "docs/figures/power_pulse_timing.svg"
<figcaption>A pulse of 1 ms on the enable pin keeps VBUS at the plug low for longer: the switch waits, then rises
slowly.</figcaption>
</figure>

## What the switch does by itself

U601 protects the device without any help from the firmware. It watches for four faults:

- **Overvoltage.** R602 (10 kΩ) on the `POVP` pin sets the overvoltage limit to 24 V. If either side of the switch
  rises above it, the switch opens within about 1 µs. This is the switch's own OVP.
- **Short circuit.** When the voltage across the switch reaches about 75 % of the supply, the switch opens. This
  works in both directions, but only once the soft start has ended.
- **Overheating.** At 140 °C inside the chip, the switch opens.
- **Current limit, toward the computer only.** U601 limits the current only when power flows from its `VINT` pin to its
  `VBUS` pin. On Portwright, that is from the device back to the computer. R605 (47 kΩ) and R608 (4.7 kΩ) on the `ILIM`
  pin set this limit. The datasheet's formula, 160 / R in kΩ, holds for a 10 mΩ shunt, and the 5 mΩ shunt doubles it to
  about [[fact:vbus.current-to-computer.typ]].

So in the usual direction, from the computer to the device, the switch has no current limit of its own. A device that
draws too much meets the [[power guard]] in the firmware, the hardware cut described below, and the short-circuit
protection. The datasheet of U601 rates the switch for [[fact:abs.vbus-current.max]], but Portwright is a
[[fact:operating.vbus-current.max]] device: the power guard refuses a trip current above 3.3 A, the
[[fact:operating.vbus-current.max]] rating with a margin. The limit of about [[fact:vbus.current-to-computer.typ]] acts
in hardware, toward the computer only. It is not a rating.

After a fault, U601 latches off. The suffix -02 of the part number selects this behaviour; the -01 version would
turn on again by itself after 64 ms. The switch then pulls its fault output `FLT` low.

The firmware reads `FLT` at each measurement, and two low readings in a row count as a fault, so the short dip during
the soft start does not. The command `pw power status` then shows the [[plug]]'s VBUS as `fault`. Setting a mode again
re-arms the switch.

The 24 V limit sits above what the switch can stand for long: U601 runs from 3.4 V to 23 V and survives 28 V at most.
The suppressor diodes cover the gap for short spikes. They start to conduct at 22.2 V at the least and hold a spike of
6.2 A at 32.4 V. This is why the [limits page](../intro/limits.md) asks you not to apply more than
[[fact:abs.vbus.max]].

## Four layers of protection

The parts above and the firmware protect the device in layers, from slow to fast:

| Layer | Reacts in | Protects against |
|---|---|---|
| [[power guard]] in the firmware | About [[fact:vbus.guard-reaction.typ]] | The limits you set: voltage, current in either direction, and power. |
| Hardware cut | About [[fact:vbus.comparator-cut.typ]] | A current toward the device above [[fact:vbus.comparator-threshold.typ]], the default threshold. |
| U601 | Microseconds to 1 ms | Overvoltage above 24 V, a short circuit, and overheating. |
| D401, D501 | Nanoseconds | Spikes from plugging in a cable. |

The [[power guard]] is the only layer that knows your limits. It runs on each new measurement, about every
[[fact:vbus.guard-reaction.typ]], and it checks the highest voltage and the largest current of all samples since the
last measurement. So it sees a short rise between two measurements too. It still cannot stop a short circuit: by the
time it acts, U601 has already opened.

The hardware cut sits between the two. A comparator in the microcontroller watches the output of the current amplifier
and compares it with a threshold. When the current toward the device stays above [[fact:vbus.comparator-threshold.typ]]
for about [[fact:vbus.comparator-cut.typ]], a timer pulls `PWR_EN` low, with no software in the path. The wait lets the
short surge pass that a device's capacitors draw when you plug it in. The cut works in every mode, also in the On mode,
which has no current limit. The plug then stays off until you set a mode again, and `pw power status` shows
`tripped (over-current, cut in hardware)`.

The command `pw settings set plug_vbus_cut_current 4A` moves the threshold, from [[fact:vbus.comparator-threshold.min]]
to [[fact:vbus.comparator-threshold.max]]. It is not a rating: Portwright stays a [[fact:operating.vbus-current.max]]
device.

## How the meter measures current

The current through the 5 mΩ shunt makes a small voltage across it: 5 mV per ampere. U602 amplifies this voltage 50
times, to 250 mV per ampere, and adds it to a reference of 1.65 V, half the 3.3 V supply. Current toward the device
pulls the output below the reference, and current back from the device pushes it above. The microcontroller's
ADC reads the output on pin `PB0`.

<figure class="vz-figure" id="fig:meter-chain" markdown="0">
--8<-- "docs/figures/meter_chain.svg"
<figcaption>The shunt, the amplifier, and the ADC turn the current into a voltage that the firmware reads. Current
toward the device pulls the output below the reference.</figcaption>
</figure>

For example, a phone that charges at 1.4 A makes 7 mV across the shunt. U602 turns this into 350 mV, so `PB0` sits at
1.30 V. The firmware works backward: 1 mV at `PB0` is 4 mA. The output can swing 1.65 V each way, which gives the
meter's range of [[fact:meter.current-range.min]] to +[[fact:meter.current-range.max]].

The firmware measures the reference as the ADC's own supply divided by two, not as a fixed 1.65 V. U602's reference
comes from the same 3.3 V supply through two equal resistors, R603 and R604. When the supply drifts, the reference
and the ADC's scale drift together, and the reading stays right. Such a measurement is called ratiometric.

## How the meter measures voltage

The voltage comes from the divider R801 and R802, which divides the [[receptacle]] VBUS by 7.17. The ADC reads the
result on pin `PA3`:

| VBUS | At `PA3` |
|---|---|
| 5 V | 0.70 V |
| 20 V | 2.79 V |
| [[fact:meter.voltage-range.max]] | 3.3 V, the ADC's full scale |

The firmware corrects the ADC's scale with the microcontroller's internal reference voltage, which the chip maker
measures in the factory.

So the meter's voltage is the computer's VBUS, before the switch. The board has the same divider on the [[plug]] side.
Its voltage is the line `volts` of `pw power status`. It shows a voltage drop over the switch, or a device that feeds
VBUS while the switch is off.

## From samples to readings

The ADC measures its inputs in a fixed sequence:

1. The computer's VBUS
2. The [[plug]]'s VBUS
3. The input of the button and the slide switch
4. The current
5. The chip's temperature
6. Its internal reference

The ADC converts each input 32 times and averages the results in hardware, and one full sequence takes about
714 µs. That makes about 1,400 samples per second for each input. The `--samples` option of `pw power watch` shows
each sample with its time on the [[dongle]]:

```console
--8<-- "docs/generated/nomicon/power_path/samples.txt"
```

The simulated dongle of this transcript sends one sample per millisecond. A real dongle sends them about every
714 µs.

A reading is the average of the samples over a window, 10 ms by default. The window smooths out the noise of single
samples, as the readings of `pw power watch` without `--samples` show:

```console
--8<-- "docs/generated/nomicon/power_path/readings.txt"
```

The guard does not wait for a reading. It runs once per batch of 20 sequences, about every 14 ms, and looks at the
peak values of that batch.

With a trip delay (`pw power on --trip 0.3 --trip-delay 50ms`), the guard leaves the current and the power out while the
delay runs. A batch that began before the delay ended can still hold the inrush, so the guard leaves them out there too.
A delay shorter than a batch therefore acts until the end of the batch. The voltage checks, the check for a current from
the device, and the hardware cut run from the first moment.

One rule applies in every mode. When the computer's or the plug's VBUS stays above 22 V for 3 ms, the guard turns off
the VBUS of the plug and of the header, because the switch on the board is made for no more than 23 V. With the
batches, that takes [[fact:vbus.over-voltage-cut.min]] to [[fact:vbus.over-voltage-cut.max]] from the rise.

A second rule protects the computer. U601 blocks current from the device only while it is off, so the guard keeps it
off while the plug's VBUS is more than 1 V above the computer's. The difference counts when it lasts for 3 ms. The
guard then refuses to turn VBUS on, and a power cycle leaves VBUS off. `pw power status` then shows
`tripped (the device has VBUS above the computer's)`.

A power cycle uses only a batch that was measured completely with the switch off. It waits for that batch, so an off
time below about 28 ms becomes longer. `pw power pulse` keeps its exact time and uses the last batch, so a short pulse
does not find a device that began to supply VBUS shortly before.

The margin of 1 V covers the error of the comparison. Both voltages go through the same ADC, so the difference comes
from the resistors of the two dividers. With resistors of 1 %, the two readings can differ by up to 0.18 V at 5 V and by
0.77 V at 22 V. The command `pw settings set plug_vbus_reverse_margin 2V` moves the margin, from 0.8 V to 5 V.

The time of 3 ms covers the turn-on of U601. The switch needs about 1.6 ms until its output starts to rise and up to
0.6 ms for the rise itself. During that time, the plug can still hold a charge from before.

This rule has a limit. While U601 conducts, it ties both sides together with about 18 mΩ, so the two voltages are
almost equal even when current flows back. The rule therefore works before the switch turns on, and after U601 has
opened by itself. Against a current that flows back through a closed switch, use a trip current: `pw power on --trip 2A`
limits both directions.

## Meter calibration

Every board has small errors in its meter. They come from these parts:

- The shunt and the voltage divider, through the tolerance of their resistors
- U602, through an offset of its own
- The two resistors of the reference divider, through their tolerance

Without correction, a meter can read a few milliamperes with no current flowing.

A calibration corrects two numbers per input. The offset is the reading at zero, and the gain is the factor between
the true value and the reading. The offset of the current changes with VBUS. The firmware knows it at 5 V and at 20 V,
and it interpolates between the two by the measured VBUS.

A board without a calibration uses the nominal values from the schematic, and it says so: the property `calibration`
of the meter reports `calibrated` as false. In the Rust library, `meter().calibration()` returns it with the offsets
and gains in use. The command `pw adc list` shows the same as `nominal` or `calibrated`.

### Calibrating a board

You need a reference meter that is better than the dongle's, a load, and a supply that can give 5 V and 20 V. The
reference meter reads VBUS at the receptacle, VBUS at the plug, and the current to the load.

1. Switch plug VBUS on without a load, at 5 V.
2. Read the reference meter and add a point to a file:
   `pw power calibrate point board.jsonl --vbus-in 5.021 --plug 5.020 --current 0`.
3. Connect a load of 2 A to 3 A and add a second point with the new readings.
4. Do the same at 20 V, without the load and with it.
5. Run `pw power calibrate show board.jsonl`. It prints the offsets, the gains, and the error that is left at each
   point. It also prints what your points leave open.
6. Run `pw power calibrate write board.jsonl` to store the constants in the board.

The two voltages have a purpose. The command accepts points at 5 V alone, and then it warns about these limits:

- VBUS is calibrated only near 5 V. An offset looks like a gain there, and the error grows with the voltage. For
  example, a board with an offset of 80 mV then reads 20 V as 19.76 V. Without a calibration, it reads 20.08 V.
- The current offset from 5 V applies at every voltage. A point with a load at 20 V does not count for the current
  unless there is a point without a load at 15 V or more.

The command also warns when a voltage or the gain of the current rests on a single point. Nothing can check such a
point, so a wrong number in it goes into the calibration. Add a second point at about the same voltage or with another
load.

When an error above 20 mV or 20 mA is left, a value was probably read or typed wrong. The command then refuses the file
and names every point above that limit. More than one point can be named, because a wrong point pulls good ones along.
Each line of the file is one point, in the order in which you added them. Delete the line of the wrong point and measure
it again.

The file contains the board's identifier, so its constants cannot go into another board. The aim is an error of about
±[[fact:meter.current-offset.typ]]. Nobody has measured it on a board yet.

A board keeps its calibration in its own flash. An update of the firmware and a reset of the settings leave it alone.
The command refuses a board that has one already, also when the firmware cannot use the stored one. To calibrate again,
measure new points and add `--replace`.

### What a wrong calibration can do

The guard compares calibrated values with your limits. A calibration that is wrong therefore moves the point where the
guard cuts VBUS. Four things limit this:

- The firmware refuses an offset above 100 mV or 300 mA, and a gain correction above 3 % for a voltage or 5 % for the
  current. If the readings without a calibration are exact, a guard set to 21 V then cuts at 21.75 V at the latest, and
  one set to 3.3 A at 3.78 A. The error of the board itself adds to that. A board that reads 2 % low cuts at 22.19 V
  and 3.85 A.
- The cut at 22 V, which protects the switch, works on the converter's own numbers and ignores the calibration.
- The cut of an over-current in hardware ignores it too.
- The stored values carry a checksum. When they are damaged, the board uses the nominal values.
