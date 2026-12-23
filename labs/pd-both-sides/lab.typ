#import "../lib.typ": *

#show: lab.with(
  title: [USB-PD on both sides],
  time: "30 min",
  needs: ([Portwright], [a PD charger], [a phone or laptop that charges over PD]),
  features: ("API-23", "API-30", "CLI-25", "FW-28"),
)

== Goal

Understand a USB Power Delivery negotiation by taking part in it: Portwright is the sink towards the charger and the
source towards your phone, logs both conversations and passes power through. You see what your own device asks for
and why.

#todo[The software for this lab is not built. Rev B has a Power Delivery controller on each port, but the firmware can only be
  a source on the plug today. Missing are the sink on the receptacle (`API-23`), the bridge that runs without a computer
  (`FW-28`), and `pw pd last` (`CLI-25`).]

== Setup

Portwright can't sit invisibly between a charger and a phone: it ends the CC line on both sides. Instead it negotiates
with each side itself and offers the phone what it got from the charger (a "PD bridge"). The charger takes the
receptacle, so this runs standalone and the record is read afterwards.

#photo[Charger, Portwright, phone in a row; Portwright's LEDs show the contract]

== Steps

#steps(cli: [
  ```sh
  pw settings set standalone pd-bridge --max-voltage 9V    # offer the phone at most 9 V
  # charger -> Portwright -> phone, let it charge a minute, then Portwright back to the computer:
  pw pd last --both                 # the offers, the request, and the contract of each side
  pw pd last --both --messages      # every message both ways, decoded, with timestamps
  ```
])

== What you should see

The phone asks for the highest offer it supports, usually within 100-300 ms of plugging in. Messages like
`Source_Capabilities`, `Request`, `Accept`, `PS_RDY` appear on each side in order.

#tip[One side works today: with Portwright in the computer, `pw pd source on` offers your phone 5 V, and `pw pd log`
  prints the messages.]

#safety[Portwright never offers the phone more than `--max-voltage`, and the guard opens the plug if the charger side
  goes above it.]

== What next

- Lab "PD edge cases for your own device": check how your own device copes with unusual but valid offers.
