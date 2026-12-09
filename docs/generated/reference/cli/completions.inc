## `portwright completions`

```help
Shell completions with live values (device serials, ELF files): print the script
or `--install` it

Usage: portwright completions [OPTIONS] [SHELL]

Arguments:
  [SHELL]
          Shell to generate completions for (with `--install`: just this one,
          default bash, zsh and fish)

          [possible values: bash, elvish, fish, powershell, zsh]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --install
          Write the scripts for `portwright` and `pw` into the shell's per-user
          completion directory instead of printing

      --bin <NAME>
          Command name the script completes

          [default: portwright]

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

