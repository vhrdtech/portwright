#import "../lib.typ": *

#show: lab.with(
  title: [Many clients at once],
  time: "20 min",
  needs: ([Portwright], [a computer], [optionally a second computer on the same network]),
  features: ("CLI-11", "API-21", "CORE-4", "CLI-77", "CORE-12", "API-33", "CLI-46", "GUI-1"),
)

== Goal

Use one Portwright from several places at the same time: `pw` in two terminals, a Python notebook, and a program on its
network interface, and see how they share it without fighting.

== Setup

Portwright has two ways in that work at the same time: its USB control interface and its network interface (NCM). On the
computer, the first `pw` holds the USB interface. When another program asks for the dongle, `pw` hands it to the local
WireWeaver server, which serves both.

#photo[Two terminals and a notebook, all showing the same live current]

== Steps

#steps(cli: [
  ```sh
  pw power on
  pw vio set 3.3                 # the SBU lines, which carry the console, work at this level; it is off after a start
  pw power watch                 # terminal 1: live meter
  pw power cycle --off 1s        # terminal 2: terminal 1 sees the cycle as it happens
  ip addr                        # the computer's address on Portwright's network, 10.x.y.2
  ww --websocket ws://10.x.y.1/ww info     # a network client, at the same time; put in your x and y
  ```
], python: [
  ```python
  import portwright
  pw = portwright.open()
  with pw.uart.plug.open(baud=115200) as con:      # takes the UART for this client
      con.sendline("reboot")
  ```
])

#todo[The app is not published (`GUI-1`), `pw` cannot list the clients yet (`CLI-46`), and a taken function does not name
  its holder yet (`API-33`).]

== What you should see

Every client sees every change: power switched from one terminal shows up in the other at once, because state is
pushed to all observers, not polled. A stream, such as the received bytes of the UART, belongs to the client that opened
it, and another client gets an error until the first one closes it.

== What next

- Lab "A test farm": many clients, many dongles, from other computers too.
