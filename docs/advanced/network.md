---
level: advanced
icon: lucide/network
---

# The network interface

This page shows how to reach Portwright from a browser or over the network protocols, and who can reach it that way.
Read the section on access before you plug Portwright into a computer that other people use.

Besides its WireWeaver USB interface, Portwright appears on the computer as a network adapter. The adapter follows the
USB Network Control Model (NCM), which Linux, macOS, and Windows 11 support without an extra driver. The network has
exactly two members: Portwright and the computer. Nothing leaves it for your office network or for the internet.

!!! note

    The network interface was built and tested without hardware. It has not run on a rev B board yet.

The network interface is part of the standard firmware, which every board is shipped with. The lab firmware has CAN in its
place, as the page about [the two firmwares](variants.md) explains.

## Finding the address

Portwright gives the computer an address over the Dynamic Host Configuration Protocol (DHCP), so there is nothing to
configure. The addresses are made from the unique ID of the microcontroller. They stay the same after every restart,
and two dongles on one computer almost always get different ones.

| Member | Address |
|---|---|
| Portwright | `10.x.y.1` |
| Computer | `10.x.y.2` |

To find `x` and `y`, list the addresses of the computer. If the computer has `10.171.36.2`, for example, Portwright is at
`10.171.36.1`.

The DHCP answer contains no router and no name server. The computer therefore keeps its default route and its own name
servers. This matters most on a computer that you reach over SSH: when you plug in Portwright, the connection stays.

## Opening the start page

Open `http://10.x.y.1` in a browser. The start page first connects to Portwright and says whether it answers. It then
loads the app from `https://scopewright.vhrd.tech`:

- Chromium, Chrome, and Edge move to the app's own HTTPS page, which connects back to Portwright. An HTTPS page may use
  the graphics interface WebGPU.
- Firefox and Safari do not let an HTTPS page connect to a local address. They load the app into the start page.

The app comes from the internet, so the computer needs access to it. The app is not published yet. Until it is, the
start page says that it could not load the app, and still shows whether Portwright answers.

## Connecting a program

The network carries the same interface as USB, over two protocols:

| Protocol | Address |
|---|---|
| WebSocket | `ws://10.x.y.1/ww` |
| UDP | `10.x.y.1`, port 9000 |

The WireWeaver command-line tool `ww` takes the WebSocket address in place of a USB device:

```console
$ ww --websocket ws://10.x.y.1/ww info
```

One network client is served at a time. While it is connected, another WebSocket gets the status 503, and UDP packets
of other programs are dropped. A UDP client that starts again from another port takes the place of the one before it.

## Using USB and the network together

A program on USB, such as `pw`, and one network client work side by side. Both see every change, and the last write
wins: if `pw` turns the plug's power off while the app turns it on, the later of the two decides.

A stream, such as the received bytes of a serial port, belongs to the client that opened it. The other client gets an
error when it opens the same stream, until the first one closes it or disconnects.

## Who has access

Portwright switches power, so not every program should reach it. The network interface makes these decisions:

- **Web pages cannot connect.** A browser tells Portwright which page opens a connection. Portwright accepts only its
  own start page and the app at `https://scopewright.vhrd.tech`. It also refuses requests that name another host, so a
  page cannot pose as Portwright by changing where its name points.
- **Every local program can connect.** On Linux, the USB interface needs a [udev rule](../reference/cli/udev.md), and
  the network interface does not. Any user of the computer, and any container or virtual machine that shares its
  network, can control Portwright.
- **Other computers cannot connect directly.** Portwright answers only the computer that it is plugged into. If you
  forward its port, however, everyone who reaches the forwarded port can control it.

On a computer that other people use, build the firmware without the cargo feature `net` if this is too much access.

## Reaching a dongle on a remote computer

Forward a local port to Portwright with SSH:

```console
$ ssh -L 8080:10.x.y.1:80 lab-pc
```

Then open `http://localhost:8080`. The start page works as it does on the remote computer. Only the page from this exact
address and port may connect, so another web server on your own computer stays out.
