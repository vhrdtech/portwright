---
level: basic
icon: lucide/circuit-board
---

# GPIO and analog inputs

Some tests need a plain digital signal. Examples are a pin that holds a board in its bootloader, a busy line that a
script reads, or a wake-up pulse. Other tests need a voltage. Portwright has GPIO pins on the [[plug]]'s SBU pins and on
the header J701, and its ADC measures voltages. This page shows how to drive and read the pins with `pw gpio` and how to
read the analog inputs with `pw adc`.

<figure class="vz-figure" id="fig:gpio-header" markdown="0">
--8<-- "docs/figures/header_pinout.svg"
<figcaption>The header J701. Pins 1 to 4 are the signal lines H0 to H3; the others carry power, ground, USB, and the
relay contact.</figcaption>
</figure>

A GPIO pin has one of these modes:

| Mode | What the pin does |
|---|---|
| `off` | Nothing: the pin floats, as at power-up. |
| `input` | Reads the level that something else drives. |
| `output` | Drives high or low. |
| `open-drain` | Drives low, or lets go for a pull-up to bring the line high. |

An input or open-drain pin can also have a weak internal pull-up or pull-down, set with `--pull up` or `--pull down`.
It holds the line at a known level while nothing else drives it.

## The plug's SBU pins

The SBU pins of the [[plug]], `sbu1` and `sbu2`, become GPIO pins when the console, I2C, and SWD leave them free. They
work at the [[VIO]] level, which `pw vio set` changes, as
[setting the signal level](serial_console.md#setting-the-signal-level) shows. Below, the first command sets VIO, the
second makes SBU1 an input, and the third reads it. The last two drive SBU2 high and then toggle it low:

```console
--8<-- "docs/generated/basic/gpio_adc/sbu.txt"
```

Every command prints the pin's state afterwards: its mode, its pull, the level that it drives, and the level that it
reads. The command `pw gpio write` makes a pin an output if it is not one already. The command `pw gpio toggle` changes
the level of an output and refuses a pin that is not an output. The command `pw gpio status` shows every pin, and
`--format json` gives the same for a script.

Portwright connects the two SBU pins through one of two circuits. One drives a pin high and low; the other serves
open-drain pins and the internal pulls. While one SBU pin has the mode `output`, the other can therefore be an `output`
or an `input` without a pull. Portwright refuses an open-drain pin or a pull beside it, with [[exit code]] 4.

The SBU pins have one user at a time. While `pw gpio` has them, the console, I2C, and SWD cannot start, and while one of
those runs, `pw gpio` refuses the pins. To give the pins back, set both to `off`:

```console
--8<-- "docs/generated/basic/gpio_adc/sbu_off.txt"
```

Like the console, a pin that drives high can power an unpowered device through its input protection. Switch on the
device's power before you drive a pin high.

## The header pins

The header has four pins for your own signals, H0 to H3, where [[fig:gpio-header]] shows them. The command `pw gpio`
reads and drives them by those names, the same way as the plug's `sbu1` and `sbu2`. Each pin withstands
[[fact:operating.header-io.min]] to [[fact:operating.header-io.max]] from outside, powered or not.

H1 to H3 work at the [[VIO]] level, the same as the plug's SBU pins, and H0 always works at
[[fact:header.level-h0.typ]]. As on the [[plug]], power the board on the header first, or a pin that drives high feeds
it.

H1 and H2 belong to the header UART from power-up, so `pw gpio status` shows them as `used by uart`. Writing one of
them or setting its mode stops the UART and hands both pins to `pw gpio`. When both are `off` again, the UART has them
back. The header I2C bus (`pw i2c --bus header`) uses the same two pins and refuses while `pw gpio` has them.

H0 is the only header pin with an analog input, the ADC channel `h0`. A read of that channel fails while `pw gpio` has
the pin:

```console
--8<-- "docs/generated/basic/gpio_adc/header.txt"
```

The commands are the same as on the SBU pins:

- `pw gpio write` makes a pin an output at a level.
- `pw gpio mode` with `input --pull up` makes it an input with the internal pull-up.
- `pw gpio mode` with `off` lets go of it.

## Watching pins for edges

A test often needs to know when a signal changed, not only its level now. Examples are the length of a reset pulse, the
time between two events, or a pulse that is too short to catch with `pw gpio read`. The command `pw gpio watch` prints a
line for every edge, which is a change of the level from low to high or from high to low. Portwright catches the edges
itself and stamps each one with its own clock, so the delays of USB and of the computer do not change the times.

Below, a push button connects H0 to ground. The first command makes H0 an input with a pull-up, so the pin reads high
until the button is pressed. The option `--count 4` ends the watch after four edges:

```console
--8<-- "docs/generated/basic/gpio_adc/watch.txt"
```

The first column is the time in seconds since Portwright started. If it ran for more than 71 minutes before the
watch, the count begins at a later point; the times between edges are right in any case. The button was pressed once, but its contact bounced:
it opened again after 180 µs and closed for good 240 µs later. The last line is the release, about 110 ms after the
press.

The option `--edge falling` or `--edge rising` prints only the edges in that direction, and `--duration 10s` ends the
watch after a time. With several pins, such as `pw gpio watch h0 h3`, each line names its pin. For a script,
`--format jsonl` prints a JSON object per line:

```console
--8<-- "docs/generated/basic/gpio_adc/watch_jsonl.txt"
```

A pin gives its edges in the modes `input`, `output`, and `open-drain`. An output reports its own edges. When a pin is
set to `off`, or another function takes it, the watch ends with an error.

Portwright limits how fast it takes edges, so that a fast signal cannot delay its other work. It takes at most 64 edges
of a pin in 10 ms and keeps up to 32 of them while the USB link is busy. It drops the edges beyond that, and `pw` prints
a warning such as `at least 12 edge(s) on h0 lost`. The number is a lower limit, because the hardware cannot count
pulses that come faster than Portwright handles them.

The option `--interval 100ms` reads the levels every 100 ms instead and prints them when one has changed. It misses
shorter pulses, but it also works for a pin that another function uses, such as the header UART's H1.

## Reading the analog inputs

The ADC measures the voltages that Portwright watches for itself, the [[plug]]'s SBU pins, and the header's H0. Each
channel has a name:

| Channel | What it measures |
|---|---|
| `vbus_in` | The computer's VBUS at the [[receptacle]], in V |
| `current` | The current to the device under test, in A |
| `vdda` | The supply of the microcontroller's analog parts, in V |
| `temperature` | The microcontroller's temperature, in °C |
| `button` | The button's input: near 0 V while it is pressed, in V |
| `h0` | Pin H0 of the header, in V |
| `sbu1`, `sbu2` | The plug's SBU pins, in V |
| `vbus_plug` | The VBUS at the [[plug]], in V. |

The command `pw adc read` takes the names of the channels to read and prints each value with its unit and the
converter's raw 12-bit code. Here a phone charges from the plug at about 1.4 A:

```console
--8<-- "docs/generated/basic/gpio_adc/adc.txt"
```

Without a name, `pw adc read` reads every channel. It leaves out `h0`, `sbu1`, and `sbu2` while another function uses
the pin, and `sbu1` and `sbu2` also while VIO is off. Here a board on the plug has no power yet:

```console
--8<-- "docs/generated/basic/gpio_adc/all.txt"
```

The command `pw adc list` shows every channel with its index and unit. The word `nominal` there means that the values
come from the converter's nominal scale. On a Portwright with a
[calibration](../nomicon/power_path.md#meter-calibration), the channels of the meter say `calibrated`.

For a measurement over time, use the [meter](measuring_current.md), which samples VBUS and the current much faster and
without gaps. The command `pw adc` is for a single reading in a script.

## Measuring the SBU pins and H0

The SBU pins and H0 tell you about the device under test without a probe. An SBU pin shows whether a UART line idles
high, which means that the device runs and that its I/O has power. H0 measures any voltage up to
[[fact:analog.range-h0.max]] on a wire from the device, for example one of its supply rails.

Below, a development board is on the plug. Its UART sends on SBU2, and a wire goes from its 1.2 V core supply to H0.
The SBU pins need [[VIO]], so `pw vio set` comes first. Before
`pw power on`, every pin reads 0 V. After it, SBU2 sits at the board's 3.3 V I/O level, H0 at its core supply,
and `vbus_plug` shows the VBUS that the board gets:

```console
--8<-- "docs/generated/basic/gpio_adc/pins.txt"
```

The ADC reads a pin only while no other function has it. A read of `sbu1` or `sbu2` fails while the console, I2C, SWD,
or `pw gpio` uses the SBU pins, and a read of `h0` fails while `pw gpio` has H0. Each fails with [[exit code]] 4 and
names the function that has the pin. The SBU pins sit behind a level shifter that needs [[VIO]], so a read of
`sbu1` or `sbu2` also fails while VIO is off.

## Try it: Header GPIO and ADC

The lab [Header GPIO and ADC](https://github.com/vhrdtech/portwright/tree/main/labs/header-gpio-adc) uses the header
pins as a small input and output board. It lights an LED, reads a button, and measures a battery's voltage through a
divider.
