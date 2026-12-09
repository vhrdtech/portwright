---
level: basic
icon: lucide/lightbulb
---

# LED and button

The dongle has two LEDs, a push button, and a slide switch. This page lists what each LED shows, how to change it, and what the button does today.

The behaviour below was checked on revision A boards (B153A). Revision B moves the LEDs to other pins of the microcontroller (red on PD0, green on PD1), and this firmware has not been run on revision B yet.

## What the LEDs show

| LED | Pattern | Meaning |
|---|---|---|
| Red (power) | Off | Plug VBUS is off. This is the state after power-up and after every reset. |
| Red (power) | Steady on | Plug VBUS is on. |
| Red (power) | Fast blink, 250 ms on and 250 ms off | The VBUS switch latched off on a fault, or the firmware cut VBUS because a voltage, current, or power limit was exceeded. |
| Green (status) | Slow breathing, one cycle every 3 s | The firmware runs. |

The red LED follows plug VBUS only. The header's switched VBUS_SW has no LED. The blink continues until VBUS changes state again, for example with [`pw power on`](cli/power.md). How the guard decides to cut VBUS is explained in [Limits and safety](../intro/limits.md).

If the solder jumper JP201 is closed, the red LED pin also switches the cable-emulation resistor on, and the LED shows that resistor instead. The jumper is open as shipped.

## Finding one dongle among several

[`pw led identify`](cli/led.md) blinks both LEDs at full brightness, 150 ms on and 150 ms off, for 5 seconds by default (at most 600), then returns to the normal patterns. Use it to tell which dongle on a bench has a given serial number.

## Changing the LEDs

Two settings change how the LEDs look without changing what they mean. Both are kept in RAM, so they return to their defaults when the dongle resets.

| Setting | Values | Default |
|---|---|---|
| `pw led mode` | `all-off`: every LED off, including faults. `essential`: only the red LED. `normal`: both LEDs. | `normal` |
| `pw led brightness` | `lowest`, `low`, `normal`, `high`, `highest`. | `normal` |

The brightness levels set the peak of the LED's duty cycle, as a share of full brightness: 8 of 255 for `lowest`, 48 for `low`, 128 for `normal`, 200 for `high`, and 255 for `highest`.

## The button and the slide switch

The push button and the slide switch share one analog input of the microcontroller. The firmware reads its voltage every 10 ms and matches it to one of four levels: neither, switch on, button pressed, or both. A new state counts only after it has stayed the same for 40 ms, which hides contact bounce. A voltage that matches no level for 500 ms is reported as invalid.

A press is reported when the button is released, with the time it was held. Today the firmware logs each press and counts it, and nothing else happens: the setting `button_action`, with the values `off`, `toggle_vbus`, `cycle_vbus`, and `toggle_data`, is stored in the dongle's flash, but the firmware does not act on it yet. The feature is tracked in [FEATURES.md](https://github.com/vhrdtech/portwright/blob/main/FEATURES.md) as API-13.

The hardware notes for revision B describe holding the button while the dongle powers up as a way to start the microcontroller's built-in USB bootloader. This has not been tested yet, so the normal way to update the firmware stays [`pw fw update`](cli/fw.md).
