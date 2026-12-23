## `portwright can`

```help
CAN and CAN FD on the plug (SBU) or the header: open a port, print and send
frames in candump format

Usage: portwright can [OPTIONS] <COMMAND>

Commands:
  open     Set a CAN port up and leave it running, print the bit rates and
           sample points it really uses
  dump     Print received frames as `candump -L` does, until Ctrl-C, `--count`
           or `--for`
  send     Send frames and wait until another node acknowledged them
  status   The mode, bit rates, error state and error counters of the ports
  recover  Go back on the bus after bus-off now, without waiting for
           `--recovery`
  close    Take the ports off the bus and give their pins back
  help     Print this message or the help of the given subcommand(s)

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

### `portwright can open`

```help
Set a CAN port up and leave it running, print the bit rates and sample points it
really uses

The port keeps receiving and acknowledging after `pw` exits, until `pw can
close` or a reset of the dongle. The lines carry logic levels: a real bus (CANH,
CANL) needs a transceiver. The plug needs a target with power and VIO on, the
header VIO of at least 3 V. Bit rates whose timing leaves too little room for
the clocks of two nodes are refused.

Usage: portwright can open [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --port <PORT>
          Which port

          Possible values:
          - plug:   The plug SBU lines: SBU1 receives, SBU2 sends, whatever the
            cable orientation
          - header: Header H0 (sends, 3.3 V) and H3 (receives)

          [default: plug]

      --bitrate <RATE>
          Bit rate; with CAN FD the one of the arbitration phase

          [default: 500k]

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

      --fd <RATE>
          CAN FD with this data bit rate: up to 8M on the plug, 3M on the
          header; without it classic CAN only

      --lock-wait <DURATION>
          Wait up to DURATION for a dongle another job holds (`device lock`)
          instead of failing at once

          [env: PORTWRIGHT_LOCK_WAIT=]
          [default: 0s]

      --sample-point <PERCENT>
          Where a bit is sampled, in percent of it

          [default: 80]

      --data-sample-point <PERCENT>
          Where a bit of the data phase is sampled, in percent of it

          [default: 80]

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

      --mode <MODE>
          What the port may do

          Possible values:
          - normal:            Receive, acknowledge and send
          - listen-only:       Receive only: nothing is driven, not even the
            acknowledge
          - internal-loopback: Sent frames come back inside the dongle; the pins
            are not used
          - external-loopback: Sent frames go out on the bus and come back,
            acknowledged or not

          [default: normal]

  -q, --quiet
          Suppress non-essential stderr output

      --filter <FILTER>
          Receive only these IDs, in hex: `123`, `120:7F0` (ID and mask) or
          `100-1FF`; repeatable; none: every frame

      --one-shot
          Send each frame once, without a second try when it fails

      --recovery <DURATION>
          After bus-off, go back on the bus after this long, or `manual`: stay
          off until `pw can recover`

          [default: 100ms]

  -h, --help
          Print help (see a summary with '-h')

Examples:
  pw can open --bitrate 500k
  pw can open --port header --bitrate 1M --fd 2M
  pw can open --mode listen-only --filter 120:7F0 --filter 200-2FF
```

### `portwright can dump`

```help
Print received frames as `candump -L` does, until Ctrl-C, `--count` or `--for`

The time is the dongle's, in seconds since it started. `can0` is the plug,
`can1` the header. Frames the dongle could not keep are counted on stderr, and
in `jsonl` as a record of their own.

Usage: portwright can dump [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --port <PORT>
          Which port; needed only when both are open

          Possible values:
          - plug:   The plug SBU lines: SBU1 receives, SBU2 sends, whatever the
            cable orientation
          - header: Header H0 (sends, 3.3 V) and H3 (receives)

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

  -n, --count <FRAMES>
          End after this many frames

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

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

Examples:
  pw can dump
  pw can dump --count 10 --format jsonl
  pw can dump --for 5s > bus.log
```

### `portwright can send`

```help
Send frames and wait until another node acknowledged them

Usage: portwright can send [OPTIONS] <FRAME>...

Arguments:
  <FRAME>...
          Frames as `cansend` takes them: `123#DEADBEEF`, `1F334455#11`
          (extended ID), `123#R` (remote), `123##1DEADBEEF` (CAN FD, flag 1:
          data bit rate)

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --port <PORT>
          Which port; needed only when both are open

          Possible values:
          - plug:   The plug SBU lines: SBU1 receives, SBU2 sends, whatever the
            cable orientation
          - header: Header H0 (sends, 3.3 V) and H3 (receives)

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

      --repeat <TIMES>
          Send the frames this many times

          [default: 1]

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

      --interval <DURATION>
          Pause between two frames

          [default: 0s]

      --lock-wait <DURATION>
          Wait up to DURATION for a dongle another job holds (`device lock`)
          instead of failing at once

          [env: PORTWRIGHT_LOCK_WAIT=]
          [default: 0s]

      --timeout <DURATION>
          Give up when no frame got through for this long (exit 5); the frames
          still waiting are dropped

          [default: 1s]

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

  -q, --quiet
          Suppress non-essential stderr output

  -h, --help
          Print help (see a summary with '-h')

Examples:
  pw can send 321#0102030405060708
  pw can send 123##1DEADBEEF
  pw can send 100#00 101#01 --repeat 50 --interval 10ms
```

### `portwright can status`

```help
The mode, bit rates, error state and error counters of the ports

Usage: portwright can status [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --port <PORT>
          Which port; both when omitted

          Possible values:
          - plug:   The plug SBU lines: SBU1 receives, SBU2 sends, whatever the
            cable orientation
          - header: Header H0 (sends, 3.3 V) and H3 (receives)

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
  pw can status
  pw can status --port header --format json
```

### `portwright can recover`

```help
Go back on the bus after bus-off now, without waiting for `--recovery`

Usage: portwright can recover [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --port <PORT>
          Which port; needed only when both are open

          Possible values:
          - plug:   The plug SBU lines: SBU1 receives, SBU2 sends, whatever the
            cable orientation
          - header: Header H0 (sends, 3.3 V) and H3 (receives)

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
  pw can recover
```

### `portwright can close`

```help
Take the ports off the bus and give their pins back

Usage: portwright can close [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --port <PORT>
          Which port; both when omitted

          Possible values:
          - plug:   The plug SBU lines: SBU1 receives, SBU2 sends, whatever the
            cable orientation
          - header: Header H0 (sends, 3.3 V) and H3 (receives)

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
  pw can close
  pw can close --port plug
```
