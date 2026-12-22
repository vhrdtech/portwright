---
level: basic
icon: lucide/lightbulb
---

# LED and button

The [[dongle]] has two LEDs, a push button, and a slide switch. This page lists what each LED shows, how to change it,
and what the button does today.

The firmware has not run on revision B of the board yet, so nobody has seen these patterns on its LEDs.

## What the LEDs show

| LED | Pattern | Meaning |
|---|---|---|
| Red (power) | Off | Plug VBUS is off. This is the state after power-up and after every reset. |
| Red (power) | Steady on | Plug VBUS is on. |
| Red (power) | Fast blink, 250 ms on and 250 ms off | The VBUS switch latched off on a fault, or the firmware cut VBUS because a voltage, current, or power limit was exceeded. |
| Green (status) | Slow breathing, one cycle every 3 s | The firmware runs. |

The red LED follows [[plug]] VBUS only. The header's switched VBUS_SW has no LED. The blink continues until VBUS changes
state again, for example with [`pw power on`](cli/power.md). The page [Limits and safety](../intro/limits.md) explains
how the guard decides to cut VBUS.

!!! note "The jumper JP201"
    If the solder jumper JP201 is closed, the red LED pin also switches the cable-emulation resistor on, and the LED
    shows that resistor instead. The jumper is open as shipped.

## Finding one dongle among several

The command [`pw led identify`](cli/led.md) blinks both LEDs at full brightness, 150 ms on and 150 ms off. After 5 s by
default (at most 600 s), the LEDs return to their normal patterns. Use it to tell which [[dongle]] on a bench has a
given serial number.

## Changing the LEDs

Two settings change how the LEDs look without changing what they mean. The [[dongle]] keeps both in RAM, so they return
to their defaults when it resets.

| Setting | Values | Default |
|---|---|---|
| `pw led mode` | `all-off`: every LED off, including faults. `essential`: only the red LED. `normal`: both LEDs. | `normal` |
| `pw led brightness` | `lowest`, `low`, `normal`, `high`, `highest`. | `normal` |

The brightness levels set the peak of the LED's duty cycle, out of 255 for full brightness:

| Level | Peak |
|---|---|
| `lowest` | 8 |
| `low` | 48 |
| `normal` | 128 |
| `high` | 200 |
| `highest` | 255 |

## The button and the slide switch

The push button and the slide switch share one analog input of the microcontroller. The firmware reads its voltage
about every 15 ms. A button state counts only after it has stayed the same for 40 ms, which hides contact bounce. A
voltage that matches no state for 500 ms makes both inputs unknown.

The switch can only be read while the button is released. Hold the button, and the firmware keeps the last position. If
you move the switch meanwhile, the firmware sees the change after you release the button. If the button is already held
when the dongle starts, the switch position stays unknown until you release it.

[`pw input status`](cli/input.md) shows both inputs, the number of presses since the start, and how long the last press
was held. [`pw input watch`](cli/input.md) prints each press, each release with the time the button was held, and each
move of the switch, with the time since the [[dongle]] started. Switch position `A` is off and `B` is on.

## What a press does

By default a press is only reported. The setting `button_action` gives it an action, which the dongle carries out by
itself, with or without a program on the computer. For example, this makes a press restart the device on the plug:

```sh
pw settings set button_action cycle-vbus
```

The setting takes effect at once and is kept in flash, so it also holds after the next start.

| Value | A press |
|---|---|
| `off` | Does nothing (default) |
| `toggle-vbus` | Switches plug VBUS off. The next press switches it on again, in the mode it had. |
| `cycle-vbus` | Switches plug VBUS off for 0.5 s and on again, like `pw power cycle` |
| `toggle-data` | Disconnects the USB data lines of the plug, or connects them again |

The action starts when the button goes down, after the 40 ms that hide contact bounce. A button that is already held
when the dongle starts does nothing until you release it and press again.

The dongle checks a press the way it checks the matching command. The voltage limit, the check for power toward the
computer, and the USB Power Delivery source can all refuse it. Four more rules apply:

- A press never switches on plug VBUS that a computer switched off. After `pw power off`, `toggle-vbus` and `cycle-vbus` do
  nothing until a command switches plug VBUS on again.
- After a fault or a trip of the guard, a press does not switch plug VBUS on. Find the cause first, then use
  `pw power on`.
- While a power cycle or a USB cycle runs, every press is refused.
- A command from a computer always works, whatever the button did before it.

[`pw input watch`](cli/input.md) shows what came of each press: `cycle-vbus done`, or `cycle-vbus not done` with the
reason.

## The button and the bootloader

The button also pulls the `BOOT0` pin of the microcontroller. Held while the dongle powers up, it starts the bootloader
in the microcontroller's ROM instead of the firmware. The microcontroller looks at this pin only after
[`pw fw first-flash`](cli/fw.md) or `pw fw boot-button` has set its boot option. Nobody has tried this on a board yet,
so update the firmware with [`pw fw update`](cli/fw.md).
