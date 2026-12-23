#import "../lib.typ": *

#show: lab.with(
  title: [Does it push power back?],
  time: "10 min",
  needs: ([Portwright], [a device with a USB-C port and its own power supply: a monitor, a printer, a board with a DC jack]),
  features: ("FW-98", "CLI-22", "CLI-11", "CORE-4"),
)

== Goal

Check that a device with its own supply does not put voltage on its USB port. A device that does can keep a computer half
alive after it is switched off, or damage it. Many self-made boards have this fault, because a diode or a switch is missing.

== Setup

#photo[A board with its DC supply connected, its USB-C port on Portwright's plug]

#safety[Leave the plug off during the whole lab. The plug takes 21 V at most in normal use. If the device's own supply is
  higher, measure its USB port with a multimeter first.]

== Steps

#steps(cli: [
  ```sh
  pw power off                          # do this before you connect the device
  # connect the device's USB port to Portwright's plug, its own supply still off
  pw adc read vbus_plug                 # close to 0 V
  # turn the device's own supply on
  pw adc read vbus_plug                 # a good device: still close to 0 V
  # turn its supply off and on a few times, and read again
  ```
], python: [
  ```python
  import portwright, time
  pw = portwright.open()
  pw.power.off()
  input("Connect the device, turn its own supply on, then press Enter")
  highest = 0.0
  for _ in range(100):                    # 10 s: turn the device's supply off and on meanwhile
      highest = max(highest, pw.meter.vbus_plug())
      time.sleep(0.1)
  print(f"highest voltage: {highest:.2f} V", "FAIL" if highest > 0.8 else "ok")
  ```
])

== What you should see

A good device stays below 0.8 V, the limit that USB sets for a VBUS that is off. A device that feeds back shows a few volts,
often its 5 V minus the drop of a diode. Capacitors can hold a voltage for some seconds, so read again before you decide.

#tip[Portwright refuses `pw power on` while the device's voltage is more than 1 V above the computer's. A device that feeds
  back about 5 V passes this check, so do not use the refusal as the test.]

#todo[The steps ran on a simulated phone only. Try them on rev B with a device that feeds back.]

== What next

- Lab "Who feeds whom?": devices that supply power on purpose.
