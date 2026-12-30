---
level: nomicon
icon: lucide/hammer
---

# Building from source

This page teaches you to build every part of Portwright from its source: the `pw` tool, the firmware, the Python
package, and this book. It also shows how to write a firmware of your own to a [[dongle]].

All parts live in one repository. Clone it, and run the commands of this page from its top folder unless a step says
otherwise. The tasks are recipes of the `just` command runner, and `just` alone lists them.

<figure class="vz-figure" id="fig:build-parts" markdown="0">
--8<-- "docs/figures/build_parts.svg"
<figcaption>The four parts of the repository, the command that builds each, and what it makes.</figcaption>
</figure>

## What you need

The parts need these tools:

| Tool | Needed for | How to get it |
|---|---|---|
| Rust | Everything | `rustup`. Each part pins its own Rust version, and `rustup` installs it on first use. |
| `just` | The recipes of this page | Your package manager, or `cargo install just` |
| `uv` | The Python package and the book | Your package manager, or the installer from the uv website |
| `flip-link` | The firmware | `cargo install flip-link` |
| `cnt` | Running the firmware with its log and counters | `cargo install cnt_cli` |
| `ww` | Writing the firmware over USB | WireWeaver's command-line tool, from the WireWeaver repository |

The host programs use stable Rust, version 1.100.0. The firmware uses a pinned nightly version of Rust, because
some of its options for a smaller image exist only there. Each pin is a `rust-toolchain.toml` file, so the folder you
build in picks the right version.

## Building the pw tool

The host programs form one Cargo workspace: the `pw` tool, the library under it, and the API crate that the firmware
shares. Build and install the tool with one recipe:

```console
$ just install
```

The recipe builds `portwright` with the `deploy` profile and puts it on your `PATH`. It adds `pw` as a second name
for the same program and installs the shell completions. Run `pw --version` afterwards: it prints the
version, the Git commit, and the build time, so you can tell your build from a release.

Before you change the code, know the checks. The recipe `just test` runs the tests against a simulated [[dongle]], so no
board is needed. The recipe `just lint` checks the formatting and runs Clippy, the Rust linter, on the host code and the
firmware. The recipe `just verify` runs both.

## Building the firmware

The firmware is a separate Cargo project in `fw/portwright`, built for the Cortex-M0+ core of the STM32G0B1, which
Rust names `thumbv6m-none-eabi`. Build it in release mode:

```console
$ cd fw/portwright
$ cargo build --release
```

The result is the ELF file `fw/portwright/target/thumbv6m-none-eabi/release/portwright`. The release mode matters:
it builds for size, and only the release image is sure to fit the flash. The recipe `just fw-size` builds the same
image and prints how much flash and RAM it uses, with the biggest functions.

The firmware is for revision B of the board. Cargo features turn parts on and off:

| Feature | Default | What it adds |
|---|---|---|
| `header-uart` | on | The second UART, on the expansion header. |
| `meter-samples` | on | Every sample of the meter, as `pw power watch --samples` shows them. |
| `debug-button` | on | The button's state changes in the log. |
| `net` | on | The [network interface](../advanced/network.md): the API over WebSocket, and the start page. |
| `adc-api` | on | The `adc` level of the API: every ADC channel by number, as `pw adc` reads them. |
| `debug-api` | off | The `debug` level of the API, for bring-up and production tests. |
| `crash-test` | off | Crashes on demand, for the check `crash-power-off` of `pw-bringup`. Brings `debug-api` with it. Never for daily use. |
| `api-docs` | off | The API's documentation texts, as `ww introspect` shows them. |

### A smaller image without panic messages

A panic is how a Rust program stops when it finds a mistake of its own, such as an index past the end of an array. The
released firmware writes the message of a panic into its [crash record](../advanced/crash_reports.md), and the code and
the texts for this take flash. If you need the room for a feature of your own, build the firmware with the Cargo profile
`release-abort`:

```console
$ cd fw/portwright
$ cargo build --profile release-abort
```

