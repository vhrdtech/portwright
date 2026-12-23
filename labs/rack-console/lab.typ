#import "../lib.typ": *

#show: lab.with(
  title: [A rack console from dongles],
  time: "a weekend",
  needs: ([a small Linux computer as the controller], [one Portwright per board in the rack], [powered USB hubs]),
  features: ("CLI-36", "CLI-20", "CLI-77", "FW-97", "CORE-8", "CORE-10", "CLI-33", "FW-31"),
)

== Goal

Build a small baseboard management controller (BMC) for a rack of single-board computers: from anywhere on your
network, see each board's console, power-cycle it, and watch its power draw.

== Setup

The controller with powered hubs; each SBC gets a Portwright between its USB-C power input and the hub. Each dongle is
labelled with its slot.

#photo[A shelf of SBCs, the controller at the end, a bundle of dongles]

#safety[A single-board computer can draw 1 to 3 A, and a port of a USB hub often gives less than 1 A. Choose hubs that
  state the current per port, add up the rack, and start with `pw power on --trip` set to what one port gives.]

== Steps

Portwright's SBU lines, which carry the console, work at the VIO level. VIO is off after a start, so set it to the I/O
voltage of the boards once.

#steps(cli: [
  ```sh
  # on the controller:
  pw each 'slot*' -- power on
  pw each 'slot*' -- vio set 3.3
  # from your laptop, over SSH:
  ssh rack-host pw device list
  ssh -t rack-host pw -d slot4 uart open --baud 115200     # slot 4's console; Ctrl+C to leave
  ssh rack-host pw -d slot4 power cycle --off 2s
  ssh rack-host "pw each 'slot*' -- power meter"
  ```
])

#todo[Sharing the rack without SSH (`CORE-10`) and a watchdog in the dongle that resets a hung board by itself (`CLI-33`,
  `FW-31`) are not built. Until then, the script of the lab "Reviving a hung board" runs on the controller.]

== What you should see

Every board's console and power from one place. The controller itself stays simple: it runs only an SSH server and `pw`.

#safety[Whoever can log in to the controller controls the power and the consoles of the rack: keep it on a private
  network, with one SSH key per person.]

== What next

- Back to lab 1, with a rack of dongles to label.
