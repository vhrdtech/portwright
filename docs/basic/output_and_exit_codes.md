---
level: basic
icon: lucide/file-output
---

# Output formats and exit codes

A script needs two things from every `pw` command: data it can read without guessing, and a clear answer to "did
it work?". The `--format` option gives the first, and the [[exit code]] gives the second. This page shows both, so
that the [shell script](shell_script.md) on the next page can build on them.

The command-line tool `pw` is not the only way to reach the [[dongle]]. A Python program can use the package
`portwright`, which you install as a wheel, a ready-built Python package file. The page
[Python in full](../advanced/python_in_full.md) covers it. A Rust program can use the crate `portwright_core`, which
[the Rust library](../advanced/rust_library.md) covers. Both return typed values and report typed errors, so a
program that uses them needs neither JSON nor exit codes.

## Text for you, JSON for programs

Every command prints text by default: aligned columns with units, made for reading. The same command with
`--format json` prints one JSON value with the same data. JSON (JavaScript Object Notation) is a text format that
every scripting language can parse:

```console
--8<-- "docs/generated/basic/output_and_exit_codes/json.txt"
```

Each field name ends in its unit. The field `vbus_in_v` holds a voltage in V, and `current_ma` a current in mA.
The numbers carry their full precision, while the text format rounds them for reading. The short form of the option is
`-f`, as in `pw power meter -f json`.

A list is one JSON array. The `--format jsonl` option prints the same items one per line instead. This format is
called JSON Lines: every line is a complete JSON value, so a tool can read the output line by line:

```console
--8<-- "docs/generated/basic/output_and_exit_codes/list.txt"
```

## Streams print JSON Lines

A command that runs until you stop it, such as `pw power watch`, prints a stream of readings. Its output never
forms one complete JSON value, so the command takes `--format text` or `--format jsonl` and refuses `json`:

```console
--8<-- "docs/generated/basic/output_and_exit_codes/jsonl.txt"
```

Each line of the stream has `t_s`, the time in seconds since the first reading. A file of these lines is easy to
append to and to read back later. For example, `pw power watch -f jsonl >> phone.jsonl` keeps adding readings to a
file until you press Ctrl+C.

## Data on standard output, messages on standard error

Every program has two output channels. Standard output carries the data, and standard error carries messages for the
person at the terminal. The `pw` tool keeps them apart in every format, as [[fig:output-channels]] shows.

<figure class="vz-figure" id="fig:output-channels" markdown="0">
--8<-- "docs/figures/output_channels.svg"
<figcaption>Data goes to standard output, messages to standard error, and the result of the run to the exit
code.</figcaption>
</figure>


- Standard output gets only the result: the reading, the list, or the table.
- Standard error gets errors, warnings, notes, and the progress bar of a long command.

A redirect such as `> readings.jsonl` or a pipe such as `| jq` therefore gets clean data, and you still see the
messages in your terminal. The `-q` option silences the messages that are not errors, and `-v` adds detail to them.
Two kinds of message appear even with `-q`: a warning that data was lost, and a note that belongs to an error or to a
step that must not be interrupted.

With `--format json` or `jsonl`, each message on standard error is a JSON object on a line of its own. Its key says what
it is: `note`, `next` for the command to run next, `warning`, or `error`. A failed command can write several objects,
for example a note and then the error, so a script picks the line that has the key `error`.

Two things on standard error are not JSON. A mistake in the command line itself, such as an unknown option, is reported
as text with exit code 2. The command that `power measure` runs after `--` writes its own output there, unchanged.

The text format uses colour only when it prints to a terminal. Output into a file or a pipe has no colour codes,
and JSON never has them. The `--color always` option forces colour, and `--color never` turns it off.

## Exit codes say what went wrong

When `pw` ends, it leaves an [[exit code]] for the shell, which stores it in `$?`. Zero means success. Every other
code names a category of failure, so a script can react to each one differently:

--8<-- "docs/generated/reference/exit_codes/table.inc"

In text format, the error message goes to standard error. With `--format json`, the error is a JSON object on
standard error instead, with the code, its name in `exit`, and the message. An error from the [[dongle]] also carries a
`kind`, here `invalid_argument`:

```console
--8<-- "docs/generated/basic/output_and_exit_codes/errors.txt"
```

The voltage limit of the header's VBUS switch is at most 21 V, so the dongle refuses 30 V and the command exits with
4. A script that wants to retry after a timeout but stop after a refusal tests for 5 and 4 separately. A broken pipe,
as in `pw device list | head -1`, is not an error: `pw` stops quietly and exits with 0.

## Success means the command did its job

An [[exit code]] of 0 tells you that the command did what you asked at that moment. It cannot tell you what happens
afterwards. For example, `pw power on --trip 1A` watches the current for about 0.1 s after the [[plug]]'s
VBUS is on, and exits with 1 if Portwright cuts the power in that time. If the device draws more than 1 A later, only a
later `pw power status` shows the trip. A script that must know whether the device stayed powered also checks the status
at the end, as the next page shows.

## Setting a default format

To get JSON without typing `--format` on every line, set the variable `PORTWRIGHT_OUTPUT` for the script:

```console
$ export PORTWRIGHT_OUTPUT=jsonl
$ pw device list
```

The `output` key of a configuration file does the same for every command run in a directory. The page on
[several dongles](several_dongles.md#keeping-the-choice-in-a-configuration-file) shows the configuration files.
The `--format` option on the command line always wins over both.

The [exit code reference](../reference/exit_codes.md) lists the codes again with more failures.

## Try it: Phone charging

The lab [How much does my phone charge with?](https://github.com/vhrdtech/portwright/tree/main/labs/phone-charging)
watches a phone charge and logs its readings to a JSON Lines file for a plot later.
