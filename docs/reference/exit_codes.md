---
level: basic
icon: lucide/hash
---

# Exit codes

Every run of `pw` ends with an [[exit code]], a number the shell stores in `$?`. A script reads it to decide what to do
next, so the numbers and their names are a stable contract. A code is never renumbered, and a new category takes the
next free number.

The table lists every code. The name is what an error carries under `--format json`, in the field `exit`.

--8<-- "docs/generated/reference/exit_codes/table.inc"

Codes 3, 4, 5, and 6 say what went wrong with the [[dongle]], so a script can react differently to each. For example, a
script can wait and retry after a timeout, but stop at once after a device error.

## What the failures look like

The transcript shows three failures on a bench with one [[dongle]]. In text format the error goes to standard error, and
the [[exit code]] follows. With `--format json` the error is a JSON object with the fields `code`, `exit`, and
`message`. A device error adds the field `kind`.

--8<-- "docs/generated/reference/exit_codes/failures.txt"

A broken pipe, as in `pw device list | head -1`, is not an error: `pw` stops quietly and exits with 0.

## Exit codes in Python

The Python library has no [[exit code|exit codes]]. Each category is an exception class instead: `NoDevice`,
`DeviceError`, `Unimplemented`, `Timeout`, `Incompatible`, `Locked`, and `LinkError`, all subclasses of `Error`. The
[Python API](python_api.md#exceptions) lists them.
