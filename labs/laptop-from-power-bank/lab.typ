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

#safety[Tens of watts through a dongle: the switch is rated 5 A, so up to 100 W at 20 V is the design target, to be
  confirmed on rev B. Keep Portwright in the open, watch `pw power status`'s temperature, and set the guard to the voltage
  you agreed. Laptops without PD data-role swap lose the USB link: the lab then ends there.]

== What next

- Lab "Who feeds whom?" for the basics of source and sink.
