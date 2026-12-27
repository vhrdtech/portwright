---
level: advanced
icon: lucide/unplug
---

# When a program is gone

A test program switches the supply of a device on and then crashes. The [[dongle]] doesn't notice this, and the
supply stays on until somebody switches it off. A hold changes this. A program that holds an output sends a sign of
life about twice per second. When the signs stop, Portwright switches the output off by itself.

Holds are optional, and only the [lab firmware](variants.md) has them. The standard firmware refuses a hold as not
supported, because its flash memory has no room for them. The program then knows that nothing protects its outputs.

!!! warning
    A hold is not a safety system. It is software on both sides, and it covers programs and links that end, nothing
    else. Never let it be the only thing between a fault and an injury or a fire. Use a trip limit, a fuse, or an
    emergency stop for that.

## What can be held

A program holds one or more of these three parts. When the program is gone, Portwright writes the values in the last
column:

| Part | Name in the API | What goes off |
|---|---|---|
| The [[plug]] | `plug` | The USB PD source, and then VBUS |
| [[VIO]] | `vio` | VIO goes to 0 V |
| The header | `header` | The relay opens |

Everything else stays as it is: the data switch and the orientation of the plug, the header's VBUS switch, and the
pins H1 and H2.

The order on the [[plug]] matters. While the [PD source](pd_source.md) runs, it alone switches VBUS, so Portwright ends the
source first.

## How long Portwright waits

The hold time is 2 s, unless the program asks for another one of up to 60 s. Portwright waits this long after the last
sign of life. Choose a longer time only when the program can pause for longer, because the outputs stay on during that
time too.

A program can also use the [[dongle]] through the local WireWeaver server. When such a program is killed, the server
sees its end, and the outputs go off at once.

## Commands of `pw` take no hold

A command such as `pw power on` ends after a moment, and its purpose is that the supply stays on. So `pw` never takes
a hold, and what it switches on stays on after it exits.

To protect a shell script that uses `pw`, run it under `ww hold`. The tool `ww` is the command-line tool of WireWeaver,
the protocol that Portwright uses. It holds the [[plug]] while the script runs:

```sh
ww hold plug -- ./soak_test.sh
```

When the script ends with [[exit code]] 0, `ww` ends the hold in order. With any other code, it reports the program as
lost. The plug goes off in both cases. The command `ww lifecycle show` prints what each part does at the end of a hold,
who holds it, and how the last hold ended.

## Taking a hold from Rust

The [Rust library](rust_library.md) takes a hold with the method `hold` of a part. Take it before you switch anything
on. If another program holds the [[plug]], the call fails while the supply is still off:

```rust title="examples/hold_supply.rs"
--8<-- "portwright-core/examples/hold_supply.rs:run"
```

The program gives the signs of life with `alive()`, from the loop that does the work. If the loop hangs, the signs stop
too, and the supply goes off. When the hold is lost, `alive()` and every later write to the plug fail. Nothing switches
on again by itself: the program has to take a new hold first.

The way a hold ends says what happens to the outputs:

| How the hold ends | What Portwright does |
|---|---|
| `end(HoldEnd::Closed)` | It switches the part off. |
| `end(HoldEnd::Leave)` | It changes nothing. The output stays on, and nothing watches it. |
| The `Hold` is dropped | It switches the part off. |
| The process is killed, or the computer hangs | It switches the part off after the hold time, or at once when the local server sees the end. |

The Python package has no holds yet. Run a Python program under `ww hold` instead.

## Restarts and updates

While a program holds a part, a restart and a [firmware update](../basic/firmware_update.md) are refused as in use, to
that program too. End the hold first.

A restart of Portwright switches the held outputs off by itself. Then the settings `plug_vbus_at_boot` and
`vio_at_boot` decide what comes on again, and no hold watches it. With `plug_vbus_at_boot` at its default, VBUS stays
off until a program switches it on.

## What a hold does not cover

- The firmware of Portwright hangs. The code that ends the hold does not run either.
- The program is alive and sets a wrong voltage or current. Its signs of life arrive, so Portwright does nothing.
- A switch is damaged and no longer opens.
- A fault that needs an answer within less than the hold time. The [trip limits](pd_limits.md) act within
  about 30 ms, with or without a hold.
