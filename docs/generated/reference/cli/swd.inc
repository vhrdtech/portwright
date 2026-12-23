## `portwright swd`

```help
SWD for a debugger, on the plug SBU lines or header J701: port, orientation,
link check, release

Usage: portwright swd [OPTIONS] <COMMAND>

Commands:
  port         Show or set where SWD is: the plug's SBU lines or header J701,
               and the session there
  orientation  Show or set the cable orientation used for SWD-over-SBU, and the
               one a connected session uses
  release      Release the SWD-host pins to Hi-Z, whatever the debugger does
  memtest      Check the SWD link end to end: crafted patterns written to the
               target's RAM and read back
  help         Print this message or the help of the given subcommand(s)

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

### `portwright swd port`

```help
Show or set where SWD is: the plug's SBU lines or header J701, and the session
there

The dongle keeps the setting; `plug` is the default. The next connect of a
debugger uses it; while a session runs a change is refused. On the header H1 is
SWCLK and H2 is SWDIO, both at VIO. H3 is the target's reset, taken only when
the debugger uses it. The plug's SBU lines stay free, for a console next to the
debugger.

Examples: `pw swd port`, `pw swd port header`, `pw swd port --format json`.

Usage: portwright swd port [OPTIONS] [PORT]

Arguments:
  [PORT]
          New port; omit to show the current one

          Possible values:
          - plug:   The plug's SBU lines, SBU1 / SBU2
          - header: Header J701: H1 = SWCLK, H2 = SWDIO, H3 = the target's reset
            (optional), at VIO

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

### `portwright swd orientation`

```help
Show or set the cable orientation used for SWD-over-SBU, and the one a connected
session uses

For SWD on the plug; the header's lines do not turn. Takes effect on the next
CMSIS-DAP `DAP_Connect`; does not affect an already connected probe-rs session.
With `auto` the firmware detects it at each connect from the SBU levels of a
target like B129A; `in use` shows the result while a session is connected.

Examples: `pw swd orientation`, `pw swd orientation auto`, `pw swd orientation
--format json`.

Usage: portwright swd orientation [OPTIONS] [ORIENTATION]

Arguments:
  [ORIENTATION]
          New orientation; omit to show the current one

          Possible values:
          - auto:    Detected at each SWD connect from the SBU levels, normal
            where nothing is detected
          - normal:  SBU1 = SWCLK, SBU2 = SWDIO
          - swapped: SBU1 = SWDIO, SBU2 = SWCLK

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

### `portwright swd release`

```help
Release the SWD-host pins to Hi-Z, whatever the debugger does

On the plug everything on the SBU lines ends, on the header only an SWD session
(see `pw swd port`). For a test harness to call right before cutting the DUT's
power, so nothing on the lines can back-power it.

Usage: portwright swd release [OPTIONS]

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

### `portwright swd memtest`

```help
Check the SWD link end to end: crafted patterns written to the target's RAM and
read back

Halts the target, saves the RAM region, runs memtest-style patterns (data bus,
address bus, solid, checkerboard, address-in-address, moving inversions, byte
lanes, seeded random) at each SWD speed, then restores the region and lets the
target run on. Any mismatch is a link error: the address and the bits that
flipped are printed. Exit code 1 on any mismatch.

Usage: portwright swd memtest [OPTIONS] --chip <CHIP>

Options:
      --chip <CHIP>
          probe-rs target name of the chip behind the probe, e.g. STM32G0B1CETx

          [env: PORTWRIGHT_SWD_CHIP=]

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

      --probe <PROBE>
          Debug probe as VID:PID[:SERIAL]; any CMSIS-DAP probe works, Portwright
          by default

          [env: PORTWRIGHT_SWD_PROBE=]
          [default: c0de:cafe]

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

      --speed <SPEED>
          SWD speeds to test in kHz, comma separated; the probe may round them

          [default: 1000]

      --base <BASE>
          Start of the RAM region (0x... or decimal); default: the chip's
          largest RAM region

      --lock-wait <DURATION>
          Wait up to DURATION for a dongle another job holds (`device lock`)
          instead of failing at once

          [env: PORTWRIGHT_LOCK_WAIT=]
          [default: 0s]

      --size <SIZE>
          Size of the region in bytes (0x..., decimal, or with K/M); default: up
          to the end of that RAM region

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

      --pattern <PATTERN>
          Patterns to run, comma separated; default: all

          [possible values: data-bus, address-bus, solid, checkerboard,
          address-in-address, moving-inversions, byte-lanes, random]

  -q, --quiet
          Suppress non-essential stderr output

      --seed <SEED>
          Seed of the random pattern; default: from the clock (printed, so a
          failure can be replayed)

      --passes <PASSES>
          Repeat the whole run this many times

          [default: 1]

      --no-restore
          Leave the target halted with test data in RAM instead of restoring the
          region and resuming

  -h, --help
          Print help (see a summary with '-h')
```
