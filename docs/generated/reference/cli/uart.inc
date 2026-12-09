## `portwright uart`

```help
Serial ports: a terminal on the plug (SBU) or header UART, the SBU monitor,
break, line settings

Usage: portwright uart [OPTIONS] <COMMAND>

Commands:
  open       A terminal on a UART: stdin goes out on TX, what arrives on RX goes
             to stdout
  expect     Wait until a received line matches a pattern: exit 0 on a match, 1
             on a `--fail-on` line, 5 on timeout
  pty        A pseudo-terminal bridged to a UART, for tools that want a tty
             (picocom, pyserial, minicom)
  monitor    Listen on both plug SBU lines without driving either, each text
             line tagged A (SBU1) or B (SBU2)
  break      Hold TX low for a while (a break), after what was sent before it;
             the port must be open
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

### `portwright uart open`

```help
A terminal on a UART: stdin goes out on TX, what arrives on RX goes to stdout

Works in pipes: `echo help | pw uart open` sends the line, prints what came back
and exits once the line has been quiet for `--linger` (or at `--until`). From a
terminal it runs until Ctrl-C. On the plug the back-feed guard is on: nothing is
driven onto SBU while the dongle gives the device no VBUS.

Examples: `pw uart open`, `pw uart open --baud 921600`, `echo version | pw uart
open --until '> '`, `pw uart open --port header --eol crlf`.

