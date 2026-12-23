#import "../lib.typ": *

#show: lab.with(
  title: [If the plug breaks],
  time: "1 h",
  needs: ([Portwright rev B], [a pigtail, a USB-C cable to cut, or wires], [a soldering iron]),
  features: ("FW-15", "FW-89", "API-11", "CLI-11", "PKG-9"),
)

== Goal

A USB-C plug wears out after enough insertions. Rev B has a solder pad for every plug pin in use, so a worn or broken
plug can be replaced by a cable soldered on, and Portwright can also be wired straight to a board that has no USB-C port.

#mod[Solder a pigtail, a cut USB-C cable or single wires to the labelled pads next to the plug: VBUS and GND with
  thick wire, D+/D- as a twisted pair kept short, CC and SBU1/2 as needed. Desolder the broken plug first if it
  shorts.]

== What a cut cable can and can't do

A regular USB-C cable carries only one CC wire from end to end. Power, USB 2.0 data, the meter and the SBU functions
work through it, but the debug accessory mode needs both CC lines, so whatever a board enables only in that mode
(SWD on SBU, following Portwright's SBU convention) isn't available through a cut cable. Single wires straight to a
board, or a pigtail made for Portwright with both CC lines, keep everything.

== Steps

1. Check each wire with a multimeter against the pad labels before powering.
2. Run `pw power on --trip 0.2` with nothing connected. `pw power status` shows the plug on, and `pw power meter` reads less
  than 20 mA, the offset of the meter.
3. Run `pw power off`, and connect the board. Run `pw power on --trip 1`: the board enumerates, and `pw power meter` reads
  its current. If the console stays silent, set the
   orientation by hand with `pw sbu orientation normal` or `pw sbu orientation swapped`.

== What you should see

Everything that doesn't need the debug accessory mode works as through the plug. With a full pigtail or direct wires,
SWD works too.

#tip[Pigtails (a short cable with both CC lines, made for Portwright) may come as an accessory, and Portwright may come
  with one soldered on from the start for benches where a cable is handier than a plug.]

== What next

- Lab "Make your board Portwright-ready", for the next board.
