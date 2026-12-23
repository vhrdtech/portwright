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

CAN needs the firmware build with it, which has no network interface. The book's page "CAN and CAN FD" shows how to build
it.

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
  pw can open --port plug --bitrate 500k           # the SBU lines of the plug
  pw can dump                                      # one frame per line, in candump format
  pw can send 321#0102030405060708
  pw can close
  pw can open --port header --bitrate 1M --fd 2M   # H0 and H3 on the header, CAN FD
  pw can send 321##10102030405060708
  ```
], python: [
  ```python
  import can                              # pip install "portwright[can]"
  bus = can.Bus(interface="portwright", channel="plug", bitrate=500_000)
  bus.send(can.Message(arbitration_id=0x321, data=[1, 2, 3], is_extended_id=False), timeout=1.0)
  print(bus.recv(timeout=1.0))
  bus.shutdown()
  ```
])

== What you should see

Frames from the board appear in `pw can dump` with timestamps. `pw can send` prints how many frames the board acknowledged,
and ends with an error when it acknowledged none.

#safety[These pins carry logic levels. Never connect them to CANH and CANL, the two wires of a real CAN bus: they need a
  transceiver. Turn the board's power on before Portwright drives its pins.]

== What next

- Lab "A rack console from dongles": CAN boards in a rack, each on a Portwright.
