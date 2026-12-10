---
level: basic
icon: lucide/circuit-board
---

# Header pins and analog inputs

This page will teach you to drive and read the pins of the header and to measure voltages.

## The header pins

The header has four pins for your own signals, H0 to H3, where the figure at the top of the page shows them. `pw gpio` reads and drives them by those names, the same way as the plug's `sbu1` and `sbu2`. Each line withstands ±20 V from outside, powered or not. H0 is a 3.3 V line; H1 to H3 run at the dongle's IO level, 3.3 V for now. Power the board under test first, or it is fed through a pin that drives high.

H1 and H2 belong to the header UART from power-up: `pw gpio status` shows them as `used by uart`. Writing one or setting its mode stops the UART and hands both pins to `pw gpio`. When both are `off` again, the UART has them back. `pw i2c --bus header` uses the same two pins and refuses while `pw gpio` has them. H0 is the only header pin with an analog input, the ADC channel `h0`, and it answers "in use" while `pw gpio` has the pin.

```console
--8<-- "docs/generated/basic/gpio_adc/header.txt"
```

`gpio write` turns a pin into an output at that level. `gpio mode PIN input --pull up` makes it an input with the internal pull-up, and `gpio mode PIN off` lets go of it. Add `--format json` to `gpio status` and `gpio read` for a script. On a rev A dongle the firmware maps H0 to H3 onto that board's header pins IO9, IO7, IO8 and IO10.

## Reading the analog inputs

!!! note "Needs the `adc-api` firmware build"
    The generic ADC API is left out of the default firmware build to save 18.9 KiB of flash (FW-78). On a default build `pw adc` ends with "the device's firmware does not support this yet", exit code 4, and names the feature `adc-api`. `pw power` and the meter are not affected.

`pw adc list` shows the channels with their unit and the converter's resolution. `pw adc read` reads them: the value with its unit and the raw 12-bit code, here on a phone that charges at 1.4 A. The `sbu1` and `sbu2` channels are left out of a bare read: they answer "busy" while the SBU pins have a function.

```console
--8<-- "docs/generated/basic/gpio_adc/adc.txt"
```

Name the channels to read only those, or add `--format json` for a script. The header pin `h0` reads 0 V here because nothing drives it.
