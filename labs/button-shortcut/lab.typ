#import "../lib.typ": *

#show: lab.with(
  title: [The button as a shortcut],
  time: "5 min",
  needs: ([Portwright], [anything on its plug]),
  features: ("API-13", "API-19", "CLI-22", "CLI-47", "CLI-27", "CORE-4"),
)

== Goal

Make Portwright's button do something useful: power-cycle the device under test without a computer command.

== Steps

#steps(cli: [
  ```sh
  pw adc read button                          # the voltage of the button's input: run it with and without a press
  pw settings set button_action cycle-vbus    # stored in the dongle
  pw settings show                            # button_action is in the list
  pw settings set button_action off           # back to nothing
  ```
], python: [
  ```python
  import portwright
  pw = portwright.open()
  pw.settings.button_action = "cycle_vbus"
  print(pw.settings.button_action)
  ```
])

#todo[The firmware stores `button_action` but does not act on it yet (`API-13`). Running a command on the computer at each
  press is not built either (`CLI-27`).]

== What you should see

The setting stays after you unplug Portwright. Once the firmware acts on it, a short press turns the plug off for the
cycle time and back on.

== What next

- Lab "Reviving a hung board": the same cycle triggered by a script instead of a finger.
