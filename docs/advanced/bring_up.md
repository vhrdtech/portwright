---
level: advanced
icon: lucide/clipboard-check
---

# Checking a new board

A new Portwright board needs a check of every function before anyone relies on it. Some of those tests need a meter, a
load, or a test fixture. The rest need only a USB cable, and the program `pw-bringup` runs them. You start it with one
command, also over a secure shell (SSH) connection, and it writes one result file that you send to the developers.

This page is for the person who runs the program. It shows how to connect the board, how to run the checks, and what to
send. It needs a board of revision B with its firmware, and a computer with 64-bit Linux on an x86 processor.

## The three setups

What is on the board's [[plug]] decides which checks are possible. You name the setup with `--setup`:

| Setup | What you connect | What it adds |
|---|---|---|
| `alone` | The board's [[receptacle]] to the computer, nothing on the plug | Voltages, relay, header power, and the SBU lines |
| `chain` | The same, and the plug of the first board into the receptacle of a second one | Power and USB data through the first board to the second |
| `device` | The same, and a phone or tablet on the plug | Current into a real device, and cutting its USB data |

Run `alone` first, because it finds the faults that make the other setups pointless. In `device`, the program gives the
phone 5 V on VBUS and nothing else. The voltage of the level shifters (VIO), the pull-up resistors, and the SBU
drivers stay off. The setting `vio_at_boot` would turn VIO on at a restart. While it is not `off`, the program leaves
out the checks `restart` and `firmware-update` in this setup and reports them as not run.

## Copying the program

The program is one file without dependencies. Build it once in the Portwright repository, and copy it to the computer
with the board. Replace `bench` with the name of that computer:

```console
$ just bringup-build
$ scp target/x86_64-unknown-linux-musl/deploy/pw-bringup bench:
```

Linux lets only the administrator open a new USB device. A [[udev rule]] gives a group of users access. An SSH user
does not sit at the computer's own screen, so use the rule for a group, and make the user a member of it. The page
about [the runner's user](ci_runner.md#access-for-the-runners-user) shows the commands.

## Seeing what a run does

The command `list` prints every check before you run anything:

```console
--8<-- "docs/generated/advanced/bring_up/list.txt"
```

The first line of a check has its name, the feature or test it belongs to in brackets, its duration, and its setups. The
line `switches` names what the check turns on or changes. The checks run in the order of the list: first those that
only read, then the microcontroller's own functions, then those that switch power, and last those that restart or
update a board.

A few checks can leave a board that answers again only after someone unplugs it. The program leaves them out unless you
add `--hands-on`. Use this option only when a person can reach the board. In a chain, these checks work on the second
board. The first board can switch the second one's power off and on, so no person is needed.

## Running the checks

Start the run with the setup and a name for the result file:

```console
--8<-- "docs/generated/advanced/bring_up/run.txt"
```

The output above comes from a simulated board. While the run goes on, each check prints one line. At the end, the
summary shows every value, with its limit in parentheses where there is one. Each check has one of these results:

| Result | Meaning |
|---|---|
| `pass` | Every value with a limit is within it. |
| `FAIL` | A value is out of its limit, and the line of that value says `FAIL`. |
| `measured` | The check has values but no limit, so the developers judge them. |
| `error` | The board or the computer answered with an error, which the next line shows. |
| `not run` | The check was left out, and the next line says why. |

The [[exit code]] is 0 when no check failed, and 1 when one did. With several boards on the computer, add
`--device` with the serial number of the one to check. The update check needs a firmware file: give it with `--image`,
together with `--hands-on` in the setups `alone` and `device`.

## Checking for heat

The program reads the temperature inside the microcontroller before and after each step that switches power. At about
70 °C, or 25 °C above the start, it runs no further power steps. A supply voltage out of range and a power switch that
does not follow its command stop them too.

This temperature is approximate, and it belongs to the microcontroller only. A power switch, the relay, or a connector
can overheat without any change in it. If someone is at the board, ask them to check the parts that the program names
after such a step. The program does not wait for an answer. When a part is hot, unplug the board.

## Stopping and going on

Press Ctrl+C to stop a run. The program then puts the board back as it was: it switches off the power it switched on
and restores the settings it changed. It does the same when a check fails, and when the SSH connection ends. An update
that has started is finished first.

The program writes the result file after every check, so a lost connection costs you at most one check. Run the same
command again to go on: the program reads the file, keeps the finished checks, and runs the rest. It refuses a file
that is already finished or that belongs to another board. Give another file name for a new run.

If the program says that a board no longer answers, someone has to unplug it and plug it in again. Then run the same
command once more.

## Sending the result

A run leaves two files next to each other: `board1.json` with every value, and `board1.txt` with the summary. Copy
both to your own computer and send them to the developers:

```console
$ scp bench:board1.json bench:board1.txt .
```

The files hold the board's serial number, its firmware version, and the measured values. They do not contain the
computer's name, a user name, a folder, or the label you gave the board.
