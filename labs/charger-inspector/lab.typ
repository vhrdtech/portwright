#import "../lib.typ": *

#show: lab.with(
  title: [Charger inspector],
  time: "15 min",
  needs: ([Portwright], [a USB-C PD charger with a C-to-C cable], [a computer to read the result]),
  features: ("API-23", "API-24", "CLI-25", "FW-28", "API-11", "API-12"),
)

== Goal

Find out what a USB Power Delivery charger offers: which voltages and currents, fixed or programmable (PPS), and
whether it keeps its promise under load.

#todo[The software for this lab is not built. Rev B can do it: both of its USB-C ports have a Power Delivery controller. The
  firmware cannot ask a charger for its offers yet, neither on the receptacle (`API-23`) nor on the plug (`API-24`), and
  it cannot work through a task without a computer (`FW-28`).]

== Setup

A charger has no USB data, and the receptacle is Portwright's only way to a computer. So Portwright inspects on its own:
plug the charger's cable into Portwright's receptacle, Portwright runs from the charger's 5 V, asks for its capabilities,
shows the result on its LEDs and keeps it. Then move Portwright back to the computer and read the record.

Rev B also allows a second way, with a live view: push Portwright's plug into the charger's port, and leave the receptacle
connected to the computer. Portwright then asks for the offers on its plug, and the plug's switch stays off.

#photo[A 65 W charger feeding Portwright on the desk, the LEDs blinking the result]

== Steps

#steps(cli: [
  ```sh
  pw settings set standalone pd-inspect   # what Portwright does when it wakes up without a computer
  # plug the charger in: the status LED blinks once per fixed supply, red if PPS is offered too
  # move Portwright back to the computer, then:
  pw pd last                    # the last charger seen, with time since
  pw pd last -f json > charger.json
  ```
])

== What you should see

A 65 W charger lists four or five fixed supplies and often a PPS range. A cheap 5 V-only adapter shows no PD at all,
only the current it announces with its Rp pull-up.

#safety[In this mode Portwright never asks for more than 5 V and keeps the plug off, whatever the settings say.]

== What next

- Lab "USB-PD on both sides": watch a phone and a charger negotiate, with Portwright in the middle.
