#import "../lib.typ": *

#show: lab.with(
  title: [Portwright on the network],
  time: "15 min",
  needs: ([Portwright], [a computer], [the WireWeaver tool `ww`, for the last step]),
  features: ("API-21", "GUI-1", "API-28"),
)

== Goal

Reach Portwright over the network: it shows up as a small USB network adapter, serves a start page, and answers programs
over WebSocket.

== Steps

#steps(cli: [
  ```sh
  ip addr                        # a new interface (usb0 / enx...) with the address 10.x.y.2
  xdg-open http://10.x.y.1       # the start page; put in your x and y
  ww --websocket ws://10.x.y.1/ww info     # the same interface as over USB
  ```
])

#todo[The app that the start page loads is not published (`GUI-1`), and the UART as a TCP port is not built (`API-28`).]

== What you should see

The interface comes up within a few seconds on Linux, macOS and Windows 11 with no driver. The start page says whether
Portwright answers. Until the app is published, it also says that it could not load the app.

#tip[Two dongles on one computer almost always get different addresses, because `x` and `y` come from the unique ID of
  the microcontroller.]

== What next

- Lab "Drive Portwright from a web page": the same app from our website, straight over USB, in Chrome.
