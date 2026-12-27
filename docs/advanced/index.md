---
level: advanced
icon: lucide/graduation-cap
---

# Advanced

The Advanced part teaches Portwright as part of a test setup. After it, you can run hardware tests without a person at
the bench and debug a [[target]] through the [[plug]]. You can also offer power over USB PD, allow higher voltages, and
use the libraries.

The part assumes the [Basic part](../basic/index.md) and some experience with Python and embedded targets.

| Group | What it teaches |
|---|---|
| [Automation](ci_runner.md) | Test devices in continuous integration, with power cuts and energy measurements. |
| [New boards](bring_up.md) | Check a new Portwright board over SSH and send the result. |
| [Debugging a target](swd.md) | Debug a microcontroller and collect its logs and crash reports. |
| [Buses](can.md) | Send and receive CAN and CAN FD frames on the plug and the header. |
| [USB Power Delivery](pd_source.md) | Offer power to a device over USB PD, read what a charger offers, and set trip limits. |
| [Libraries](python_in_full.md) | Use the Python and Rust libraries in full, and [protect outputs](holds.md) when a program is gone. |
| [Network](network.md) | Reach Portwright from a browser, and know who else can. |
| [Firmwares](variants.md) | Change between the standard and the lab firmware. |
