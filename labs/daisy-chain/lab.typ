#import "../lib.typ": *

#show: lab.with(
  title: [How long can the chain be?],
  time: "30 min",
  needs: ([three to five Portwright], [a device at the end]),
  features: ("CLI-7", "CLI-36", "CLI-11", "API-12"),
)

== Goal

Chain dongles plug-to-receptacle and measure what each hop costs: voltage drop, power, and the USB tiers a hub chain
uses up. A playful way to learn why "too many hubs" fails.

== Steps

#steps(cli: [
  ```sh
  pw device list --tree                     # one level deeper per dongle
  pw each '*' -- power on                   # once per dongle in the chain: each one powers the next
  pw each '*' -f jsonl -- power meter -f json \
    | jq -r '[.label, (.stdout | fromjson | .vbus_in_v, .current_ma)] | @tsv'
  ```
])

== What you should see

The last command prints the label, the voltage in volts, and the current in milliamps of each dongle. Each dongle adds a
hub, some voltage drop, and its own current. USB allows five hubs in a row between the computer and a device. So a device
behind the fifth dongle still works, and a sixth dongle does not enumerate. Many computers and docks have a hub inside,
which takes one of the five.

#safety[The whole chain draws its current from one port of the computer, through the first dongle. Add up the currents, keep
  the sum below what the port gives (0.5 to 3 A), and put no device with a high current at the end.]

== What next

- Lab "A week-long soak test": chains make good long-running fixtures, too.
