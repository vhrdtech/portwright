---
level: advanced
icon: lucide/chart-line
---

# Logs and current together

This page teaches you to record the console of a [[device under test]] together with its current. You then read how much
current each step of its firmware draws.

The current of a battery-powered device changes with what its firmware does. A radio transmission draws more than a
sensor reading, and a sleep draws almost nothing. Most firmware prints what it does on its console.

Portwright reads the console and the meter at the same time and stamps both with the clock of the [[dongle]]. So each
console line shows the current that flowed while the firmware did what the line says. Such a recording is a [[trace]].

The examples on this page use an example sensor node on the [[plug]]. It boots, then wakes once per second, reads a
temperature sensor, sends one radio packet, and sleeps again. It prints a console line for each of these steps.

## Recording a trace

The command `pw trace record` opens the console and the meter, writes every console line and every meter reading to
a file, and shows the console lines as they arrive. Three options shape the recording:

- `--out` names the file.
- `--power-cycle` switches VBUS off and on again once both are listening, so the [[trace]] starts with the boot.
- `--for` ends the recording after that much time on the [[dongle]]'s clock. Without it, the recording runs until you
  press Ctrl+C.

The SBU pins that carry the console need a signal level, so the first command below sets [[VIO]] to the node's 3.3 V.

```console
--8<-- "docs/generated/advanced/logs_and_current/record.txt"
```

The first column is the time of each line in seconds, counted from the start of the trace. The trace starts when the
recording begins on the dongle's clock, before the power cycle, so the start-up current before the first console line
is part of it. The last two lines on standard error say how much was recorded, and which command shows it.

The console settings are those of `pw uart open`: `--port`, `--baud`, and `--framing`, with the saved settings of the
[[plug]] UART when you give none. Like `pw uart open`, the command does not drive the SBU pins while the device has
no power from the dongle, unless you pass `--allow-back-feed`.

## One clock for both

The computer cannot time the console and the meter well enough on its own. USB delivers data in batches, and a busy
computer reads them late, so the arrival times on the computer can be off by tens of milliseconds. The [[dongle]] stamps
each meter reading, and each piece of received console text, with its own clock in microseconds. A console line gets
the time at which its first byte reached the dongle.

<figure class="vz-figure" id="fig:trace-clock" markdown="0">
--8<-- "docs/figures/trace_clock.svg"
<figcaption>Portwright stamps the console text and the meter readings with one clock before they travel to the
computer, so the delay of USB does not change their times.</figcaption>
</figure>

Both sources therefore share one time axis, whatever the computer does in the meantime. The same holds for `--for`:
the 4 s of the example are 4 s of the dongle's clock, not of the computer's.

## The current of each line

The command `pw trace view` reads a [[trace]] file and shows one row per console line. A row covers the time from its
line to the next line, called the span of the line. The row shows these values of the span:

- Its length
- The mean and the peak current in it
- The charge that flowed into the device during it

```console
--8<-- "docs/generated/advanced/logs_and_current/view.txt"
```

The trace answers questions that the totals of the meter cannot:

- The first row covers the time before the first console line. Its 180 mA are the inrush current of the boot, which
  lasts 1 ms here.
- Each sleep draws about 350 µA, and each radio transmission draws a mean of 18.8 mA for 40 ms, with peaks of 31 mA.
- The third wake-up needs a second transmission (`radio: no ack, retry 1`). The retry costs another 784 µC, so that
  wake-up spends about twice the charge of the others.

The currents in this trace come from the bench's simulated sensor node. The meter of a real [[dongle]] is not calibrated
yet and can read a few milliamperes with no current flowing, as
[Meter calibration](../nomicon/power_path.md#meter-calibration) explains. Read a sleep current below a few milliamperes
as an estimate.

A span ends at the next line, so the current of a step shows on the line printed before it. Firmware that prints a
line when it starts a step, as the sensor node does, gives the clearest picture. The last line of a trace has a short
span, or none at all, because the recording ended right after it.

## A page to share

The option `--html` writes the same view as one HTML page instead. The page shows a plot of the current over time, with
a mark at each console line, and the table below it. The page needs no network connection and no other files. Attach it
to a bug report, or keep it next to the firmware build. Point at a mark to see its line; click it to jump to its row in
the table.

```console
--8<-- "docs/generated/advanced/logs_and_current/html.txt"
```

## The trace file

A [[trace]] file has one JSON object per line (JSON Lines), so a script can read it line by line. With `--format jsonl`,
the command prints the same records on standard output while the recording runs. The first record is a header with the
[[dongle]]'s serial number, the console port and its baud rate, how the meter was read, and the dongle time the
recording began. The other records follow in the order they arrived:

| Record | Fields |
|---|---|
| `{"kind":"header", ...}` | `format`, `serial`, `console`, `baud`, `meter`, `start_s` |
| `{"kind":"meter", ...}` | `t_s` (dongle time in seconds), `vbus_v`, `current_a` |
| `{"kind":"line", ...}` | `t_s`, `text` |

Console lines and meter readings travel to the computer separately, so a line can arrive after readings that are later
than the line. The command `pw trace view` sorts them by time. With `--format json`, `pw trace view` prints the header,
the total, and the spans; a span before the first line has `null` as its `text`.

## How often the meter reads

By default the [[trace]] holds every sample the meter takes, more than 1000 readings per second, which keeps short peaks
such as the inrush current. That makes about 100 kB of trace per second. For a recording over hours, `--every` takes
one reading per interval instead:

```console
$ pw trace record --every 10ms --for 1h --out night.jsonl
```

Each of these readings is the mean of every sample the meter took in its interval. A burst shorter than the interval
still counts toward the charge, but its peak shows lower than it was. The view holds each reading until the next one,
so a span shorter than the interval gets the current of the reading before it. A firmware that cannot send samples
makes `pw trace record` take the meter's latest reading once per interval instead (every 20 ms without `--every`),
with a warning.
