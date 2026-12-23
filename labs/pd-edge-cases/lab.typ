#import "../lib.typ": *

#show: lab.with(
  title: [PD edge cases for your own device],
  time: "1 h",
  needs: ([Portwright], [a device of your own with a USB-PD sink]),
  features: ("API-30", "CLI-25", "CORE-13", "CLI-44"),
)

== Goal

Before a certification lab sees your device, check how its PD sink handles the unusual offers real chargers make:
Portwright acts as a PD source with a small offer, 5 V at 0.5 A, and prints every message of the negotiation.

== Steps

#steps(cli: [
  ```sh
  pw pd source on --current 0.5      # a source that offers only 5 V at 0.5 A
  pw pd log --restart --for 5        # restart the source and print the messages of the next 5 s
  pw pd status                       # the state and the contract
  pw pd source off
  ```
], python: [
  ```python
  import portwright, time
  pw = portwright.open()
  pw.pd.source_on(max_current=0.5)
  time.sleep(2)
  state = pw.pd.state
  print(state.state, state.contract)
  pw.pd.source_off()
  ```
])

#todo[Portwright offers 5 V only (`API-30`). The scenarios of this lab are not built (`CLI-44`): many supplies at once, a PPS
  range without a fixed 9 V, an offer that changes while the device charges, and a reset of the contract.]

== What you should see

The log shows each offer, what the device asked for, and when it answered. A sink that ignores the offer, or takes too
long, shows up before a customer's charger finds it.

#tip[This is a check of your own design, not a compliance test: certification still needs a USB-IF test lab and their
  tools.]

== What next

- Lab "USB-PD on both sides" to see a real charger's offers.
