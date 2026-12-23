#import "../lib.typ": *

#show: lab.with(
  title: [Charger inspector],
  time: "15 min",
  needs: ([Portwright], [one or more USB-C chargers], [a computer and its cable to the receptacle]),
  features: ("API-24", "CLI-25", "API-23", "FW-28"),
)

== Goal

Find out what a USB Power Delivery charger offers: which voltages and currents, and whether they are fixed or
programmable (PPS). Compare the answer with the label.

== Setup

Leave the receptacle connected to the computer. Switch the plug's VBUS off, then push Portwright's plug into the
charger's port. Portwright asks for the offers on its plug, and its switch between the two sides stays open.

#photo[Portwright's plug in a 65 W charger, the receptacle connected to a laptop]

== Steps

#steps(cli: [
  ```sh
  pw power off                             # the plug's VBUS must be off
  pw pd caps --wait 30s                    # push the plug into the charger within 30 s
  pw --format json pd caps > charger.json  # the same for a script
  ```
], python: [
  ```python
  import portwright
  pw = portwright.open()
  pw.power.off()
  charger = pw.pd.caps(wait=30)
  for offer in charger.offers:
      print(offer.kind, offer.max_voltage, offer.max_current, offer.max_power)
  ```
])

#todo[Not built: a test of the charger under load and requests above 5 V (`API-24`), offers above 20 V and a charger on
  the receptacle (`API-23`), and an inspection without a computer, with the result on the LEDs (`FW-28`).]

== What you should see

A 65 W charger lists four or five fixed supplies and often a PPS range. A cheap 5 V-only adapter shows no PD at all,
only the current it announces with its Rp pull-up.

#safety[Portwright never asks for more than 5 V here. It refuses to switch the plug on until the charger's VBUS is gone, whatever
  the settings say.]

== What next

- Lab "USB-PD on both sides": watch a phone and a charger negotiate, with Portwright in the middle.
