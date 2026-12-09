---
level: basic
icon: lucide/terminal
---

# The serial console

This page teaches you to open a serial console on the plug, and explains how the transmit and receive lines flip by themselves.

A serial console is a text conversation with the device under test: you send a line, and its shell answers. Portwright reaches the device over a UART (universal asynchronous receiver-transmitter), a two-wire serial link. The dongle has two of them: the plug UART on the two sideband use (SBU) pins of the USB Type-C connector, and the header UART on pins `io7` (transmit) and `io8` (receive) of the header. `pw uart` takes `--port plug` (the default) or `--port header`.

## Where the SBU pins stand

A Type-C cable can be plugged in either way, so the device's transmit line is on SBU1 in one orientation and on SBU2 in the other. The dongle follows the orientation by itself and swaps its transmit and receive lines to match. `pw sbu status` shows whether the pins have a function, and `pw sbu orientation` shows which way the cable is plugged and who holds the pins.

```console
--8<-- "docs/generated/basic/serial_console/sbu.txt"
```

The pins have no function until something opens the UART. The dongle also never drives them while the device gets no power from the dongle, because a device with its own supply could be damaged. Switch the power on first, or pass `--allow-back-feed` to `pw uart open` when you know the device has its own supply.

## Talking to the shell

`pw uart open` is a terminal: what you type goes out on the transmit line, and what the device sends appears on the screen. It also works in a pipe, which makes it a good building block for scripts. The command below sends one line, prints the answer, and ends as soon as the received text contains the prompt `> `.

```console
--8<-- "docs/generated/basic/serial_console/open.txt"
```

Without `--until`, `pw uart open` ends once the input is finished and the line has been quiet for `--linger` (500 ms by default). From a terminal it runs until you press Ctrl-C. The line settings come from `--baud` and `--framing` (for example `--baud 921600 --framing 7E2`); the plug UART takes the saved `settings.uart_plug` when you give neither. `--eol` sets what the end of a line becomes on the wire, `cr` or `crlf` for devices that expect a carriage return.

## Reading the console in a script

With `--format jsonl`, `pw uart open` prints one JSON object per received line instead of the raw bytes. The `text` field holds the line, with control characters written as `\xNN`.

```console
--8<-- "docs/generated/basic/serial_console/jsonl.txt"
```

`pw uart monitor` listens on both SBU lines without driving either, which is useful when you do not know which line is the device's transmit line, or when you want to watch both sides of a link. In `jsonl` each record also carries the dongle's time of the first byte, in microseconds. `pw uart open` refuses `--format json`, because a console has no end at which one JSON value could be written.

## Using your own terminal program

Programs such as picocom, minicom, or pyserial want a serial port, not a pipe. `pw uart pty` creates a pseudo-terminal, a virtual serial port, and connects it to the UART. It prints the path of the port and keeps running until you press Ctrl-C.

```console
$ pw uart pty --link /tmp/dut
/tmp/dut
```

Open `/tmp/dut` from another terminal, for example with `picocom /tmp/dut`. Without `--link`, the path is a name such as `/dev/pts/5` that changes on every run. The baud rate and framing come from `pw uart pty --baud` and `--framing`; the settings that your terminal program applies to the virtual port are not passed on to the dongle. The command exists on Linux and macOS.

## Waiting for a line from the device

A test often has to wait until the device says that it is ready. `pw uart expect` reads the console without sending anything and ends as soon as a received line contains the text you give. It prints the matching line and exits with code 0. The exit code is 5 when `--timeout` (30 s by default) runs out before a match, and 1 when a line contains the text of a `--fail-on` option, which can be given more than once and is tested first. With `--regex`, the pattern and the `--fail-on` options are regular expressions instead of plain text. `--log FILE` writes everything received to a file, whatever the outcome.

A line that arrives while no `pw` is listening is lost, as on any serial line, so the command has to run before the device starts. `--power-cycle` does this for you: it opens the UART, cuts VBUS for 500 ms (or the time you give), and then waits. The first command below waits for the end of the boot log, the second stops at a line that must not appear, and the third gives up after 1 s:

```console
--8<-- "docs/generated/basic/serial_console/expect.txt"
```

The line that is still being received is tested too, so a prompt such as `> ` matches although no line end follows it. Control characters in a line are written as `\xNN` before the test, as in the `jsonl` records of `pw uart open`. With `--format jsonl` or `--format json`, a match prints one object with the keys `result`, `line`, and `elapsed_ms`.

## Sending a break and handing the pins back

`pw uart break` holds the transmit line low for 250 ms, which some bootloaders read as a request to stop. `pw sbu release` ends the console and gives the pins back, so that another `pw` in another terminal sees them free. A command that needs an open port fails afterwards with exit code 4.

```console
--8<-- "docs/generated/basic/serial_console/release.txt"
```
