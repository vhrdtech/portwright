#import "../lib.typ": *

#show: lab.with(
  title: [See the plug-side voltage],
  time: "10 min",
  needs: ([Portwright rev B], [a device that draws an amp or more, e.g., a phone that charges]),
  features: ("FW-99", "CLI-22", "API-12", "CORE-4", "FW-98", "FW-35"),
)

== Goal

The power meter measures VBUS on the computer's side. Read the voltage at the plug as well, and you see what the device
actually gets, and the drop across Portwright's switch.

== Steps

#steps(cli: [
  ```sh
  pw power on
  pw adc read vbus_in vbus_plug current     # both voltages and the current
  pw power off
  pw adc read vbus_plug                     # what is left on the plug
  ```
], python: [
  ```python
  import portwright
  pw = portwright.open()
  pw.power.on()
  r, plug = pw.meter.read(), pw.meter.vbus_plug()
  print(f"{r.voltage:.2f} V in, {plug:.2f} V at the plug, {r.current:.2f} A")
  ```
])

#todo[`pw power meter` does not show the plug's voltage next to the input's yet (`FW-35`).]

== What you should see

`vbus_plug` follows `vbus_in` minus the drop of the switch and the shunt, which grows with the current. With the plug off,
it reads the device's own voltage: a device that feeds VBUS back shows up at once.

== What next

- Lab "Is it the cable?": the drop in front of Portwright, in the port and the cable.
