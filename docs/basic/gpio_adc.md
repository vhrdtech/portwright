---
level: basic
icon: lucide/circuit-board
---

# Header pins and analog inputs

This page will teach you to drive and read the pins of the header and to measure voltages.

## Reading the analog inputs

!!! note "Needs the `adc-api` firmware build"
    The generic ADC API is left out of the default firmware build to save 18.9 KiB of flash (FW-78). On a default build `pw adc` ends with "the device's firmware does not support this yet", exit code 4, and names the feature `adc-api`. `pw power` and the meter are not affected.

`pw adc list` shows the channels with their unit and the converter's resolution. `pw adc read` reads them: the value with its unit and the raw 12-bit code, here on a phone that charges at 1.4 A. The `sbu1` and `sbu2` channels are left out of a bare read: they answer "busy" while the SBU pins have a function.

```console
--8<-- "docs/generated/basic/gpio_adc/adc.txt"
```

Name the channels to read only those, or add `--format json` for a script. The header pins `io7`, `io9` and `io10` read 0 V here because nothing drives them.
