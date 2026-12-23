#import "../lib.typ": *

#show: lab.with(
  title: [Is it the cable?],
  time: "20 min",
  needs: ([Portwright], [two or three USB-C cables], [a device that draws 1 A or more]),
  features: ("API-12", "CLI-11", "API-27", "CLI-31", "FW-74"),
)

== Goal

Find out which of your cables is good: how much voltage each one loses under load.

== Setup

The cable under test goes between the computer (or charger) and Portwright's receptacle; the load on Portwright's plug.

#photo[Three cables on the desk, one in use between the laptop and Portwright]

== Steps

#steps(cli: [
  ```sh
  pw power off
  pw power meter                # voltage without load
  pw power on
  pw power meter                # voltage and current with the load
  ```
])

The drop is the first voltage minus the second one. Divide it by the current to get the resistance of the port, the
cable, and the connectors together.

#cc-open()

#todo[Portwright cannot read a cable's e-marker, the chip that names its current and speed, yet (`API-27`, `CLI-31`).]

== What you should see

A good 1 m cable with a 1 A load drops under 0.1 V. A thin charging-only cable can drop 0.3-0.5 V and leave a
device with too little. A cable without an e-marker is limited to 3 A by the spec.

#tip[`pw power meter` measures the voltage at Portwright's receptacle, so the drop includes the computer's port. Compare
  cables on the same port, one after another.]

== What next

- Lab "Charger inspector": what the charger at the other end of the cable offers.
