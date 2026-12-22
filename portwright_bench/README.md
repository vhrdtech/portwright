# portwright_bench

Three parts, none published: the mock bench of the tests, `pw-bringup`, which checks a board without a jig, and
`pw-hwtest`, which tests boards on the production test jig.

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

## `pw-hwtest`

Tests one board after another on the production test jig (`src/hwtest/`, CORE-30). It shares the values, limits, and
file handling of `pw-bringup`. The jig is a trait. No driver for a real one exists yet (CORE-31), so `run` needs
`--simulated`, which a build with the `mock` feature has:

```console
$ cargo run -p portwright_bench --bin pw-hwtest -- list
$ cargo run -p portwright_bench --bin pw-hwtest -- run --simulated --batch trial
```

The person at the jig puts a board in, closes the lever, and waits for a big PASS or FAIL. The program starts by
itself when the lever closes, so no key is needed. It names the step that failed and says where to put the board:

| Result | What it means | What to do |
|---|---|---|
| `PASS`, one beep | Every step with a limit is within it. | Put the board with the good boards. |
| `FAIL`, three beeps | A step failed. After a failed safety step, the text also warns not to connect the board. | Put the board with the failed boards. |
| Jig fault, three beeps | The jig did not do what it was asked. The board is not tested. | Test the board again. |
| Stopped, three beeps | Someone pressed Ctrl+C. The board is not tested. | Test the board again. |

If the jig does not confirm that everything is off, the batch ends, and the text says to remove the jig's power before
the lever is opened.

A batch is a folder. Each test writes `SERIAL.json` with every value and `SERIAL.txt` with a summary; a second test of
the same board writes `SERIAL-2.json`. The files `batch.json` and `batch.txt` count the boards and the steps that
failed. The same command goes on with a batch that is already there. The exit code is 0 when the last test of every
board passed, and 1 when one did not.

- `catalog.rs`: every step in its order, what a failure of it ends, what is left out and what that waits for, and the
  limits nobody has decided. Values without a decided limit are measured and never judged.
- `steps/`: what each step does. A limit names the document and the test it comes from.
- `jig.rs`: the operations of the jig, and `OPERATIONS`, the list for whoever writes its firmware. `pw-hwtest list`
  prints it.
- `run.rs`: the test of one board. A failed safety step or a fault of the jig ends it, and everything is switched off.
- `batch.rs`, `operator.rs`, `report.rs`: the batch, the view of the person at the jig, and the result files.
- `sim.rs`: the simulated jig with a mock board in it, and the faults a test can give the board.
