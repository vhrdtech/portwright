#import "../lib.typ": *

#show: lab.with(
  title: [Charge a laptop from a power bank, through Portwright],
  time: "30 min",
  needs: ([Portwright], [a USB-C PD power bank], [a laptop that charges over USB-C]),
  features: ("API-24", "API-32", "API-23", "CLI-25", "CLI-28"),
)

== Goal

Turn the usual direction around: the power bank on Portwright's plug is the source, the laptop on the receptacle is the
sink, and the laptop stays the USB host so `pw` keeps working while it is being charged through the dongle it talks
to.

#todo[None of this lab's software is built. The hardware of rev B allows it: both ports have a Power Delivery controller that
  can be a source or a sink, and the switch passes current both ways. Missing are the sink on the plug (`API-24`), the
  source on the receptacle with the change of the data role (`API-32`), and `pw cc` (`CLI-25`).]

== Steps

#steps(cli: [
  ```sh
  pw cc plug --role sink                    # Portwright asks the power bank for power
  pw cc host --role source --pd 15V         # and offers the laptop up to 15 V (PD source on the receptacle)
  pw cc status                              # the role and the contract on each side
  pw power watch                            # a negative current: the bank charges the laptop
  ```
])

== What you should see

The laptop shows "charging" and `pw` keeps running on it. In USB-C, the side that sources power is the USB host by
default; Portwright swaps the data role with PD (`DR_Swap`) so the laptop stays host while it sinks power.

#safety[This sends tens of watts through a dongle. Stay at or below 3 A, which is 60 W at 20 V. The power switch
  survives 5 A at most, and nothing above 3 A was tested. The hardware current limit of the switch works in the other
  direction only, so the power guard is the only protection here: set it to the voltage and the current that you agreed.
  Keep Portwright in the open, and read the temperature of its microcontroller with `pw adc read temperature`.]

A laptop that cannot swap the data role loses its USB link to Portwright, and the lab ends there.

== What next

- Lab "Who feeds whom?" for the basics of source and sink.