The image is then `fw/portwright/target/thumbv6m-none-eabi/release-abort/portwright`. In this build, each panic is one
undefined instruction, which the processor answers with a HardFault. The recipe `just fw-profile=release-abort fw-size`
prints the size of the image. The saving was measured on 27 December 2026:

| Firmware | Flash, `release` | Flash, `release-abort` | Saved |
|---|---|---|---|
| `standard` | 463.61 KiB | 442.48 KiB | 21.1 KiB |
| `lab` | 443.75 KiB | 432.80 KiB | 11.0 KiB |

You lose part of the crash report:

- The cause in the record is `Fault` instead of `Panic`, and there is no message. A panic then looks like any other
  HardFault.
- The site is less exact. The record holds the address of the instruction, and `pw device reset-cause` looks it up in the
  ELF file. The compiler lets several panics share one instruction, so about one in three of these instructions has no
  source line. The record then names only the function.
- The log has no line for a panic of the Rust core library, such as the index above.

The outputs still switch off, because the HardFault handler calls the same functions for this as the panic handler. The
profile is off by default, and no release is built with it. The command `pw fw version` shows `release-abort` as the
build profile of such an image, so you can tell it from a release when you read a crash report.

The profile needs the nightly version of Rust and a core library built from source. The firmware's normal build already
uses both, so there is nothing more to install. This image has not run on a board yet.

The firmware has not run on a revision B board yet.

Revision A boards have their last firmware and tools at the tag `rev-a-final`, which is release v0.38.0.

### The list of panics

Every index, slice, division, and `unwrap` in Rust is a place that can panic, unless the compiler proves that it can't
fail. A panic restarts the [[dongle]], so each of these places needs a reason why it is safe. The file
`fw/portwright/panics.toml` holds the places that remain in the released firmware, with their reasons. One recipe compares
the file with the images of `standard` and `lab`, and continuous integration runs it for every change:

```console
$ just fw-panics
```

The recipe fails when the firmware can panic in a place that the list does not have. It prints the file, the line, and
the functions that the place is inlined through. For example, a new `ops[i]` in the function `check_ops` shows up as
`new: bounds in portwright_board::i2c::check_ops`, with its line below. You then have two ways to go on:

1. Rewrite the code so that the compiler can prove it. An iterator, `split_first_chunk`, or a `NonZero` divisor often
   does it, and it saves the flash of the check too. Prefer this way for a value that comes from outside.
2. Accept the place. Run `just fw-panics --write`, which adds the new entry at the end of the file, and write the reason.
   An entry without a reason fails as well.

An entry names a function, the kind of the check, and how many of them the function has. It holds no line numbers, so
code that moves does not change it. An entry whose place has gone is reported as stale. This does not fail, and
`--write` removes it.

A group accepts the places of one library or of one kind, such as all borrows of a `RefCell`. This keeps the list short.
Its key `places` holds how many there are. When a library has more places than that, the recipe fails and prints both
numbers, for example `grown: the group of the crate heapless: 5 in the images, 4 in the list`. The count does not say
which place is new: run `just fw-panics --all`, which prints every place, before and after your change, and compare. If
the reason of the group still holds, `just fw-panics --write` sets the new number.

Two groups have `may_grow = true`: the borrows of a `RefCell`, and `async` functions polled after their end. Ordinary new
code of the firmware adds to them, so the recipe prints the change and does not fail.

Some reasons hold only for a time, such as a known bug in a library that waits for a fix. Two optional keys bring such a
reason up again:

- `expires = "2027-03-31"`, in an entry or a group: from that day on, it accepts nothing.
- `version = "0.13.1"`, in a group with a `crate`: it accepts nothing when `fw/portwright/Cargo.lock` has another version
  of that library. The version of a library from a Git repository often stays the same between two commits, so the key
  does not help there.

