---
level: basic
icon: lucide/square-terminal
---

# A shell script

The commands you type by hand also work in a shell script. A script repeats a test the same way every time, on
every board, and its [[exit code]] tells a build server whether the board passed. This page builds a smoke test from
the formats and exit codes of the [previous page](output_and_exit_codes.md). A smoke test is a short first check,
here that a board powers up without drawing too much current.

## The smoke test

The script powers the board on Portwright's [[plug]] with a current limit, records its current for 2 s, and prints
the totals. At the end it asks Portwright whether the power is still on. If Portwright had to cut the power, the
board drew more than the limit, and the script fails:

```bash title="smoke.sh"
--8<-- "portwright_bench/scripts/smoke.sh"
```

The script needs `bash` and `jq`, a small program that reads JSON. Most Linux distributions have a `jq` package.

## How the script works

Each part of the script has one job:

| Part | What it does |
|---|---|
| `set -euo pipefail` | Stops the script at the first command that fails, with that command's exit code |
| `trip=${1:-1A}` | Takes the current limit from the first argument, 1 A without one |
| `pw power on --trip` | Turns on the plug's VBUS and adds the current limit to the [[power guard]] |
| `trap ... EXIT` | Turns the power off again when the script ends, whether it passes, fails, or breaks |
| `pw power watch` | Writes 20 readings, one every 100 ms, as JSON Lines to `current.jsonl` |
| `pw power totals` | Prints the charge, the energy, and the peak current since the power came on |
| `jq -e` | Tests one field of the status and fails when the plug's VBUS is no longer on |

Because of `set -e`, you do not have to test `$?` after each `pw` line: any line that fails ends the script. The
`--count` option makes `pw power watch` stop by itself, so the script needs no timer.

The status test reads the field `.plug.vbus`. It is `"on"` while the [[plug]]'s VBUS is on, and after a trip it holds
the reason instead. The test then fails, and the script prints a message on standard error and exits with 1.

## Running it

Make the script executable once with `chmod +x smoke.sh`, then run it with the board on Portwright's [[plug]]. The
board in this example draws 620 mA for a moment while it starts, and about 42 mA after that, as [[fig:smoke-current]]
shows. The script prints:

<figure class="vz-figure" id="fig:smoke-current" markdown="0">
--8<-- "docs/figures/smoke_current.svg"
<figcaption>The board's current over the 2 s the script records. Its start-up peak decides which limit it
passes.</figcaption>
</figure>

```console
--8<-- "docs/generated/basic/shell_script/pass.txt"
```

The totals line shows the peak of 620.6 mA, under the 1 A limit, so the script prints `PASS` and exits with 0.

With a limit of 0.3 A, the start-up peak is too much. Portwright cuts the power during the first readings, so the
totals show almost no charge, and the script fails:

```console
--8<-- "docs/generated/basic/shell_script/fail.txt"
```

## Why the status check comes last

The `pw power on` line exits with 0 in both runs, so its [[exit code]] alone cannot tell the runs apart. It turns the
power on and reads the switch back, and at that moment the switch is on. The trip comes later, when the board draws its
start-up current. Only the status at the end shows that Portwright cut the power.

A test that relies on the exit code of `pw power on` alone would pass a board with a short circuit. Check the result
you care about after the device had time to show it: the power status, a reading, or the totals.

## Using the result

A build server such as GitHub Actions or GitLab CI runs the script as a step. It marks the step failed when the
[[exit code]] is not 0. The file `current.jsonl` stays in the directory, so the build server can keep it as an artifact
next to the test result.

To run the test on one of several [[dongles]], set `PORTWRIGHT_DEVICE` before the script runs. Every `pw` line then
uses that dongle:

```console
$ PORTWRIGHT_DEVICE=board ./smoke.sh
```

The page on [several dongles](several_dongles.md) explains the names you can give there.

## Try it: Safe first power-on

The lab [Safe first power-on](https://github.com/vhrdtech/portwright/tree/main/labs/safe-first-power-on) powers a newly
assembled board for the first time with a current limit, the same way this script does.
