---
level: advanced
icon: lucide/network
---

# CAN and CAN FD

Cars, robots, and industrial machines connect their controllers over CAN, a bus of two wires that many nodes share.
Portwright has two CAN controllers: one reaches the SBU pins of the [[plug]], and the other reaches the header. A
script can then listen to a board, send it commands, or stand in for a node that is missing on the desk. This page
shows how to open a port, send and receive frames, and use a port from Python. It also explains which bit rates
Portwright refuses, and how many frames per second it can carry. CAN has not been tried on a board yet.

!!! note "CAN needs the lab firmware"

    The CAN ports take the place of the [network interface](network.md): one firmware image doesn't have room for both.
    The standard firmware, which every board is shipped with, has no CAN. Change to the lab firmware with
    `pw fw update --variant lab`. The page about [the two firmwares](variants.md) says what else changes.

## What CAN is

The nodes of a CAN bus exchange frames. A frame carries an identifier (ID) and up to 8 data bytes. The ID names the
content, such as "motor speed", not the receiver, and every node sees every frame. A standard ID has 11 bits, and an
extended ID has 29 bits. When two nodes start at the same time, the frame with the lower ID goes first, and the
other node tries again.

CAN with flexible data rate (CAN FD) extends the frame to 64 data bytes and can send them at a higher bit rate than
the rest of the frame. The first rate is called the nominal bit rate, and the second one the data bit rate.

Each receiver confirms a correct frame in the same frame, by driving one bit called the acknowledge. A sender that
sees no acknowledge repeats its frame. A bus therefore needs at least two nodes: a node alone never gets a frame
through.

## Wiring a port

Both ports carry logic levels, the signals between a microcontroller and its CAN transceiver. A transceiver is the
chip that turns these signals into the two wires of a real bus, CANH and CANL.

| Port | Receives on | Sends on | Level | `--port` | Name in frames |
|---|---|---|---|---|---|
| Plug | SBU1 | SBU2 | [[VIO]], [[fact:operating.vio.min]] to [[fact:operating.vio.max]] | `plug`, the default | `can0` |
| Header | H3, pin 4 | H0, pin 1 | [[fact:fdcan.level.typ]] | `header` | `can1` |

!!! danger "Never connect these pins to CANH and CANL"

    A real bus needs a transceiver between it and Portwright. Transients on a real bus go far beyond what the pins
    withstand.

A board with a microcontroller on the plug connects without a transceiver, as long as its CAN pins go to the SBU pins of
its connector. The plug works in one cable orientation only, because the CAN controller cannot swap its two lines. If no
frame arrives, turn the plug over.

The port on the plug needs [[VIO]] and a powered device. Portwright refuses to drive the SBU pins of a device without
power, because a [[back-feeding|back-feed]] through the pins can damage it. The port on the header needs VIO of at least
3.0 V: H0 always sends at [[fact:fdcan.level.typ]], so H3 has to receive at about the same level.

## Sending and receiving frames

The command `pw can open` puts a port on the bus. It stays there after the command ends, receiving and acknowledging
frames, until `pw can close` or a restart of the [[dongle]]. The device in this example acknowledges every frame:

```console
--8<-- "docs/generated/advanced/can/open.txt"
```

Frames are written as in the Linux tools `cansend` and `candump`: the ID in hexadecimal, `#`, and the data bytes. Three
digits are a standard ID, and eight digits are an extended one. Two `#` and one more digit make a CAN FD frame, and the
digit `1` sends its data at the data bit rate. The command `pw can send` waits until another node acknowledged the
frames:

```console
--8<-- "docs/generated/advanced/can/send.txt"
```

The command `pw can dump` prints the received frames until you press Ctrl-C. Each line holds the time in seconds since
the dongle started, the port, and the frame. The dongle takes the time when the frame arrives, so delays on the USB link
don't change it. The options `--count 10` and `--for 5s` end the command by themselves.

To receive only some IDs, give `pw can open` one or more filters. The option `--filter 123` takes one ID,
`--filter 100-1FF` takes a range, and `--filter 120:7F0` takes every ID that matches `120` in the bits set in `7F0`.
The controller applies the filters, so frames they reject use none of the USB link.

## Listening without taking part

With `--mode listen-only`, the port receives frames but drives nothing, not even the acknowledge. Use it to watch a
bus that already works, without influence on it. On a bus with a single other node, that node then gets no
acknowledge, and repeats its first frame forever.

Two more modes help to test a script without a second node. The mode `internal-loopback` returns the sent frames inside
the dongle and leaves the pins alone. The mode `external-loopback` also sends them out on the bus.

## When frames do not get through

Without a second node, no frame is acknowledged. The command `pw can send` gives up when no frame got through for a
second and ends with [[exit code]] 5. Then `pw can status` shows the error counters of the controller:

```console
--8<-- "docs/generated/advanced/can/alone.txt"
```

The controller counts errors and changes its state as the count grows:

| State | Meaning |
|---|---|
| `active` | The normal state. |
| `warning` | Many errors, more than 95 on a counter. |
| `passive` | More than 127 errors: the node still takes part but no longer disturbs the frames of others. |
| `bus-off` | More than 255 transmit errors: the node has left the bus. |

After a bus-off, the port returns to the bus by itself 100 ms later. The option `--recovery 1s` changes this pause, and
`--recovery manual` leaves the port off the bus until `pw can recover`. The most frequent causes of errors are different
bit rates, swapped lines, and a missing ground wire.

A Rust program doesn't have to ask for the state again and again. The method `observe` of a port sends it when the
state, the configuration, or the mode changes, up to ten times a second. When the port has to stop driving its line,
for example because the device lost its power, an update comes as well, and the method `state` then gives the reason.

