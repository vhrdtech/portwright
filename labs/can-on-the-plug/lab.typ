#import "../lib.typ": *

#show: lab.with(
  title: [CAN through the USB-C plug],
  time: "45 min",
  needs: ([Portwright], [a board with a CAN controller (our B129A)], [a CAN transceiver if the board's bus is
    differential], [three jumper wires for the header]),
  features: ("API-31", "CLI-41", "FW-36", "CORE-4"),
)

== Goal

Talk CAN to a board over its USB-C connector or over three wires. The microcontroller in Portwright has two CAN FD
controllers: one reaches the SBU lines of the plug, the other reaches the header J701.

#todo[Rev B has the pins for this lab, but the firmware, `pw`, and Python have no CAN yet (`FW-36`, `API-31`, `CLI-41`).]

== Setup

Logic-level CAN (TX / RX, no transceiver) between two microcontrollers works directly. For a real differential CAN
bus, put a transceiver at the board's side.

- On the plug, SBU1 is Portwright's RX and SBU2 is its TX. This works in one orientation of the plug only, because the CAN
  controller cannot swap its pins. If no frame arrives, turn the plug over.
- On the header, pin 1 (H0) is Portwright's TX and pin 4 (H3) is its RX. Connect GND to pin 6. H0 always works at 3.3 V,
  so this port needs a board with 3.3 V logic.

== Steps

#steps(cli: [
  ```sh
  pw power on
  pw vio set 3.3                                   # the board's I/O voltage
  pw can open --pins sbu --bitrate 500k            # the SBU lines of the plug
  pw can dump                                      # one frame per line, in candump format
  pw can send 321#0102030405060708
  pw can open --pins header --bitrate 1M --fd 4M   # H0 and H3 on the header, CAN FD
  ```
], python: [
  ```python
  import portwright, can                  # python-can
  pw = portwright.open()
  bus = can.Bus(interface="portwright", channel="sbu", bitrate=500_000)
  bus.send(can.Message(arbitration_id=0x321, data=[1, 2, 3]))
  print(bus.recv(timeout=1.0))
  ```
])

== What you should see

Frames from the board appear in `pw can dump` with timestamps; `send` reaches it. On Linux, `pw can open --socketcan`
could expose it as `can0` for the usual tools.

#safety[These pins carry logic levels. Never connect them to CANH and CANL, the two wires of a real CAN bus: they need a
  transceiver. Turn the board's power on before Portwright drives its pins.]

== What next

- Lab "A rack console from dongles": CAN boards in a rack, each on a Portwright.
