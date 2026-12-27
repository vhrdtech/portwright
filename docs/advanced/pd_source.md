---
level: advanced
icon: lucide/plug-zap
---

# Portwright as a power source

PD lets a device agree with its power supply on a voltage and a current, before it draws
more than a plain USB port gives. Portwright can play the power supply for the [[device under test]] on its
[[plug]]. You see how the device's PD controller answers, how long each step takes, and what it asks for. This page
shows how to start the source, how to read the negotiation, and what the source changes on the plug's VBUS.

## How a PD negotiation works

PD runs on CC, a line of the USB Type-C connector next to VBUS. The supply is the PD
source and the device is the PD sink. The source offers its PDOs: each one names a voltage
and the most current at that voltage. The sink picks one of them in a request, and the source accepts it. When
VBUS is at the agreed voltage, the source says so with PS_RDY ("power supply ready").

From then on, both sides keep a [[PD contract]]: the sink may draw the current it asked for, and the source must
supply it. The other side answers each message with GoodCRC, a short receipt. A message without its receipt is
sent again.

<figure class="vz-figure" id="fig:pd-negotiation" markdown="0">
--8<-- "docs/figures/pd_negotiation.svg"
<figcaption>A phone on Portwright's plug negotiates a contract in less than 60 ms. Each message goes one way and its
GoodCRC receipt the other. The times come from the log further down this page.</figcaption>
</figure>

Before any message, the source shows with a pull-up resistor on CC, called Rp, how much current a sink may take
without PD. The sink pulls CC down with its own resistor, called Rd. The source sees Rd, waits until it is stable,
and only then turns VBUS on. This step is the attach.

## What Portwright offers

Portwright's source offers one PDO: 5 V at a current that you choose, from 0.1 A to 3 A. The 5 V come from the
computer's VBUS on the [[receptacle]], so Portwright cannot offer 9 V, 15 V, or 20 V. The offer also sets Rp, so a
sink without PD sees the same limit:

| Offer | Rp tells the sink |
|---|---|
| Up to 0.9 A | Default USB power |
| Up to 1.5 A | 1.5 A |
| Up to 3 A | 3 A |

Do not offer more current than the computer's port supplies. A laptop port often gives 0.9 A or 1.5 A. An offer of 3 A
is only safe from a port or a hub that supplies 3 A.

## Starting the source

The phone from [your first hour](../intro/first_hour.md) has a PD sink. With the source off, `pw pd status` shows `off`.
The command `pw pd source on` starts the source with the default offer of 0.5 A. The phone attaches a moment later, and
the status shows the contract:

```console
--8<-- "docs/generated/advanced/pd_source/start.txt"
```

To limit how long the phone gets power, add a time: `pw pd source on --for 2h`. Portwright then stops the source by itself.
[Turning the power off after a time](../basic/switching_power.md#turning-the-power-off-after-a-time) explains this limit.

The contract line names the CC line in use and the PDO that the phone picked, counted from 1. Then it names the voltage
and the current that the phone asked for. The current in parentheses is the most that the phone could use. Here it is
more than the offer. The phone's request says so with a flag called Capability Mismatch: a bigger offer would charge it
faster.

The source moves through these states:

| State | Meaning |
|---|---|
| `off` | The source is off, CC is open, and VBUS on the plug is off. |
| `unattached` | Rp is on CC, and the source waits for a sink's Rd. |
| `attached` | The source sees Rd. It turns VBUS on, and the PDOs go out. While the computer's VBUS does not fit the offer, or the device supplies VBUS itself, the source waits here with VBUS off. |
| `contract` | The sink asked for a PDO, and the source accepted it and sent PS_RDY. |
| `no-pd` | The sink never answered the PDOs: it has Rd but no PD controller. VBUS stays at 5 V. |
| `failed` | The sink stopped answering after the source reset the link, or the power guard turned VBUS off. VBUS stays off until the sink is unplugged and plugged in again. |

## What the source does to VBUS

While the source runs, it owns the [[plug]]'s VBUS. It turns VBUS on at the attach and off when the sink leaves. It also
sets the [[power guard]] to an Auto mode: 5.5 V, the offer plus 25 %, and their product as the power limit. A sink
that draws much more than it asked for is cut off. The phone draws 450 mA of its 0.5 A, so it stays on:

```console
--8<-- "docs/generated/advanced/pd_source/vbus.txt"
```

The second command shows that `pw power on` is refused while the source runs. Two commands that both drive VBUS would
undo each other, so the firmware takes only one of them. The refusal has [[exit code]] 4, the code for an error that the
[[dongle]] reports.

## Reading the negotiation

The command `pw pd log` prints every message on the CC lines of the [[plug]] and the [[receptacle]], in both directions,
and says what it means. It also prints the attach and each change of VBUS between the messages. A negotiation happens
once per attach, so `--restart` stops the source and starts it again. The option `--for 1` stops the log after 1 s:

```console
--8<-- "docs/generated/advanced/pd_source/log.txt"
```

Each line starts with the [[dongle]]'s time in seconds, your computer's time in UTC, and the port. For a message, the
line then says whether Portwright sends it (`tx`) or receives it (`rx`), and who it is for: `SOP` is the device, `SOP'`
and `SOP''` are the chips in the cable. The name of the message, its header and its raw bytes follow. The first 2 bytes
are the message header, and each 4 bytes after them are one data object.

The indented lines below a message show its content. The phone's request, `82102cc90017`, asks for PDO 1 at 0.5 A. The
decoder follows the USB PD specification R3.2. It never guesses: for a message that it cannot decode, it gives the
reason, and the raw bytes stay on the line above.

The times show where a sink is slow. This phone sends its request 1.9 ms after its receipt for the PDOs. The source
waits 30 ms for it, the longest time that the USB PD specification allows.

With `--out pd.jsonl`, the messages also go to a file as JSON Lines, one message per line, for a script to compare runs.
Each has the dongle's time (`device_time_us`) and the computer's time (`host_time_us`), so you can line the log up with
the log of another tool. Attach and VBUS events are only on the screen.

## Changing the offer

A new offer replaces the running one. The source turns VBUS off and waits 1 s before it offers again, so the sink
sees a detach and a new attach. It then negotiates with the new offer:

```console
--8<-- "docs/generated/advanced/pd_source/current.txt"
```

The option `--sender-response-ms` gives a slow sink more time to answer the PDOs than the 30 ms of the specification. It
is a test setting outside the specification. With it, you measure how much time a sink needs, for example one whose PD
stack runs on a computer.

## Stopping the source

The command `pw pd source off` opens CC and turns the [[plug]]'s VBUS off. After that, `pw power on` works again:

```console
--8<-- "docs/generated/advanced/pd_source/off.txt"
```

## Try it: PD edge cases

The lab [PD edge cases for your own device](https://github.com/vhrdtech/portwright/tree/main/labs/pd-edge-cases) plays
unusual but valid offers against your own PD sink and records how it answers.
