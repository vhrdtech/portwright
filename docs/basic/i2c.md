---
level: basic
icon: lucide/cable
---

# I2C on the plug

Many small chips, such as temperature sensors, EEPROMs, and power monitors, talk over I2C. Portwright can be the
controller of an I2C bus on the [[plug]]'s SBU pins or on the header. A script can then read a sensor on the
[[device under test]], check what an EEPROM holds, or set a register. This page shows how to
find the devices on a bus, read and write them, and when to switch on Portwright's pull-ups. I2C has not yet been
tried with a device on a board.

## What I2C is

I2C is a two-wire bus. The controller drives the clock line, SCL, and the controller and the devices take turns on
the data line, SDA. Every device has a 7-bit address, such as `0x48`, and answers only to it. A device acknowledges each
byte it receives by pulling SDA low. A missing acknowledgement means that no device has that address, or that the
device is busy.

Neither line is ever driven high. A device or the controller pulls a line low, and a resistor to the supply, the
pull-up, brings it back high. Every bus therefore needs pull-ups somewhere, usually on the board with the devices.

<figure class="vz-figure" id="fig:i2c-bus" markdown="0">
--8<-- "docs/figures/i2c_bus.svg"
<figcaption>The I2C bus on the plug. Portwright's controller and two devices share SCL and SDA, and switchable
pull-ups in Portwright pull both lines up to VIO.</figcaption>
</figure>

Portwright has two I2C buses:

| Bus | SCL | SDA | `--bus` |
|---|---|---|---|
| Plug | SBU1, or SBU2 when the cable is flipped | SBU2, or SBU1 when the cable is flipped | `plug`, the default |
| Header | H1 of the header J701 | H2 of the header J701 | `header` |

Both run at the [[VIO]] level, which is off when Portwright starts unless you saved a level. Set VIO to the
I/O voltage of the device as
[setting the signal level](serial_console.md#setting-the-signal-level) shows. The buses run at 100 kHz by default;
`--speed` takes [[fact:i2c.clock-sbu.min]] to [[fact:i2c.clock-sbu.max]], given in hertz, for example `--speed 400000`.

## Finding the devices on a bus

The command `pw i2c scan` asks every address in turn and lists those that acknowledge. Here the [[plug]] carries a
sensor board with a temperature sensor at `0x48`:

```console
--8<-- "docs/generated/basic/i2c/scan.txt"
```

With `--format json`, the addresses are decimal numbers, so `72` is `0x48`.

The plug bus follows the cable orientation as the [serial
console](serial_console.md#how-the-transmit-and-receive-lines-flip) does, but it cannot detect it: an idle I2C bus holds
both lines high. With the orientation setting `auto`, the bus therefore takes the normal orientation, SCL on SBU1. When
a scan finds nothing and the cable is flipped, set the orientation with `pw sbu orientation swapped` and scan again.

## Reading a register

Most I2C chips keep their data in registers. To read one, the controller first writes the register number, then reads
the bytes of the register. The `--reg` option of `pw i2c read` does both in one transfer. The sensor's register 0
holds the temperature, and register 1 holds its configuration:

```console
--8<-- "docs/generated/basic/i2c/read.txt"
```

The bytes are printed in hexadecimal, and `--format json` gives them as decimal numbers. This sensor stores the
temperature in the upper 12 bits of the register, in steps of 0.0625 °C. A reading of `17 70`, for example, is
`0x177`, which is 375 steps or 23.4 °C.

## Writing to a device

The command `pw i2c write` sends bytes to a device. For most chips, the first byte is a register number and the rest is
its new value. The first command below writes `0x60a0` to the configuration register. Many chips also remember the last
register number written, so a write of the number alone selects the register that a plain read returns next:

```console
--8<-- "docs/generated/basic/i2c/write.txt"
```

A successful write prints nothing. The last read returns the temperature register again.

## When a device does not answer

A read or write to an address where no device acknowledges ends with [[exit code]] 4. The message says which byte was
not acknowledged; byte 0 is the address:

```console
--8<-- "docs/generated/basic/i2c/missing.txt"
```

Check the address in the chip's datasheet first. Some datasheets give an 8-bit address that includes the read or write
bit. Shift it right by one bit to get the 7-bit address that `pw` takes.

## Switching on the pull-ups

A board with I2C chips usually has its own pull-ups. A bare chip on a breakout board has none, and without pull-ups the
bus does not work. For the bus on the [[plug]], Portwright can add pull-ups of [[fact:sbu.pull-ups-device.typ]] to
[[VIO]]. The command `pw sbu pullups on` switches them on, and `pw sbu pullups off` switches them off again:

```console
--8<-- "docs/generated/basic/i2c/pullups.txt"
```

The pull-ups need [[VIO]], so set it first. They stay on until you switch them off or `pw sbu release` frees the SBU
pins. The console and an SWD session on the same pins refuse them, and both switch them off when they start. Switch
them on only when your board has no pull-ups of its own. Two sets in parallel draw more current while a line is low. A
small chip may then fail to pull the line low enough.

## The header bus

The header bus works the same way on H1 and H2, which the header UART uses otherwise. The `pw` tool has no command for
pull-ups on the header bus, so your board must have its own. Here nothing is connected to the header, and the scan finds
nothing:

```console
--8<-- "docs/generated/basic/i2c/header.txt"
```

## Try it: I2C on the header and the plug

The lab [I2C on the header and the plug](https://github.com/vhrdtech/portwright/tree/main/labs/i2c-on-the-plug) wires a
sensor breakout to the header J701, scans the bus, reads the chip's identity register, and reads a temperature.