The recipe then fails and prints the reason first. For a version, it also prints the old and the new one. It does not
print the places that the entry covered. Do what the reason says, and then set a new day or version by hand, because
`--write` does not change these keys. For example, the entry for `SeqNumber` accepts two known panics of the network
library smoltcp, and its reason says when to update the library instead.

To see what will lapse by a certain day, run `just fw-panics --today 2027-03-31`.

The list has limits that you should know:

- A place that replaces another of the same kind in the same function is not seen, because the count stays the same.
- A stale entry, or a group with fewer places than its number, leaves room for a new place until `--write` lowers it.
- A new call of a library function that can panic adds no place. The place is in the library function, and the list has
  it already.
- A new version of the compiler can prove more or less than the one before, so an update of it changes the list.
- Only the release images are checked, as a development build has far more checks.

## Writing the firmware to a dongle

The simplest way is over USB, with the firmware that runs now:

```console
$ pw fw update fw/portwright/target/thumbv6m-none-eabi/release/portwright
```

The `pw` tool restarts the [[dongle]] into the bootloader in its ROM, writes the file, and waits for
the new firmware. [Updating the firmware](../basic/firmware_update.md) explains each step, and what to do when one
fails. It also says on standard error that the file is not signed, which is right for your own build. The recipe
`just update SERIAL` builds the release image and runs this command for you.

The ELF file holds three parts: the boot page from the crate `portwright_boot`, a header, and the firmware. The linker
script `fw/portwright/scripts/flip-link-stamp.sh` writes the header at the end of every build, with the firmware's
length and its checksum. An ELF file that you change after the build no longer matches its header, so `pw` refuses it
and the boot page does not start it. The recipe `just boot-page` builds the boot page itself, which is a program of its
own in `fw/boot_page`.

The boot page starts the ROM bootloader by itself when the firmware is damaged, or after three starts in a row that are
not healthy. Write the file there with `pw fw first-flash`, as
[Flashing a board without firmware](../basic/firmware_update.md#flashing-a-board-without-firmware) shows.

During development, a [[debug probe]] on the dongle's SWD pins is faster. With a probe connected, `cargo run --release`
in `fw/portwright` builds the firmware, writes it with `cnt run`, and shows its log and its counters. The log comes
from defmt, a logging framework that sends short codes and leaves the text in the ELF file.

## Building the Python package

The Python package wraps the same library as `pw`, with PyO3. Build the wheels, the installable files of a Python
package, with uv:

```console
$ just py-build
```

The wheels land in `target/dist`, one for the `portwright` package and one for its pytest plugin. Each wheel is built
for the computer that builds it. The recipe `just py-test` builds the package and runs its tests against the simulated
[[dongle]].

## Building this book

The book is in `docs/`, written in Markdown and built with Zensical. Its outputs of `pw` and of Python are never typed
by hand. Tests run the commands against the simulated [[dongle]] and write the outputs to `docs/generated/`, and the
pages include those files.

The product's numbers are never typed on a page either. They are in the fact files `spec/*.kdl`, which the datasheet is
made from too. A page names a number by its id, for example `[[fact:operating.vio.max]]`, or shows a whole table with a
`/// facts` block. The build reads the numbers with [glossator](https://github.com/romixlab/glossator), so install
version 0.2.0 of it first:

```sh
cargo install --locked --git https://github.com/romixlab/glossator --tag v0.2.0 glossator_cli
```

| Recipe | What it does |
|---|---|
| `just serve-docs` | Serves the book on your computer and rebuilds a page when you save it. |
| `just book-outputs` | Runs the tests that write `docs/generated/` again, after a change to a command or a page. |
| `just book-facts` | Writes the numbers of `spec/*.kdl` to `target/vz/facts.json` again, after a change to a fact while the book is served. |
| `just book-check` | Checks the fact files and the pages: levels, figures, and code blocks. |
| `just build-docs` | Builds the whole book as the website has it, and checks every link. |

To add an output to a page, add a test named `book_output_...` to `portwright_bench/tests/it/`, run
`just book-outputs`, and include the new file. [Your own API method](own_api_method.md) shows a page that does this.
