---
level: basic
icon: lucide/terminal
---

# The serial console

Most development boards print a boot log and offer a small shell on a serial line. Portwright carries that serial line
over the USB Type-C cable itself, on its two SBU pins. A board on the [[plug]] therefore needs no extra wires for its
console. This page shows how to open the console and how Portwright copes with a cable plugged in either way. It also
shows how a script waits for a line from the [[device under test]].

## What a UART is

A UART sends bytes one bit at a time on one wire and receives them on another. Each side has a transmit line (TX) and a
receive line (RX), and one side's TX connects to the other side's RX. Both sides must agree on the line settings: the
baud rate, which is the number of bits per second, and the framing. The framing names the data bits, the parity, and the
stop bits; `8N1` means eight data bits, no parity, and one stop bit.

<figure class="vz-figure" id="fig:uart-frame" markdown="0">
--8<-- "docs/figures/uart_frame.svg"
<figcaption>The letter A, byte 0x41, in 8N1: a start bit, eight data bits with the lowest first, and a stop bit. A
break holds the line low for longer than a byte.</figcaption>
</figure>

Portwright has two UARTs:

| UART | Pins | `--port` |
|---|---|---|
| Plug UART | SBU1 and SBU2 of the plug, TX and RX set by the cable orientation | `plug`, the default of most commands |
| Header UART | H1 (TX) and H2 (RX) of the header J701 | `header` |

