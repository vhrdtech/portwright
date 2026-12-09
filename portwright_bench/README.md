# portwright_bench

Test-only harness (not published): runs `pw` command lines in-process against mock bench scenes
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
