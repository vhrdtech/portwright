---
level: basic
icon: lucide/cable
---

# I2C on the plug and the header

This page will teach you to scan an I2C bus, read a register and write one, on the plug's SBU lines or on the header.

## Which pins

`pw i2c` has two buses, chosen with `--bus`:

| `--bus` | Lines | Taken from |
|---|---|---|
| `plug` (default) | the plug's SBU lines, through the level shifter | the SBU owner: SWD, UART and USB-over-SBU refuse while it runs |
| `header` | H1 (SCL) and H2 (SDA) of the header | `uart[1]`, which has them by default and gets them back |

Each command makes the bus a master for its own duration and lets go of the pins after, so the SBU and the header UART are free again when it returns. The speed is `--speed HZ`, 100 kHz by default, 10 kHz to 400 kHz. The plug has pull-ups of its own, switched with `pw sbu pullups on`: turn them on when the board you probe has none.

## A sensor board on the plug

Here a board with a temperature sensor is on the plug. `scan` lists the addresses that answer, `read ADDRESS LEN --reg BYTE` writes the register and reads `LEN` bytes after a repeated start, `write` sends bytes (the first is the register). Numbers are `0x48` or `72`.

```console
--8<-- "docs/generated/basic/i2c/plug.txt"
```

A device that does not answer gives a device error (exit code 4): "not acknowledged" is a missing device or a wrong address. The firmware cannot say which byte was refused, so a refused data byte reads the same.

## What the firmware does not do

- A write of zero bytes (the usual probe): `scan` reads one byte instead.
- Two writes or two reads in a row inside one transaction: they would merge on the wire, so they are refused.
