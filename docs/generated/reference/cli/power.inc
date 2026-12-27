## `portwright power`

```help
Plug VBUS, the power meter and the header's switched VBUS and relay

Usage: portwright power [OPTIONS] <COMMAND>

Commands:
  status     Plug VBUS, header VBUS_SW and the meter in one table
  on         Turn plug VBUS on (`ForceOn`, or `Auto` with `--trip`)
  off        Turn plug VBUS off
  off-in     Turn the plug off by itself after a time, or set that time anew;
             nothing is switched now
  cycle      Off for a while, then back to the mode it was in
  pulse      A short VBUS dropout, 10us to 1s, both edges from the dongle's
             timer
  meter      One meter reading: VBUS_IN, current to the DUT, power
  watch      Stream meter readings until interrupted (Ctrl-C) or `--count`
             readings
  plot       Live charts of current and power in the terminal, each axis in the
             unit that suits it (µA, mA, A)
  measure    Meter exactly the span of a command, or of a fixed time: time,
             energy, charge, peak and mean
  totals     Charge and energy totals since boot or the last reset
  calibrate  Calibrate the meter against a reference meter: measure points,
             check the constants, store them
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

### `portwright power status`

```help
Plug VBUS, header VBUS_SW and the meter in one table

Usage: portwright power status [OPTIONS]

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

### `portwright power on`

```help
Turn plug VBUS on (`ForceOn`, or `Auto` with `--trip`)

Answers once the firmware has judged the load, about 100 ms after the switch-on
or the trip delay: a trip shows its reason and peak, and the exit code is 1.

Usage: portwright power on [OPTIONS]

Options:
      --allow-voltage <VOLT>
          Raise the voltage limit above the 5.5 V default (e.g. for a PD
          charger): `20` or `20V`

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

      --trip <AMPERE>
          Switch to Auto mode and cut above this current: `2` or `2A`

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

      --trip-delay <DURATION>
          With `--trip`, leave the current unjudged this long after the
          switch-on, for the device's input capacitors: up to 1s

          Every switch-on counts, also the one after `pw power cycle`.
          Over-voltage, reverse current and the cut at 5 A act at once. The
          firmware checks about every 15 ms, so a shorter delay lasts until the
          next check.

      --for <DURATION>
          Turn plug VBUS off by itself after this time, 1s to 24h: `90s`, `10m`,
          `8h`

          The dongle counts, so the power also goes off when the script or the
          computer is gone by then. Without it plug VBUS stays on, and a time
          set earlier ends.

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
  pw power on
  pw power on --trip 0.3 --trip-delay 50ms
  pw power on --allow-voltage 20 --trip 2
  pw power on --for 10m
```

### `portwright power off`

```help
Turn plug VBUS off

Usage: portwright power off [OPTIONS]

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

### `portwright power off-in`

```help
Turn the plug off by itself after a time, or set that time anew; nothing is
switched now

The dongle counts. At the end it stops the PD source, if it runs, and turns plug
VBUS off. Unlike `pw power on --for`, this leaves the mode and its limits as
they are, does not end a running cycle, and also works with the PD source. `pw
power off` ends the time too.

Usage: portwright power off-in [OPTIONS] <DURATION|never>

Arguments:
  <DURATION|never>
          From now on, 1s to 24h, or `never` to end the time and leave the plug
          as it is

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
  pw power off-in 10m
  pw power off-in never
```

### `portwright power cycle`

```help
Off for a while, then back to the mode it was in

Answers once the firmware has judged the load, as `pw power on` does.

