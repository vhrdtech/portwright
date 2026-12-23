## `portwright settings`

```help
Device settings kept in flash: plug VBUS at boot, button action, meter
window/deadband, plug UART defaults

Usage: portwright settings [OPTIONS] <COMMAND>

Commands:
  show   Show every setting
  set    Change one setting; prints the value actually stored
  reset  Every setting and the label back to defaults; factory data stays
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

### `portwright settings show`

```help
Show every setting

Usage: portwright settings show [OPTIONS]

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

### `portwright settings set`

```help
Change one setting; prints the value actually stored

Usage: portwright settings set [OPTIONS] <KEY> [VALUE]

Arguments:
  <KEY>
          Setting to change

          Possible values:
          - plug_vbus_at_boot:        `plug.vbus_mode` at boot: `off`, `on
            [--max-voltage V]`, `auto --trip A [--trip-delay DURATION]
            [--max-voltage V]`
          - button_action:            What a press of the button does, from now
            on and after a start: `off`, `toggle-vbus`, `cycle-vbus` (0.5 s off)
            or `toggle-data`
          - meter_window:             Boot value of `meter.window`: a duration,
            0.8 ms..=14.3 ms (one ADC buffer), e.g. `10ms`
          - meter_deadband:           Boot value of `meter.deadband`:
            `VOLT,AMPERE` (e.g. `20mV,10mA`), or `--voltage`/`--current`
          - uart_plug:                Default config of `uart[0]`: `"BAUD
            BITSPARITYSTOP"` (quoted), e.g. `"115200 8N1"`, and/or
            `--back-feed-guard on|off`
          - plug_vbus_cut_current:    Current to the device at which the
            hardware cuts plug VBUS in any mode: 3.6 A..=6 A, e.g. `5A`
          - vio_at_boot:              VIO at every start, the level of the SBU
            lines and H1..H3: `off`, or 1.2 V..=3.3 V, e.g. `1.8V`
          - plug_vbus_reverse_margin: How far the device may have plug VBUS
            above the computer's before it is cut: 0.8 V..=5 V, e.g. `1V`

  [VALUE]
          New value; see the key's help for its shape. Quote it if it has a
          space (`uart_plug`)

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --max-voltage <VOLT>
          `plug_vbus_at_boot on|auto`: the voltage limit of the switch at boot
          (default 5.5 V)

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

      --trip <AMPERE>
          `plug_vbus_at_boot auto`: cut above this current

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

      --trip-delay <DURATION>
          `plug_vbus_at_boot auto`: leave the current unjudged this long after
          each switch-on, up to 1s

      --lock-wait <DURATION>
          Wait up to DURATION for a dongle another job holds (`device lock`)
          instead of failing at once

          [env: PORTWRIGHT_LOCK_WAIT=]
          [default: 0s]

      --voltage <VOLT>
          `meter_deadband`: the voltage part, instead of VALUE (needs
          `--current` too)

      --current <AMPERE>
          `meter_deadband`: the current part, instead of VALUE (needs
          `--voltage` too)

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

      --back-feed-guard <ON|OFF>
          `uart_plug`: the back-feed guard, `on` (nothing on SBU is driven while
          the device has no power) or `off`

          Possible values:
          - on:  Drive SBU only while the device has power (the default)
          - off: Drive SBU at once, also toward an unpowered device

  -q, --quiet
          Suppress non-essential stderr output

  -h, --help
          Print help (see a summary with '-h')
```

### `portwright settings reset`

```help
Every setting and the label back to defaults; factory data stays

Usage: portwright settings reset [OPTIONS]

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
