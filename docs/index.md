---
level: basic
icon: lucide/home
hide:
  - toc
---

# Portwright

Portwright is a USB Type-C [[dongle]] that sits between your computer and the device you are working on. It switches
and measures the device's power, connects and disconnects its USB data, and acts as a debug probe on the device's
USB-C connector. You control all of it from `pw`, a command-line tool, or from your own Python and Rust programs.

<figure class="vz-figure" markdown="0">
--8<-- "docs/figures/host_portwright_dut.svg"
<figcaption>Portwright plugs straight into the device under test. Its USB-C receptacle takes the cable from your
computer, and everything the device gets from the computer passes through Portwright on the way.</figcaption>
</figure>

The device you test or develop is the [[device under test]], or DUT for short. It can be a phone, a development
board, or your own product with a USB-C port. Portwright's [[plug]] goes into the DUT's USB-C port, and a cable connects
Portwright to your computer.

## What Portwright replaces on a bench

A bench for a USB-C device often holds a hub, a USB power meter, and a debug probe with its adapter cable. Someone
also unplugs the cable whenever the device must start again. Portwright does these jobs on one cable, under
the control of a script:

| On a bench without Portwright | On Portwright |
|---|---|
| A USB hub | A USB 2.0 hub, with ports for the DUT, the header, and the spare pins of the plug |
| A USB power meter | A meter for the voltage, current, power, charge, and energy that the DUT takes |
| Unplugging the cable to cut the power | A switch that turns the DUT's power on and off, with limits it enforces by itself |
| Unplugging the cable to make the DUT connect again | A switch that disconnects and reconnects the DUT's USB data, with the power left on |
| A debug probe and an adapter cable | A Serial Wire Debug (SWD) probe on the spare pins of the USB-C plug |
| A finger on the reset button | An isolated relay contact on the header |

One command shows the state of the switches and the meter. Here the DUT is a phone that charges at about 1.4 A:

```console
--8<-- "docs/generated/index/status.txt"
```

The serial console, I2C, and the general-purpose pins on the [[plug]] and the header are still being built. The
[feature list on GitHub](https://github.com/vhrdtech/portwright/blob/main/FEATURES.md) shows where each feature
stands.

## Where to start

| If you want to | Read |
|---|---|
| See what is on the board and where each part connects | [A tour of the board](intro/tour.md) |
| Install `pw` and power a phone through Portwright | [Your first hour](intro/first_hour.md) |
| Know what Portwright can take before you connect a device | [Limits and safety](intro/limits.md) |
| Learn how this book is organized | [How to read this book](intro/levels.md) |
| Look up a command | [Command-line reference](reference/cli.md) |

The [Portwright product page](https://vhrd.tech/portwright/) has the photos and the ways to get a board. The
[datasheet](assets/portwright_datasheet.pdf) has the electrical tables and the block diagrams.

## License

Two licenses cover the software: the firmware, the Rust libraries, the Python module, and the command-line tool.
You may use it under either the
[Apache License, Version 2.0](https://github.com/vhrdtech/portwright/blob/main/LICENSE-APACHE) or the
[MIT license](https://github.com/vhrdtech/portwright/blob/main/LICENSE-MIT), at your option. The hardware is
licensed under the [CERN Open Hardware Licence Version 2, Strongly Reciprocal](https://github.com/vhrdtech/portwright/blob/main/hw/LICENSE)
(CERN-OHL-S-2.0).
