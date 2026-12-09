# portwright_bench

Test-only harness (not published): runs `pw` command lines in-process against one mock bench scene
(`portwright_core::mock::scene`), so the state one line leaves is what the next line sees.

```rust
let bench = Bench::new(Scene::Phone);
let page = bench.transcript(&["pw power off", "pw power status"]);
```

Every line starts at a fixed scene time: the pause after the last output the host got. Transcripts are the same
on every run and PC. The book's generated outputs build on it.

The book's `pw` transcripts are tests here, in `tests/it/book.rs`: each `book_output_*` test runs a page's command
lines and checks `docs/generated/<page>/<name>.txt` with wire_weaver's `book_outputs::check`. A stale file fails
`just test`; `just book-outputs` writes every file again. A page includes the file in a `console` block:

````markdown
```console
--8<-- "docs/generated/basic/measuring_current/phone.txt"
```
````