Usage: portwright power cycle [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --off <DURATION>
          How long to stay off

          [default: 500ms]

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

      --release-sbu
          Take the plug SBU lines to Hi-Z first, so nothing on them back-powers
          the DUT

      --after <DURATION>
          Switch off this long after the call, 0s to 60s, timed by the dongle
          (firmware with wire w2.2)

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

### `portwright power pulse`

```help
A short VBUS dropout, 10us to 1s, both edges from the dongle's timer

Prints how long the switch's enable was low and how late the off edge came, as
the dongle's timer counted them. The DUT sees a longer dropout: the switch turns
VBUS back on over about 2 ms.

Usage: portwright power pulse [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --off <DURATION>
          How long the switch's enable stays low

          [default: 1ms]

      --after <DURATION>
          Switch off this long after the call, 0s to 60s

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
  pw power pulse --off 100us
  pw power pulse --off 5ms --after 2s --format json
```

### `portwright power meter`

```help
One meter reading: VBUS_IN, current to the DUT, power

Usage: portwright power meter [OPTIONS]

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

### `portwright power watch`

```help
Stream meter readings until interrupted (Ctrl-C) or `--count` readings

Each line is stamped with the device's time since the first reading.

Usage: portwright power watch [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

  -i, --interval <DURATION>
          Delay between two samples, the on-change debounce with `--on-change`,
          or how old a batch of samples may get with `--samples`

          [env: PORTWRIGHT_POWER_INTERVAL=]
          [default: 200ms]

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

      --on-change
          Send only when the reading moves beyond the meter's deadband, instead
          of every interval

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

      --samples
          Every ADC sequence (~1.4 kHz, not averaged over the meter window),
          each with its device time

      --lock-wait <DURATION>
          Wait up to DURATION for a dongle another job holds (`device lock`)
          instead of failing at once

          [env: PORTWRIGHT_LOCK_WAIT=]
          [default: 0s]

  -n, --count <N>
          Stop after this many readings (CLI-58)

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

  -q, --quiet
          Suppress non-essential stderr output

  -h, --help
          Print help (see a summary with '-h')

Examples:
  pw power watch
  pw power watch --interval 1s --count 5
  pw power watch --on-change --format jsonl
```

### `portwright power plot`

```help
Live charts of current and power in the terminal, each axis in the unit that
suits it (µA, mA, A)

VBUS shows as a number on the top line; v adds its chart. Keys: s and S step the
reading rate from 1s down to the meter window, then every sample (firmware with
meter-samples), scaling the time window with it; space pauses, + and - zoom the
time window, q quits.

Usage: portwright power plot [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

  -i, --interval <DURATION>
          Delay between two readings, the on-change debounce with `--on-change`,
          or how old a batch of samples may get with `--samples`

          [env: PORTWRIGHT_POWER_INTERVAL=]
          [default: 100ms]

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

  -w, --window <DURATION>
          How much time the charts show, 100ms to 1h (+ and - zoom it, s and S
          scale it with the rate)

          [default: 30s]

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

      --on-change
          Plot only when the reading moves beyond the meter's deadband

      --lock-wait <DURATION>
          Wait up to DURATION for a dongle another job holds (`device lock`)
          instead of failing at once

          [env: PORTWRIGHT_LOCK_WAIT=]
          [default: 0s]

      --samples
          Every ADC sequence (~1.4 kHz, not averaged over the meter window), at
          its device time

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

  -q, --quiet
          Suppress non-essential stderr output

  -h, --help
          Print help (see a summary with '-h')

Examples:
  pw power plot
  pw power plot --window 5m --interval 1s
  pw power plot --samples --window 2s
```

### `portwright power measure`

```help
Meter exactly the span of a command, or of a fixed time: time, energy, charge,
peak and mean

Zeroes the meter's totals, runs the command (its output goes to stderr, so
stdout carries only the result), and reads them again. The command's exit code
is the exit code of `pw`; with `--repeat` the first non-zero one.

Usage: portwright power measure [OPTIONS] [-- <COMMAND>...]

Arguments:
  [COMMAND]...
          The command to run, after `--`

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --for <DURATION>
          Measure this long instead of a command (a multiple of 100ms of the
          meter's clock, at least this)

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

      --repeat <N>
          Run and measure N times, with a mean of the runs

          [default: 1]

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

### `portwright power totals`

```help
Charge and energy totals since boot or the last reset

Usage: portwright power totals [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --reset
          Zero the totals first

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

### `portwright power calibrate`

```help
Calibrate the meter against a reference meter: measure points, check the
constants, store them

Put a reference meter at the receptacle, at the plug and in the load's path, add
a `point` per load and voltage, look at `show`, then `write`.

Usage: portwright power calibrate [OPTIONS] <COMMAND>

Commands:
  point  Measure one point now and add it to FILE, with what the reference meter
         reads
  show   The constants FILE gives and the error left at each point; needs no
         dongle
  write  Store the constants of FILE in the board they are from
  help   Print this message or the help of the given subcommand(s)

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

#### `portwright power calibrate point`

```help
Measure one point now and add it to FILE, with what the reference meter reads

Takes about a second; keep the load steady. Needed: no load at 5 V, and a load
of at least 0.5 A there. Better, with a computer or supply that gives 20 V: both
at 20 V as well. Only points at both voltages calibrate VBUS above 5 V. To drop
a point, delete its line in FILE.

Usage: portwright power calibrate point [OPTIONS] --vbus-in <VOLT> --plug <VOLT> --current <AMPERE> <FILE>

Arguments:
  <FILE>
          The board's points; created when missing

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --vbus-in <VOLT>
          VBUS at the receptacle by the reference meter: `5.021`, `5.021V` or
          `5021mV`

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

      --plug <VOLT>
          VBUS at the plug by the reference meter

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

      --current <AMPERE>
          Current to the load by the reference meter: `2.004`, `2.004A` or
          `2004mA`; 0 without a load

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
  pw power calibrate point b1.jsonl --vbus-in 5.021 --plug 5.020 --current 0
  pw power calibrate point b1.jsonl --vbus-in 4.973 --plug 4.891 --current
  2.004A
```

#### `portwright power calibrate show`

```help
The constants FILE gives and the error left at each point; needs no dongle

Usage: portwright power calibrate show [OPTIONS] <FILE>

Arguments:
  <FILE>
          The board's points, written by `point`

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

#### `portwright power calibrate write`

```help
Store the constants of FILE in the board they are from

They stay over a firmware update and a settings reset. The meter and the guards
use them at once.

Usage: portwright power calibrate write [OPTIONS] <FILE>

Arguments:
  <FILE>
          The board's points, written by `point`

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --replace
          Write over the calibration the board already has, also one it can't
          read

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
  pw power calibrate write b1.jsonl
  pw power calibrate write b1.jsonl --replace
```
