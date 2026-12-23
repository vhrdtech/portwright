#import "../lib.typ": *

#show: lab.with(
  title: [A test farm],
  time: "1-2 h",
  needs: ([several Portwright], [a powered USB hub], [one board under test per dongle]),
  features: ("CORE-1", "CLI-7", "API-19", "CLI-36", "CORE-4", "CORE-8", "CORE-10"),
)

== Goal

Run ten boards from one PC: each dongle named after its slot, and commands for one, a group, or all of them.

== Setup

#photo[A shelf with ten boards, each with its Portwright, on two powered hubs]

== Steps

#steps(cli: [
  ```sh
  pw device label rack1-slot3 --notes "nrf52 rev C"   # once per dongle, stored in it
  pw device list --tree                    # which dongle on which hub port, with labels
  pw each 'rack1-*' -- power on            # `power cycle` needs the power on first
  pw -d rack1-slot3 power cycle
  pw each 'rack1-*' -- power cycle         # in parallel, one result line per dongle
  pw each '*' -- power meter               # the whole farm's power, one line each
  ssh farm-pc pw -d rack1-slot3 power status     # from your laptop, through the farm PC
  ```
], python: [
  ```python
  import portwright
  for entry in portwright.list():
      if entry.label.startswith("rack1-"):
          with portwright.open(entry.serial) as d:
              d.power.on()
              d.power.cycle(off=1.0)
  ```
])

#todo[`pw` cannot share its dongles on the network yet (`CORE-10`).]

== What you should see

`device list --tree` mirrors the shelf. `pw each` runs a command on every match at once and exits non-zero if any
failed, naming which.

#tip[Name dongles after the slot, not the board: when a board is swapped the label stays right.]

== What next

- Lab "A rack console from dongles": a small BMC for a rack of single-board computers.
