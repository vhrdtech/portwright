---
level: basic
icon: lucide/rocket
---

# Your first hour

In this hour, you install `pw`, connect Portwright between your computer and a phone, and charge the phone through
it while you read its current. A phone makes a good first device. It has a USB-C port, takes power without any
setup, and draws enough current to show up clearly on the meter. Any other device with a USB-C port works the
same way.

You need a Portwright, a phone or another device with a USB-C port, and a USB-C cable from your computer. The steps
use Linux; the [installation reference](../reference/installation.md) covers the other systems as they arrive.

## Installing pw

The command-line tool is called `portwright`, and `pw` is its short name. Every example in this book uses `pw`.
Until packages are published, you build the tool from source with Rust:

1. Install Rust with [rustup](https://rustup.rs/).
2. Clone the repository and install the tool:

    ```console
    $ git clone https://github.com/vhrdtech/portwright
    $ cd portwright
    $ cargo install --locked --path portwright-cli
    ```

3. Give it its short name, next to the installed binary:

    ```console
    $ ln -s portwright ~/.cargo/bin/pw
    ```

4. Allow your user to open Portwright without root. A [[udev rule]] grants this access to the user logged in at the
   computer. The `pw` command prints the rule, and you write it to the system with `sudo`:

    ```console
    $ pw udev generate | sudo tee /etc/udev/rules.d/60-portwright.rules
    $ sudo udevadm control --reload-rules
    $ sudo udevadm trigger
    ```

If you have [just](https://just.systems/) installed, `just install` in the repository does steps 2 and 3 and also
installs the shell completions.

## Finding Portwright

Push Portwright's [[plug]] into the phone first, then connect the cable from your computer to its [[receptacle]].
Portwright starts with the phone's power off, so the phone does not start charging yet. It sees only Portwright.

The `pw device list` command lists every Portwright on your computer, and `pw info` shows the one you work with:

```console
--8<-- "docs/generated/intro/first_hour/find.txt"
```

The serial number identifies this Portwright. With several of them on one computer, you pick one with
`--device` and its serial number or its index in the list. The `firmware` and `api` lines show which firmware runs
on the board and which version of the device's interface it speaks. A `pw` that cannot work with that version
reports an incompatible firmware.

## Turning on the phone's power

Inside Portwright, the phone's VBUS runs through a switch and then through the meter. The USB data passes
Portwright's hub and is connected from power-up, so the phone can talk to your computer as soon as it has power.

<figure class="vz-figure" id="fig:first-hour-setup" markdown="0">
--8<-- "docs/figures/first_hour_setup.svg"
<figcaption>The switch is open after power-up. Turning the power on closes it, and the meter then measures what the
phone draws.</figcaption>
</figure>

The `pw power status` command shows the two power switches and the meter in one table. The [[plug]]'s VBUS is the
phone's supply, and it is off. The meter shows the computer's 5 V and no current:

```console
--8<-- "docs/generated/intro/first_hour/power_on.txt"
```

After `pw power on`, the phone gets its power and starts to charge. The `pw power meter` command takes one reading
of the voltage, current, and power. The phone draws about 1 A at first and asks for more over the next few seconds.

The `pw power on` command reads the switch back after it writes it. If the switch did not end up on, `pw` says why
and exits with an error. A script that turns on the power can rely on the [[exit code]].

## Watching the current

A single reading shows a moment; `pw power watch` shows the current over time. Here it prints one reading every
500 ms and stops after six:

```console
--8<-- "docs/generated/intro/first_hour/watch.txt"
```

The phone now charges at about 1.4 A. The first column is the time since the first reading. Without `--count`, the
command runs until you press Ctrl+C.

The `pw power totals` command adds up what the phone took since Portwright started: the charge in mAh, the energy
in mWh, and the highest current. These totals answer questions that a single reading cannot, such as how much energy
a device takes to start up.

For a longer look, `pw power plot` draws the readings as live charts that fill the terminal. Here it shows the current
and the power of the last 10 s:

/// cast | `pw power plot --window 10s`: the phone's current and power while it charges
    recording: docs/generated/intro/first_hour/plot.cast
    transcript: docs/generated/intro/first_hour/plot.txt
    label: cast:power-plot
///

The charts move on with every new reading. Press `q` to leave them, Space to pause them, and `+` or `-` to zoom the
time axis.

## Turning off the power

When you are done, turn the phone's power off again:

```console
--8<-- "docs/generated/intro/first_hour/off.txt"
```

The phone stops charging, and the red LED at the [[plug]] end goes off. The power stays off until you turn it on again,
even if Portwright restarts.

## What to read next

You charged a phone through Portwright and measured it. Before you connect a device that draws more current, or one
that has its own power supply, read [limits and safety](limits.md). It explains what Portwright can take and how it
cuts the power when a device draws too much.
