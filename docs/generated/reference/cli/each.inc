## `portwright each`

```help
Run one command on every dongle whose label matches, in parallel: `each
'bench-*' -- led blink`

Usage: portwright each [OPTIONS] <PATTERN> -- <COMMAND>...

Arguments:
  <PATTERN>
          Label pattern: `*` is any text, `?` one character, case does not
          matter (`bench-*`)

  <COMMAND>...
          The `pw` command to run on each dongle, after `--`: `pw each 'bench-*'
          -- led blink`

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --full
          Show each dongle's whole output under its name instead of one result
          line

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

