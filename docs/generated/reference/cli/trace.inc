## `portwright trace`

```help
The console and the meter on one time axis: record a trace, see the current of
each console line

Usage: portwright trace [OPTIONS] <COMMAND>

Commands:
  record  Record the console and the meter on the dongle's clock: console lines
          on stdout, the trace to `--out`
  view    Show a trace file: the current from each console line to the next, in
          the terminal or as an HTML page
  help    Print this message or the help of the given subcommand(s)

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

      --lock-wait <DURATION>
          Wait up to DURATION for a dongle another job holds (`device lock`)
          instead of failing at once

          [env: PORTWRIGHT_LOCK_WAIT=]
          [default: 0s]

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

  -q, --quiet
          Suppress non-essential stderr output

  -h, --help
          Print help (see a summary with '-h')
```

### `portwright trace record`

```help
Record the console and the meter on the dongle's clock: console lines on stdout,
the trace to `--out`

Usage: portwright trace record [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --for <DURATION>
          End after this much device time; without it, Ctrl-C ends the recording

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

  -o, --out <FILE>
          Write the trace to this file (JSON lines), for `pw trace view`

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

      --every <DURATION>
          One meter reading per interval, the mean of the samples in it, instead
          of every sample (about 1.6 kHz): smaller files for long runs

      --lock-wait <DURATION>
          Wait up to DURATION for a dongle another job holds (`device lock`)
          instead of failing at once

          [env: PORTWRIGHT_LOCK_WAIT=]
          [default: 0s]

      --port <PORT>
          Which UART the console is on

          Possible values:
          - header: Header H1 TX, H2 RX
          - plug:   The plug SBU lines (SBU1 / SBU2, TX and RX follow the cable
            orientation)

          [default: plug]

      --baud <BAUD>
          Baud rate; the plug UART takes `settings.uart_plug` when omitted, the
          header 115200

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

      --framing <FRAMING>
          Data bits, parity, stop bits, e.g. `8N1` or `7E2`; the plug UART takes
          `settings.uart_plug` when omitted

  -q, --quiet
          Suppress non-essential stderr output

      --allow-back-feed
          Plug: drive SBU while the device has no VBUS from the dongle (it has
          its own supply)

      --power-cycle [<OFF>]
          Once the console and the meter listen, cycle VBUS (off for this long,
          500 ms without a value), so the trace starts with the boot

  -h, --help
          Print help (see a summary with '-h')

Examples:
  pw trace record --power-cycle --for 10s --out boot.jsonl
  pw trace record --out run.jsonl          # until Ctrl-C
  pw trace record --every 10ms --for 1h --out night.jsonl
```

### `portwright trace view`

```help
Show a trace file: the current from each console line to the next, in the
terminal or as an HTML page

Usage: portwright trace view [OPTIONS] <FILE>

Arguments:
  <FILE>
          The trace file `pw trace record --out` wrote

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --html <FILE>
          Write a self-contained HTML page (a plot of the current with the
          console lines, and the table) instead

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

      --lock-wait <DURATION>
          Wait up to DURATION for a dongle another job holds (`device lock`)
          instead of failing at once

          [env: PORTWRIGHT_LOCK_WAIT=]
          [default: 0s]

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

  -q, --quiet
          Suppress non-essential stderr output

  -h, --help
          Print help (see a summary with '-h')

Examples:
  pw trace view boot.jsonl
  pw trace view boot.jsonl --html boot.html
```
