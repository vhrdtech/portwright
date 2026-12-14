---
level: nomicon
icon: lucide/puzzle
---

# Your own API method

Sooner or later you want the [[dongle]] to do something that `pw` has no command for, such as a measurement for
your own board. You add it as a method of the firmware's API, and the generated code carries it to every program
that talks to the dongle. This page follows one existing method, `reset_totals` of the meter, through every place
it touches. A new method of your own goes through the same places in the same order.

## Where a method lives

A method appears in six places. The API crate declares it, and the others implement it or make it reachable, as
[[fig:api-method-places]] shows.

<figure class="vz-figure" id="fig:api-method-places" markdown="0">
--8<-- "docs/figures/api_method_places.svg"
<figcaption>The declaration feeds the two servers, the firmware and the mock, and the library that
<code>pw</code> and the Python package call.</figcaption>
</figure>

| Place | File | What it adds |
|---|---|---|
| API | `portwright_api/src/lib.rs` | The declaration that both sides are generated from. |
| Firmware | `fw/portwright/src/ww/<level>.rs` | The handler that does the work on the dongle. |
| Mock | `portwright-core/src/mock/server.rs` | The handler of the simulated dongle, for tests and the book. |
| Library | `portwright-core/src/levels.rs` | A typed async method for Rust programs. |
| CLI | `portwright-cli/src/commands/<group>.rs` | A command or an option of `pw`. |
| Python | `portwright-py/src/levels.rs` | A method of the Python package. |

The method `reset_totals` restarts the meter's charge and energy totals from zero. In `pw`, it is the `--reset`
option of `pw power totals`:

```console
--8<-- "docs/generated/nomicon/own_api_method/totals.txt"
```

## Declaring the method

A method is a function in the trait of its level, without a body. Write its documentation as for any public Rust
item, because WireWeaver tools show it to users of the API. The attribute `#[effect(...)]` says what the method does
to the [[dongle]]: `reset_totals` is `destructive` because it discards the totals. Other effects are `read`, `edit`,
`actuate`, `persist`, and `reset`. A graphical app or a script reads them to know which calls need a confirmation first.

```rust title="portwright_api/src/lib.rs"
--8<-- "portwright_api/src/lib.rs:power_meter"
```

Arguments and a return type work as in any Rust function, with the types of the API crate. A type of your own needs
the attribute `#[derive_shrink_wrap]`, which makes it serializable for the wire.

Every change to the API needs a new version of the crate `portwright_api`. A new method keeps old programs working,
so WireWeaver's evolution rules count it as an addition. An addition takes three steps in the API crate:

1. Raise the wire version in `Cargo.toml`, the key `wire` under `[package.metadata.wire_weaver]`: from `w4.0` to
   `w4.1`, for example. Its first number is the wire line, which only a breaking change raises.
2. Mark the new method with `#[since = "w4.1"]`, so that a program knows an older firmware lacks it.
3. Raise the crate's version by one patch step, from 0.11.0 to 0.11.1.

The command `just api-check` compares the API with the saved snapshot of each version and fails when a change has no
bump, or too small a bump. The recipe `just api-save` saves the snapshot of the new version; commit it with the change.

## Implementing it in the firmware

The macro `ww_codegen!` in `fw/portwright/src/ww/mod.rs` reads the trait and generates the code that decodes a
request and calls a handler. Each handler is a method of `ServerState`, named after the level and the item. The
handlers of the meter are in `fw/portwright/src/ww/meter.rs`:

```rust title="fw/portwright/src/ww/meter.rs"
--8<-- "fw/portwright/src/ww/meter.rs:reset_totals"
```

The handler restarts the totals in the ADC module, which owns them. Then it marks the property `totals` changed, so
a program that observes the totals gets the new value at once. `Ready(())` is the method's answer, here an empty
one.

You do not have to write the signature by hand. After you declare the method, the firmware no longer builds, and the
compiler names the handler that is missing. The command
`ww api scaffold portwright_api --use-async --server ServerState` prints every handler with its signature.

A handler is a plain function unless it must wait, for example for the flash or for the ADC. The `handler_model`
argument of `ww_codegen!` names the async handlers, such as `meter.reading`, and makes every other handler a plain
function.

## Implementing it in the mock

The simulated [[dongle]] in `portwright-core` implements the same API, so that tests and the transcripts of this book
run without a board. Its handlers are methods of `MockServer`, with the same names as in the firmware:

```rust title="portwright-core/src/mock/server.rs"
--8<-- "portwright-core/src/mock/server.rs:reset_totals"
```

Make the mock behave like the firmware, as far as a test can tell. A method that the mock does not implement
answers `Unimplemented`, like a firmware that does not have it yet.

## Making it reachable from Rust, pw, and Python

The library wraps each generated call in a method of its level. The wrapper names the item, so an error message says
which call failed:

```rust title="portwright-core/src/levels.rs"
--8<-- "portwright-core/src/levels.rs:reset_totals"
```

The CLI parses its arguments with clap and calls the library. The option `--reset` is one field of the command's
arguments:

```rust title="portwright-cli/src/commands/power.rs"
--8<-- "portwright-cli/src/commands/power.rs:totals_args"
```

The function that runs the command calls the library and prints the result through `Output`, which handles
`--format`:

```rust title="portwright-cli/src/commands/power.rs"
--8<-- "portwright-cli/src/commands/power.rs:totals"
```

The Python package wraps the same library with PyO3. Each method runs the async call and waits for it:

```rust title="portwright-py/src/levels.rs"
--8<-- "portwright-py/src/levels.rs:reset_totals"
```

Add the method to the type stub `portwright-py/python/portwright/_portwright.pyi` as well, so that editors and type
checkers know it.

## Testing the method

Test the method at each layer against the mock, with `just test`:

- **Library.** `portwright-core/tests/mock.rs` calls the meter's methods on the mock and checks their results.
- **Python.** `portwright-py/tests/test_mock.py` does the same through the Python package.
- **CLI.** A test in `portwright_bench` runs the command line, as the transcript above comes from one.

The mock tests show that the layers fit together. Only a board can show whether the firmware does the right thing. Build
the firmware, write it to a [[dongle]], and call the method, as [Building from source](building.md) describes.