The commands are the same for both ports. This page uses the UART on the [[plug]], and the [last
section](#the-header-uart) shows the header UART.

## Setting the signal level

Both UARTs run at [[VIO]], the signal level that Portwright sets for the SBU pins and the header pins H1 to H3. VIO is
off when Portwright starts, unless the setting `vio_at_boot` gives a level, and you set it from
[[fact:operating.vio.min]] to [[fact:operating.vio.max]]. While it is off, a command that uses the SBU pins fails with
[[exit code]] 4, and its message names `pw vio set`. Set it to the I/O voltage of the device. A microcontroller that
runs its pins from 1.8 V, for example, needs VIO at 1.8 V and no level adapter.

The command `pw vio status` shows the level and the range that the board takes, and `pw vio set` changes the level.
The command returns once VIO is at the new level, and `pw vio set 0` switches it off.
The command `pw sbu status` then shows the new level of the SBU pins:

```console
--8<-- "docs/generated/basic/serial_console/vio.txt"
```

The command `pw vio set` also takes millivolts, as in `pw vio set 1800mV`. A level outside the range fails with [[exit
code]] 4 and leaves VIO as it was. The I2C buses and the GPIO pins on the same lines run at the same level, so one
setting covers all of them. The header pin H0 always works at [[fact:header.level-h0.typ]].

When you do not know the device's I/O voltage, the command `pw vio detect` measures it and sets VIO to it. The device
must be powered and hold one of the SBU pins high, as the TX of an idle UART or a pull-up resistor on an I2C bus does.
Portwright drives nothing during the measurement:

```console
--8<-- "docs/generated/basic/serial_console/vio_detect.txt"
```

The command finds 1.2 V, 1.8 V, 2.5 V, and 3.3 V. In any other case it says what it measured, leaves VIO as it was, and
ends with [[exit code]] 1. It never guesses. It is refused while the SBU pins are in use, so run `pw sbu release` first.

The plug UART makes the same measurement before it sends. When the device's level is below VIO, sending at VIO would
exceed the supply of the device's pins. Portwright then sends nothing, and `pw uart` prints a warning that names
`pw vio detect`. A device that gets power from the plug may need a moment to start. For 2 seconds after power-on, Portwright waits
for a device that holds no pin high before it sends. The check has limits: it does not see a level above VIO, and it
does not see a device that keeps its pins low for longer.

To have VIO on at every start, save the level with `pw settings set vio_at_boot 1.8V`. It applies from the next start
on, also after a crash. `pw settings set vio_at_boot off` goes back to VIO off. Save a level only while the lines go to
devices that take it: Portwright drives VIO before you can check what is connected.

When VIO does not get to the level, or leaves it later, Portwright switches it off. A short to ground does this, and so
does a device that feeds more than 20 mA into the lines. The commands `pw vio set` and `pw vio status` then fail until
you set VIO again.

## How the transmit and receive lines flip

A USB Type-C connector fits either way up. When you turn the cable over, the device's TX moves from one SBU pin to the
other. A fixed wiring would therefore work in only one of the two orientations. Portwright swaps its own TX and RX
instead, so the console works both ways, as [[fig:uart-flip]] shows.

<figure class="vz-figure" id="fig:uart-flip" markdown="0">
--8<-- "docs/figures/uart_flip.svg"
<figcaption>With the cable one way, Portwright transmits on SBU1 and receives on SBU2. With the cable flipped, the
device transmits on SBU1, and Portwright swaps its lines to match.</figcaption>
</figure>

The orientation setting is `auto` by default. In `auto`, Portwright listens before it drives anything. A UART's TX
idles high, so the SBU pin that is high is the device's TX. Portwright receives on that pin and transmits on the other
one. While both pins read low, for example because the device is still off, Portwright drives neither pin and keeps
looking, once every millisecond.

So the console can start before the device does: `auto` finds the right way as soon as the device switches its TX on.
The few bytes the device sends in the first millisecond after that can be lost. For a device whose TX does not idle
high, set the orientation by hand with `pw sbu orientation normal` or `pw sbu orientation swapped`. The setting also
applies to SWD on the same pins. The command `pw sbu status` shows who uses the SBU pins, and `pw sbu orientation` shows
the setting:

```console
--8<-- "docs/generated/basic/serial_console/sbu.txt"
```

## Opening the console

The command `pw uart open` is a terminal: what you type goes out on TX, and what the device sends appears on the screen.
From a terminal it runs until you press Ctrl+C. It also works in a pipe, which makes it a building block for scripts.
The second command below sends one line to the board's shell and ends as soon as the received text contains the prompt
`> `:

```console
--8<-- "docs/generated/basic/serial_console/open.txt"
```

Without `--until`, `pw uart open` ends once its input is finished and the line has been quiet for 500 ms (set it with
`--linger`). The `--eol` option sets what a line end becomes on the wire: `cr` or `crlf` for a device that expects a
carriage return.

Portwright does not drive the SBU pins while the device gets no power from it. A pin driven high can power an
unpowered device through its input protection, which is called [[back-feeding]]. That is why the transcript switches
the power on first. A device with its own supply idles its TX high, and Portwright then drives the pins without help.
If yours does not, pass `--allow-back-feed` to `pw uart open`.

!!! warning "Check the guard on your dongle"
    The firmware of a new [[dongle]] leaves this guard off today, so the console can drive the SBU pins of an unpowered
    device. Run `pw settings show` and look for `back-feed guard on` on the line `uart_plug`. Until it shows, switch
    the device's power on before you open the console.

## Setting the baud rate and framing

The `--baud` and `--framing` options of `pw uart open` set the line for one run, for example
`--baud 921600 --framing 7E2`. The command `pw uart configure` sets it until Portwright resets and prints what it set. A
UART divides its clock by a whole number, so the baud rate it reaches can differ a little from the one you ask for. The
command shows by how much:

```console
--8<-- "docs/generated/basic/serial_console/configure.txt"
```

Most UARTs accept up to about 2 % of difference, so the 6 MBd line above may not work with every device. The UART on the
[[plug]] takes [[fact:uart.baud-sbu.value]], and the header UART up to [[fact:uart.baud-header.max]]. The level
converters on the SBU pins pass the highest rate in both directions in a circuit simulation at 1.2 V, 1.8 V, and 3.3 V.
This has not been measured on a board. The framing takes [[fact:uart.data-bits.min]] or
[[fact:uart.data-bits.max]] data bits, no, even, or odd parity, and 1 or 2 stop bits.

When you omit `--baud` and `--framing`, the plug UART uses a saved default, which survives a reset. You set it with
`pw settings set`. Its `--back-feed-guard off` option saves `--allow-back-feed` as the default, and `on` restores
the guard:

```console
--8<-- "docs/generated/basic/serial_console/settings.txt"
```

## Reading the console in a script

With `--format jsonl`, `pw uart open` prints one JSON object per received line instead of the raw bytes. The `text`
field holds the line, with control characters written as `\xNN`:

```console
--8<-- "docs/generated/basic/serial_console/jsonl.txt"
```

The command `pw uart open` refuses `--format json`, because a console has no end at which one JSON value could be
written. To listen on both SBU pins without driving either, use `pw uart monitor`. It helps when you do not know which
pin carries the device's TX. It can also watch both sides of a link between two other devices.

## Using your own terminal program

Programs such as picocom, minicom, PuTTY, or pyserial want a serial port. Portwright is one: the computer lists the plug
UART as an ordinary USB serial port, next to the port that `pw` uses. It needs no `pw` on the computer. On Linux the port
is `/dev/ttyACM0` or a higher number, on macOS its name starts with `/dev/cu.usbmodem`, and on Windows it is a COM port.
On Linux, the [udev rule](../reference/installation.md#give-your-user-access-to-the-dongle) gives your user access to the
port and keeps ModemManager, which looks for modems on serial ports, from sending commands to your device.

Set [[VIO]] and switch the device's power on first, then open the port:

```sh
pw vio set 3.3
pw power on
picocom -b 115200 /dev/ttyACM0
```

The baud rate, the framing, and a break come from your terminal program. The orientation and the guard against
[[back-feeding]] work as for `pw uart open`, and the guard follows the saved setting `uart_plug`. The port takes 7 or 8
data bits, no, even, or odd parity, and 1 or 2 stop bits.

When Portwright cannot send, it says why in one line that starts with `[portwright]`. While VIO is off, for example, the
line names `pw vio detect` and `pw vio set`. The port stays open, and it starts to work once you set VIO. A program that
reads the port sees these lines among the received data.

The plug UART has one owner at a time:

- An open serial port keeps the UART. `pw uart open` then fails and names the serial port as the owner.
- A `pw` command that configured the UART keeps it too, also after the command ends. The serial port then tells you so.
  Run `pw sbu release`, close the port, and open it again.
- `pw sbu release` takes the UART from either owner.

The command `pw sbu status` shows the owner: `uart (acm)` is the serial port, and `uart (wireweaver)` is `pw`. While the
serial port is open, `pw uart monitor` still works and shows both directions at the settings of your terminal program.

!!! note "Programs that leave DTR off"
    Portwright sees that the port is open by the control signal DTR (data terminal ready). Almost every program switches
    it on. If yours has a setting for DTR, leave it on, because the port stays silent without it.

The command `pw uart pty` is another way for Linux and macOS. It creates a pseudo-terminal, which is a virtual serial
port, connects it to a UART, and runs until you press Ctrl+C. Use it for the [header UART](#the-header-uart), which has no
USB serial port, or for a port with a fixed name: `pw uart pty --link /tmp/dut` makes `/tmp/dut`. The line settings come
from its `--baud` and `--framing` options. The settings that your terminal program applies to the virtual port do not
reach Portwright.

## Using both UARTs at once

The plug UART and the header UART work the same way, and you can use both at the same time. Portwright keeps received
bytes in a buffer until your computer fetches them. The two UARTs share this buffer. One open UART can fill all
[[fact:uart.receive-buffer.typ]] of it, and two open UARTs get 4 KiB each.

The buffer covers short pauses of the computer. At 921600 Bd, one open UART bridges a pause of about 80 ms, and two
bridge about 39 ms each. When the pause is longer, Portwright drops the bytes that find no room, counts them, and reports how
many are missing at that place in the data.

Portwright compresses the received data of one UART at a time, the one that you open first. The other one sends its data
uncompressed, which matters only at several megabaud, where USB can become slower than the line. To compress a
particular UART, open it first.

## Waiting for a line from the device

A test often has to wait until the device says that it is ready. The command `pw uart expect` reads the console without
sending anything and ends as soon as a received line contains the text that you give. It prints the matching line and
exits with these codes:

| Exit code | Meaning |
|---|---|
| 0 | A line matched. |
| 1 | A line matched a `--fail-on` text. These are tested first. |
| 5 | The `--timeout` ran out, 30 s by default. |

A line that arrives while nothing listens is lost, as on any serial line, so the command has to run before the device
starts. The `--power-cycle` option does this for you: it opens the UART, cuts VBUS for 500 ms (or the time that you
give), and then waits. Below, the first command waits for the end of the boot log. The second stops at a line that must
not appear, and the third gives up after 1 s:

```console
--8<-- "docs/generated/basic/serial_console/expect.txt"
```

The line that is still arriving is tested too, so a prompt such as `> ` matches although no line end follows it. With
`--regex`, the texts are regular expressions. The `--log` option writes everything received to a file, whatever the
outcome.

## Sending a break and handing the pins back

A break holds TX low for longer than one byte takes. Some bootloaders read it as a request to stop and wait for
commands. The command `pw uart break` sends one of 250 ms; `--for` sets another length, up to 5 s.

The command `pw sbu release` ends the console and leaves both SBU pins floating. Call it before you cut the device's
power, so that nothing on the SBU pins can power it. A command that needs the open port fails afterwards with [[exit
code]] 4:

```console
--8<-- "docs/generated/basic/serial_console/release.txt"
```

## The header UART

The header UART works the same way on H1 and H2 of the header J701, without the flip. A wire from H1 to H2 makes a
loopback, so every byte that Portwright sends comes back. That is a quick test of the port and of your script:

```console
--8<-- "docs/generated/basic/serial_console/header.txt"
```

## Try it: Serial console over the USB-C cable

The lab [Serial console over the USB-C cable](https://github.com/vhrdtech/portwright/tree/main/labs/serial-console)
reaches a development board's console with three wires to the header, or through the same USB-C cable that powers
the board, with the cable either way round. It opens the console with `pw uart open`, listens with `pw uart monitor`, and
connects a terminal program through `pw uart pty`.
