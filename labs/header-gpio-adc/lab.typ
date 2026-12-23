#import "../lib.typ": *

#show: lab.with(
  title: [Header GPIO and ADC],
  time: "20 min",
  needs: ([Portwright], [an LED with a 1 kΩ resistor, a push button, a battery to measure, jumper wires]),
  features: ("FW-10", "FW-81", "API-15", "CLI-5", "CLI-22", "CLI-70", "CLI-77", "CORE-13"),
)

== Goal

Use the IO pins on the header as a tiny I/O board: light an LED, read a button, measure a voltage.

== Setup

The header J701 has four IO pins, H0 to H3, on its pins 1 to 4. Connect them like this:

- H3 → 1 kΩ resistor → LED → GND.
- H2 → button → GND.
- H0 → the middle of a 1:2 divider from a Li-ion cell. H0 is the only analog input on the header and reads up to 3.0 V.
- GND of the LED, the button, and the cell → pin 6 or pin 9.

#photo[Breadboard with an LED, a button and a cell holder wired to the header]

== Steps

H1 to H3 work at the VIO level, which is off after a start, so set VIO before you use them. H0 always works at 3.3 V.

#steps(cli: [
  ```sh
  pw vio set 3.3
  pw gpio write h3 high                 # LED on; `write` makes the pin an output
  pw gpio write h3 low                  # LED off
  pw gpio mode h2 input --pull up       # H1 and H2 now belong to pw gpio, not to the header UART
  pw gpio watch h2                      # prints a line at every change; Ctrl+C to stop
  pw adc read h0                        # the middle of the divider: half of the cell's voltage
  pw gpio mode h2 off                   # gives H1 and H2 back to the header UART
  ```
], python: [
  ```python
  import portwright, time
  pw = portwright.open()
  pw.vio.level = 3.3
  led, button = pw.gpio.header.h3, pw.gpio.header.h2
  led.set_mode("output", False)
  button.set_mode("input-pullup")
  print(f"cell: {2 * pw.adc.read('h0').value:.2f} V")
  for _ in range(200):                    # 10 s: the LED follows the button
      led.value = not button.value        # pressed reads low
      time.sleep(0.05)
  led.set_mode("off")
  button.set_mode("off")
  ```
])

== What you should see

The LED follows `pw gpio write`, and `pw gpio watch` shows each press and release. It samples the pin every 100 ms, so
hold the button a little longer, or pass a shorter `--interval`. Twice the voltage on H0 is the voltage of the cell.

#safety[The header pins are 3.3 V logic. Use a divider for anything higher. The pins withstand ±20 V from outside, but the
  ADC reads only up to 3.0 V.]

== What next

- Lab "Reviving a hung board": combine a GPIO watch with power cycling.
