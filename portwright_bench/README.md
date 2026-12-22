# portwright_bench

Two parts, neither published: the mock bench of the tests, and `pw-bringup`, which checks real boards.

## The mock bench

Runs `pw` command lines in-process against mock bench scenes
(`portwright_core::mock::scene`), so the state one line leaves is what the next line sees.

```rust
let bench = Bench::new(Scene::Phone);
let page = bench.transcript(&["pw power off", "pw power status"]);
```

`Bench::with_dongles` puts several mock dongles on one bench, each with its own scene, label, USB path, and serial
number, for the transcripts of `--device` and `pw device list`.

`Bench::script` runs a shell script with `bash`. Every `pw` the script starts is `bench_pw` (`src/bin/`), a stand-in
that sends its arguments to the bench over a Unix socket and prints what `pw` printed there, so a script on a book
page is tested like its `pw` lines. Scripts live in `scripts/`; `jq` must be installed.

Every line starts at a fixed scene time: the pause after the last output the host got. Transcripts are the same
on every run and PC. The book's generated outputs build on it.

The book's `pw` transcripts are tests here, in `tests/it/book.rs` and `tests/it/book_scripting.rs`: each `book_output_*` test runs a page's command
lines and checks `docs/generated/<page>/<name>.txt` with wire_weaver's `book_outputs::check`. A stale file fails
`just test`; `just book-outputs` writes every file again. A page includes the file in a `console` block:

````markdown
```console
--8<-- "docs/generated/basic/measuring_current/phone.txt"
```
````

`Bench::record` also writes the session as a terminal recording (asciicast v2, `src/cast.rs`): each piece of output
at the scene time of the last reading the mock sent, the command lines typed at a fixed pace. A `check_recording`
test checks `<name>.cast` beside `<name>.txt`, and a page plays it with the kit's `/// cast` block:

```markdown
/// cast | The phone's charging current, read by `pw power watch` every half second
    recording: docs/generated/basic/measuring_current/phone.cast
    transcript: docs/generated/basic/measuring_current/phone.txt
///
```

## `pw-bringup`

Runs the checks of a rev B board that need no jig and no hands, and writes one result file (`src/bringup/`, CORE-28).
How to use it is in the book: `docs/advanced/bring_up.md`. `just bringup-build` builds it as one static binary, without
the `mock` feature.

- `catalog.rs`: every check with its setups, its stage, and what it switches; also those that are not possible, with
  the reason. The order of the table is the order of a run.
- `checks.rs`: what each check does. A limit names the file it comes from. Without a limit the verdict is `measured`.
- `run.rs`: order, safety stop, going on from a file. `restore.rs`: the board as found, put back after each check.
- `report.rs`: the result file and its summary.
- `site.rs`: what the computer sees (USB listing, HTTP). Tests replace it, in `tests/it/bringup.rs`.