Usage: portwright uart open [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --port <PORT>
          Which UART

          Possible values:
          - header: Header J101: IO7 (pin 1) TX, IO8 (pin 2) RX
          - plug:   The plug SBU lines (SBU1 / SBU2, TX and RX follow the cable
            orientation)

          [default: plug]

      --baud <BAUD>
          Baud rate; the plug UART takes `settings.uart_plug` when omitted, the
          header 115200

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

      --framing <FRAMING>
          Data bits, parity, stop bits, e.g. `8N1` or `7E2`; the plug UART takes
          `settings.uart_plug` when omitted

      --allow-back-feed
          Plug: drive SBU while the device has no VBUS from the dongle (it has
          its own supply)

      --lock-wait <DURATION>
          Wait up to DURATION for a dongle another job holds (`device lock`)
          instead of failing at once

          [env: PORTWRIGHT_LOCK_WAIT=]
          [default: 0s]

      --until <TEXT>
          End once the received bytes contain this text (a prompt, `OK`)

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

      --linger <DURATION>
          After stdin ends, how long the line must stay quiet before `pw` exits
          (without `--until`)

          [default: 500ms]

  -q, --quiet
          Suppress non-essential stderr output

      --eol <EOL>
          What a line end of stdin becomes on TX

          Possible values:
          - lf:   `\n`, as read
          - cr:   `\r`
          - crlf: `\r\n`

          [default: lf]

  -h, --help
          Print help (see a summary with '-h')
```

### `portwright uart expect`

```help
Wait until a received line matches a pattern: exit 0 on a match, 1 on a
`--fail-on` line, 5 on timeout

Reads the UART without sending anything, so it must run before the device boots
(a line received while no `pw` listens is lost, as on any UART): start it first,
or let `--power-cycle` cut the power once it listens. The matched line is
printed (with `--format json` or `jsonl` a record that also says how long the
wait took). The line still being received is tested too, so a prompt without a
line end matches. Control characters in a line are written as `\xNN` before
matching.

Examples: `pw uart expect 'app: idle'`, `pw uart expect --regex 'channel \d+'
--timeout 5s`, `pw uart expect 'ready' --fail-on panic --log boot.log`, `pw uart
expect 'app: idle' --power-cycle 200ms`.

Usage: portwright uart expect [OPTIONS] <PATTERN>

Arguments:
  <PATTERN>
          Text a received line must contain (a regular expression with
          `--regex`)

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --regex
          Read PATTERN and `--fail-on` as regular expressions (Rust `regex`
          syntax) instead of plain text

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

      --fail-on <PATTERN>
          Fail (exit 1) when a line contains this first; repeatable

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

      --timeout <DURATION>
          Give up after this long without a match (exit 5)

          [default: 30s]

      --lock-wait <DURATION>
          Wait up to DURATION for a dongle another job holds (`device lock`)
          instead of failing at once

          [env: PORTWRIGHT_LOCK_WAIT=]
          [default: 0s]

      --log <FILE>
          Write everything received to this file as it came

      --port <PORT>
          Which UART

          Possible values:
          - header: Header J101: IO7 (pin 1) TX, IO8 (pin 2) RX
          - plug:   The plug SBU lines (SBU1 / SBU2, TX and RX follow the cable
            orientation)

          [default: plug]

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

      --baud <BAUD>
          Baud rate; the plug UART takes `settings.uart_plug` when omitted, the
          header 115200

  -q, --quiet
          Suppress non-essential stderr output

      --framing <FRAMING>
          Data bits, parity, stop bits, e.g. `8N1` or `7E2`; the plug UART takes
          `settings.uart_plug` when omitted

      --allow-back-feed
          Plug: drive SBU while the device has no VBUS from the dongle (it has
          its own supply)

      --power-cycle [<OFF>]
          Once the UART listens, cycle VBUS (off for this long, 500 ms without a
          value), so the boot log is not missed

  -h, --help
          Print help (see a summary with '-h')
```

### `portwright uart pty`

```help
A pseudo-terminal bridged to a UART, for tools that want a tty (picocom,
pyserial, minicom)

Prints the path of the pty (`/dev/pts/N`) and runs until Ctrl-C or `--for`: what
a program writes there goes out on TX, what arrives on RX can be read there. The
pty is raw; the line is set here with `--baud` and `--framing`, not by the
program. With `--format jsonl` the first record names the pty. Unix only.

Examples: `pw uart pty --link /tmp/dut`, then `picocom /tmp/dut`; `pw uart pty
--port header --baud 921600`.

Usage: portwright uart pty [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --port <PORT>
          Which UART

          Possible values:
          - header: Header J101: IO7 (pin 1) TX, IO8 (pin 2) RX
          - plug:   The plug SBU lines (SBU1 / SBU2, TX and RX follow the cable
            orientation)

          [default: plug]

      --baud <BAUD>
          Baud rate; the plug UART takes `settings.uart_plug` when omitted, the
          header 115200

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

      --framing <FRAMING>
          Data bits, parity, stop bits, e.g. `8N1` or `7E2`; the plug UART takes
          `settings.uart_plug` when omitted

      --allow-back-feed
          Plug: drive SBU while the device has no VBUS from the dongle (it has
          its own supply)

      --lock-wait <DURATION>
          Wait up to DURATION for a dongle another job holds (`device lock`)
          instead of failing at once

          [env: PORTWRIGHT_LOCK_WAIT=]
          [default: 0s]

      --link <PATH>
          Also make the pty reachable at this path (a symbolic link, removed at
          the end)

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

      --for <DURATION>
          End after this long

  -q, --quiet
          Suppress non-essential stderr output

  -h, --help
          Print help (see a summary with '-h')
```

### `portwright uart monitor`

```help
Listen on both plug SBU lines without driving either, each text line tagged A
(SBU1) or B (SBU2)

For a device whose TX and RX lines are not known yet, or to watch both sides of
a link. Ends at Ctrl-C, `--for` or `--until`. `--format jsonl` prints one record
per line with the dongle's time.

Examples: `pw uart monitor`, `pw uart monitor --baud 9600 --until 'login:'`.

Usage: portwright uart monitor [OPTIONS]

Options:
      --baud <BAUD>
          Baud rate; the plug UART takes `settings.uart_plug` when omitted, the
          header 115200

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

      --framing <FRAMING>
          Data bits, parity, stop bits, e.g. `8N1` or `7E2`; the plug UART takes
          `settings.uart_plug` when omitted

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

      --until <TEXT>
          End after the first text line that contains this

      --for <DURATION>
          End after this long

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

### `portwright uart break`

```help
Hold TX low for a while (a break), after what was sent before it; the port must
be open

Examples: `pw uart break`, `pw uart break --for 1s`.

Usage: portwright uart break [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --port <PORT>
          Which UART

          Possible values:
          - header: Header J101: IO7 (pin 1) TX, IO8 (pin 2) RX
          - plug:   The plug SBU lines (SBU1 / SBU2, TX and RX follow the cable
            orientation)

          [default: plug]

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

      --for <DURATION>
          How long TX is held low, up to 5 s

          [default: 250ms]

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
          - plug:   The plug SBU lines (SBU1 / SBU2, TX and RX follow the cable
            orientation)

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