## Which bit rates work

Two nodes never have exactly the same clock. Each node corrects its timing at the edges of the signal, and the bit
timing decides how much difference it can correct. ISO 11898-1 gives the conditions for it. The command `pw can open`
calculates them and refuses bit rates that leave too little room.

The result has to cover the errors of both nodes. The clock of Portwright's CAN controller is an internal oscillator
that the firmware corrects against the timing of the USB host. After the correction it is within 0.45 %. A node with
its own error of up to 0.3 % then needs 0.75 % in total:

| Nominal / data bit rate | Room for both nodes, sampled at 80 % | At 75 % |
|---|---|---|
| 500 kbit/s | 1.56 % | 1.96 % |
| 1 Mbit/s | 1.56 % | 1.96 % |
| 500 kbit/s / 2 Mbit/s | 1.56 % | 1.96 % |
| 1 Mbit/s / 5 Mbit/s | 1.56 % | 1.92 % |
| 125 kbit/s / 2 Mbit/s | 0.61 %, refused | |

A slow nominal rate with a fast data rate is refused, because small errors of the long bits become large ones for the
short bits. Choose the two rates closer together then. The message of a refusal names a data sample point that fits,
if there is one: 500 kbit/s with 8 Mbit/s works at 60 %.

The sample point is the place within a bit where the controller reads the line. All nodes of a bus should use about the
same one, and 80 % is the default. Not every value exists at every rate. The command `pw can open` prints the one in
use, which is 75 % for 5 Mbit/s.

From 1 Mbit/s of data on, the controller also measures the delay from its sending pin through the transceiver and back
to its receiving pin. A transceiver delays the signal by up to 250 ns, which is more than a whole bit at 5 Mbit/s. The
controller moves its check of the sent bits by this delay.

The header reaches 3 Mbit/s at most, the limit of pin H0. The plug reaches 8 Mbit/s.

### Why sending needs a computer

The correction of the clock needs the USB host, which marks every millisecond on the bus. When the host stops, because
the computer sleeps or is unplugged, Portwright keeps the last correction. After 10 s without a host, or when its
temperature changed by 2 °C, the clock may have drifted too far. The port then stops sending and only listens, and
`pw can status` gives the reason. It sends again once the host is back and the clock is corrected.

A dongle that runs from a charger alone therefore never sends on CAN.

## How many frames fit

Portwright forwards the frames over full-speed USB. In our measurements of other data, that link carried 350 to 640
kB/s, depending on the size of the messages. The table compares it with a bus without any pause between the frames:

| Bus at full load | Frames per second | Over USB, about |
|---|---|---|
| 1 Mbit/s, 8 data bytes | 9 000 | 260 kB/s |
| 1 Mbit/s, no data bytes | 21 000 | 410 kB/s |
| 500 kbit/s / 2 Mbit/s, 64 data bytes | 3 000 | 260 kB/s |
| 1 Mbit/s / 2 Mbit/s, 64 data bytes | 3 300 | 290 kB/s |
| 1 Mbit/s / 5 Mbit/s, 64 data bytes | 7 100 | 620 kB/s |

These numbers are calculated, not measured. A classic bus with 8 data bytes per frame has room to spare. A bus full of
empty frames, or CAN FD with 5 Mbit/s of data at full load, is at the limit of the link. Both ports share the one link.

A queue in the dongle holds the frames while the computer is busy, for about 47 ms at 1 Mbit/s and 15 ms at 5 Mbit/s.
When it is full, the dongle drops new frames and counts them. The command `pw can dump` reports the count on stderr, and
with `--format jsonl` as a record in the stream. Saving a setting in the dongle's flash stops its processor for about 22
ms, so it can cost frames on a busy bus, and these are counted too. Set filters, or avoid saving settings, when every
frame matters.

## CAN from Python

The two ports are `pw.can.plug` and `pw.can.header`. Their method `open()` takes the options of `pw can open` and
returns a bus that sends and receives:

```python
import portwright

with portwright.open() as pw:
    pw.vio.level = 3.3
    pw.power.on()
    with pw.can.plug.open(500_000, data_bitrate=2_000_000) as bus:
        bus.send("321##1DEADBEEF")
        print(bus.flush())
        frame = bus.recv(timeout=1.0)
        if frame is not None:
            print(hex(frame.id), frame.data.hex())
```

The method `send()` queues a frame, and `flush()` waits for the queued frames and tells how many were acknowledged. The
method `recv()` returns `None` when no frame came in time. The number `bus.lost` counts the frames that the dongle
dropped.

### With python-can

Many tools and libraries, such as cantools and the UDS packages, build on
[python-can](https://python-can.readthedocs.io/). The command `pip install "portwright[can]"` installs it, and it then
finds the interface `portwright` by itself:

```python
import can

with can.Bus(interface="portwright", channel="plug", bitrate=500_000) as bus:
    bus.send(can.Message(arbitration_id=0x321, data=[1, 2, 3], is_extended_id=False), timeout=1.0)
    for message in bus:
        print(message)
```

With a `timeout`, `send()` waits for the acknowledge and raises `can.CanTimeoutError` without one. Set the level and the
power of the device before, for example with `pw vio set` and `pw power on`. To use the rest of Portwright's API in the
same script, open the dongle yourself and pass it as `dongle=pw`. Two channels of one dongle need this as well.

For CAN FD, add `fd=True` and `data_bitrate=2_000_000`.

## Try it: CAN through the USB-C plug

The lab [CAN through the USB-C plug](https://github.com/vhrdtech/portwright/tree/main/labs/can-on-the-plug) connects a
board with a CAN controller to the plug, or over three wires to the header.
