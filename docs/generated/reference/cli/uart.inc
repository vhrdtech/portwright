## `portwright uart`

```help
Serial ports: set the header UART's baud rate and framing

Usage: portwright uart [OPTIONS] <COMMAND>

Commands:
  configure  Set the line (baud rate, framing) until the dongle resets, print
             what was set
  help       Print this message or the help of the given subcommand(s)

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

### `portwright uart configure`

```help
Set the line (baud rate, framing) until the dongle resets, print what was set

The header UART runs at 4 Bd ..= 8 Mbaud; above 4 Mbaud only 64 MHz / k is
possible: 8, 7.11, 6.4, 5.82, 5.33 Mbaud. 9 data bits, 5 and 6 are refused.

Usage: portwright uart configure [OPTIONS] <BAUD> [FRAMING]

Arguments:
  <BAUD>
          Baud rate; the dongle sets the nearest its divider can do and says
          which

  [FRAMING]
          Data bits, parity, stop bits, e.g. `8N1` or `7E2`

          [default: 8N1]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --port <PORT>
          Which UART

          Possible values:
          - header: Header J101: IO7 (pin 1) TX, IO8 (pin 2) RX
          - plug:   The plug SBU lines (not implemented in the firmware yet)

          [default: header]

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

