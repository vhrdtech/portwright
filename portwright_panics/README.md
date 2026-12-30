# portwright_panics

Build tool of the Portwright firmware (FW-133), not shipped. It lists every place that can panic in linked firmware ELFs
and holds them to a list with a reason for each, `fw/portwright/panics.toml`. `just fw-panics` runs it, also in CI.

- `portwright_panics --list TOML ELF...` fails on a place that the list lacks, with its file, line and inline chain. A
  place that is gone is reported as stale and does not fail.
- A group of a library holds the number of its places and fails when it grows. One with `may_grow` only prints the change.
- An entry past its `expires` day, or a group whose `version` is not the one in the Cargo.lock beside the list, fails with
  its reason first. `--today DAY` checks for another day.
- `--write` puts the numbers of the ELFs into the list; the reasons of new entries are left to write.
- `--all` prints every place, listed or not.

A call that several checks share has no line of its own. The tool follows it back to the branches that lead to it.
[Building from source](../docs/nomicon/building.md#the-list-of-panics) explains the list and its limits.
