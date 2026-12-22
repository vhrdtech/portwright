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
  pw power on                                 # the device on the plug has power
  pw settings set button_action cycle-vbus    # works at once and after every start
  pw input watch -n 3                         # press the button once
  pw settings set button_action off           # back to nothing
  ```
], python: [
  ```python
  import portwright
  pw = portwright.open()
  pw.settings.button_action = "cycle_vbus"
  for event in pw.inputs.events():            # press the button once
      print(event)
      if event.kind == "acted":
          break
  ```
])

#todo[The actions of the button were not run on a board yet (`API-13`). Running a command on the computer at each press is
  not built (`CLI-27`).]

== What you should see

A short press turns the plug off for 0.5 s and back on, and the device restarts. `pw input watch` prints the press, the
release and `cycle-vbus done`. After `pw power off` a press does nothing, and the reason is printed instead.

The setting stays after you unplug Portwright, so the button also works on a power bank, with `plug_vbus_at_boot` set.

== What next

- Lab "Reviving a hung board": the same cycle triggered by a script instead of a finger.
