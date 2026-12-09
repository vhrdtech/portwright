---
level: basic
icon: lucide/network
---

# The USB hub

This page will explain which ports the built-in USB hub gives you and how your devices appear on the computer.

## Hub health

`pw hub status` shows whether the hub works, how often the firmware had to recover it since the dongle booted, and why it was last lost. The firmware recovers a hub that lost its configuration by itself, for example after a brown-out; `pw hub recover` does it on request. The dongle and everything behind it drop off USB for about 2 s.

```console
--8<-- "docs/generated/basic/hub/status.txt"
```
