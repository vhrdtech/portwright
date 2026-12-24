## `portwright gpio`

```help
Read and drive general-purpose I/O pins

Usage: portwright gpio [OPTIONS] <COMMAND>

Commands:
  status  Every pin: mode, pull, the level it drives and the level it reads
  read    Read the input level of one or more pins
  write   Drive a pin high or low
  toggle  Flip an output's level
  mode    Set a pin's mode: input, output, open-drain, or off to let go of it
  watch   Print each edge on the pins with the dongle's time, until Ctrl-C,
          `--count` or `--duration`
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

### `portwright gpio status`

```help
Every pin: mode, pull, the level it drives and the level it reads

Usage: portwright gpio status [OPTIONS]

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

Example: pw gpio status
```

### `portwright gpio read`

```help
Read the input level of one or more pins

Usage: portwright gpio read [OPTIONS] <PIN>...

Arguments:
  <PIN>...
          Pin(s): sbu1, sbu2 on the plug; h0..h3 on the header

          Possible values:
          - sbu1: Plug SBU1 (A8)
          - sbu2: Plug SBU2 (B8)
          - h0:   Header H0, also the analog input `adc read h0`
          - h1:   Header H1, the header UART's TX and I2C's SCL
          - h2:   Header H2, the header UART's RX and I2C's SDA
          - h3:   Header H3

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

Example: pw gpio read sbu1 sbu2
```

### `portwright gpio write`

```help
Drive a pin high or low

A pin that is not an output yet becomes a push-pull output at that level; an
open-drain output stays open drain. The pins drive 3.3 V: power the DUT first,
or it is fed through them. H1 / H2 stop the header UART until both are off
again.

Usage: portwright gpio write [OPTIONS] <PIN> <LEVEL>

Arguments:
  <PIN>
          Possible values:
          - sbu1: Plug SBU1 (A8)
          - sbu2: Plug SBU2 (B8)
          - h0:   Header H0, also the analog input `adc read h0`
          - h1:   Header H1, the header UART's TX and I2C's SCL
          - h2:   Header H2, the header UART's RX and I2C's SDA
          - h3:   Header H3

  <LEVEL>
          Possible values:
          - high: Logic high [aliases: 1, hi, on]
          - low:  Logic low [aliases: 0, lo, off]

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

Examples:
  pw gpio write sbu1 low
  pw gpio write h3 high
```

### `portwright gpio toggle`

```help
Flip an output's level

Usage: portwright gpio toggle [OPTIONS] <PIN>

Arguments:
  <PIN>
          Possible values:
          - sbu1: Plug SBU1 (A8)
          - sbu2: Plug SBU2 (B8)
          - h0:   Header H0, also the analog input `adc read h0`
          - h1:   Header H1, the header UART's TX and I2C's SCL
          - h2:   Header H2, the header UART's RX and I2C's SDA
          - h3:   Header H3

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

### `portwright gpio mode`

```help
Set a pin's mode: input, output, open-drain, or off to let go of it

Usage: portwright gpio mode [OPTIONS] <PIN> <MODE>

Arguments:
  <PIN>
          Possible values:
          - sbu1: Plug SBU1 (A8)
          - sbu2: Plug SBU2 (B8)
          - h0:   Header H0, also the analog input `adc read h0`
          - h1:   Header H1, the header UART's TX and I2C's SCL
          - h2:   Header H2, the header UART's RX and I2C's SDA
          - h3:   Header H3

  <MODE>
          Possible values:
          - input:      Input, read with `gpio read`
          - output:     Push-pull output: drives high and low
          - open-drain: Open-drain output: drives low, lets go for high
          - off:        Let go of the pin: analog, high impedance, free for an
            SWD session or the header UART again

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --pull <PULL>
          Internal pull resistor: up or down on an input, up on an open-drain
          output

          [possible values: none, up, down]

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
  pw gpio mode sbu1 input --pull up
  pw gpio mode h1 off
```

### `portwright gpio watch`

```help
Print each edge on the pins with the dongle's time, until Ctrl-C, `--count` or
`--duration`

The dongle catches the edges itself and stamps them in µs since it started, so a
short pulse is not missed. A pin needs a mode first (`pw gpio mode h0 input`);
an output reports its own edges. Edges that come faster than the dongle takes
them are lost, and a warning says how many at least. The watch ends with an
error when a pin is set to off or another function takes it.

With `--interval` it reads the levels at that interval instead and prints them
whenever one changed. That works for a pin of another function too, such as the
UART's, and on firmware without edge events.

Usage: portwright gpio watch [OPTIONS] <PIN>...

Arguments:
  <PIN>...
          Pin(s): sbu1, sbu2 on the plug; h0..h3 on the header

          Possible values:
          - sbu1: Plug SBU1 (A8)
          - sbu2: Plug SBU2 (B8)
          - h0:   Header H0, also the analog input `adc read h0`
          - h1:   Header H1, the header UART's TX and I2C's SCL
          - h2:   Header H2, the header UART's RX and I2C's SDA
          - h3:   Header H3

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --edge <EDGE>
          The edges to print

          Possible values:
          - rising:  Low to high
          - falling: High to low
          - both

          [default: both]

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

  -n, --count <COUNT>
          Stop after this many lines

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

      --duration <DURATION>
          Stop after this long, e.g. `500ms`, `10s` or `1m30s`

          [alias: --for]

  -i, --interval <DURATION>
          Read the levels at this interval instead of catching edges, e.g.
          `100ms`

          [env: PORTWRIGHT_GPIO_INTERVAL=]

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
  pw gpio watch h0
  pw gpio watch h0 h3 --edge falling --count 10
  pw gpio watch sbu1 --duration 5s --format jsonl
  pw gpio watch h1 h2 --interval 50ms
```
