---
level: advanced
icon: lucide/battery-charging
---

# What a charger offers

The label of a USB-C charger often names only its highest power. A device needs more detail: at which voltages the
charger gives how much current, and whether the voltage can be set in small steps. Portwright asks the charger over PD
and prints every offer. This page shows how to connect the charger, how to read the answer, and what stays off for safety.

## Connecting the charger

The charger goes on the [[plug]], and the computer stays on the [[receptacle]]. Push Portwright's plug into the charger's
port, with no cable between them.

Portwright's switch between the two sides stays open during the reading, so the charger's VBUS never meets the
computer's. Switch the plug's VBUS off first with `pw power off`. The [[dongle]] refuses to read while it gives the plug
power itself.

## Reading the offers

The command `pw pd caps` makes Portwright a PD sink. It connects Rd, the pull-down resistor of a sink, to CC, and the
charger turns VBUS on. The charger sends its offers, Portwright asks for 5 V at 100 mA, and the charger agrees. Then
Portwright removes Rd and the charger turns VBUS off:

```console
--8<-- "docs/generated/advanced/pd_charger/caps.txt"
```

This charger speaks PD revision 3. The Type-C current is what it allows a device without PD, at 5 V. Below that, each row
is one offer, with the most power it gives.

| Kind | Meaning |
|---|---|
| `fixed` | One voltage. Every PD charger has the 5 V offer. |
| `PPS` | A range. The sink sets the voltage in steps of 0.02 V, and the current limit too. |
| `AVS` | A range. The sink sets the voltage in steps of 0.1 V. Its current can differ above 15 V. |

The command waits 10 s for a charger. If you need more time to connect it, use `--wait 30s`; the longest wait is 60 s.
Without a charger, the command ends with an error when the time is over.

## Chargers without PD

Some chargers have a USB-C port and no PD controller. For these, `pw pd caps` prints `USB PD: no` and the Type-C current
that the charger announces with Rp, its pull-up resistor on CC. They give 5 V only.

## Offers above 20 V

A charger can offer 28 V, 36 V, or 48 V too. These offers belong to EPR, and a charger sends them only after both sides
enter a special mode. Portwright does not enter it, because its power path ends at [[fact:vbus.voltage.max]]. When the
charger says that it has such offers, the command prints a note.

## Keeping two supplies apart

Until the charger's VBUS is gone, Portwright refuses to turn the plug's VBUS on. This holds for `pw power on`, for power
cycles, for the button, and for the setting that applies at the start. The reading itself is refused in these cases:

- The plug's VBUS is on. The error says to switch it off first:

    ```console
    --8<-- "docs/generated/advanced/pd_charger/refused.txt"
    ```

- The device on the plug supplies VBUS before Portwright connects Rd. A USB-C charger waits for Rd.
- An SWD session or the PD source uses the plug.

Portwright never asks for more than 5 V. If a charger gives more than 5.5 V anyway, Portwright removes Rd at once, and the
answer says so.

## The messages behind the answer

The command `pw pd log` shows the messages of a reading as it shows those of [the PD source](pd_source.md). Start
`pw pd log --follow` in a second terminal, and then run `pw pd caps`.

## Reading a charger from a script

With `--format json`, the command prints one JSON object with the list `offers`. In Python, `pw.pd.caps()` returns the same
answer as an object, with voltages in V and currents in A.

## Try it: compare your chargers

The lab [Charger inspector](https://github.com/vhrdtech/portwright/tree/main/labs/charger-inspector) reads several
chargers and compares them with their labels.
