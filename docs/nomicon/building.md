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

The firmware builds for rev A boards by default. Cargo features turn parts on and off:

| Feature | Default | What it adds |
|---|---|---|
| `rev_a` | on | The fixes for the known bugs of rev A boards. Build without it for rev B. |
| `swd-host` | on | The SWD probe on the plug's SBU pins. |
| `header-uart` | on | The second UART, on the expansion header. |
| `meter-samples` | on | Every sample of the meter, as `pw power watch --samples` shows them. |
| `debug-button` | on | The button's state changes in the log. |
| `adc-api` | on | The `adc` level of the API: every ADC channel by number, as `pw adc` reads them. |
| `debug-api` | off | The `debug` level of the API, for bring-up and production tests. |
| `api-docs` | off | The API's documentation texts, as `ww introspect` shows them. |

To build for a rev B board, turn the default features off and name the others again:

```console
$ cargo build --release --no-default-features --features swd-host,header-uart,meter-samples,debug-button,adc-api
```

A rev B build drives only the pins that rev B has for each function, and it has not run on a rev B board yet. Some
functions of rev B are not in the firmware yet: the SWD probe, the plug's UART, I2C, and GPIO, the SBU level and
pull-ups, VIO, the relay, header VBUS, and the plug data switch. They answer that the board does not support them,
so the `pw` tool exits with an error instead of switching a wrong line.

## Writing the firmware to a dongle

The simplest way is over USB, with the firmware that runs now:

```console
$ pw fw update fw/portwright/target/thumbv6m-none-eabi/release/portwright
```

The `pw` tool restarts the [[dongle]] into the bootloader in its ROM, writes the file, and waits for
the new firmware. [Updating the firmware](../basic/firmware_update.md) explains each step, and what to do when one
fails. The recipe `just update SERIAL` builds the release image and writes it the same way, with `ww` in place of `pw`.

A dongle whose firmware does not start any more goes to the ROM bootloader by itself, after three starts in a row
that are not healthy. Write the file there with `ww dfu stm32`, as
[When an update fails](../basic/firmware_update.md#when-an-update-fails) shows.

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

| Recipe | What it does |
|---|---|
| `just serve-docs` | Serves the book on your computer and rebuilds a page when you save it. |
| `just book-outputs` | Runs the tests that write `docs/generated/` again, after a change to a command or a page. |
| `just book-check` | Checks the pages: levels, figures, and code blocks. |
| `just build-docs` | Builds the whole book as the website has it, and checks every link. |

To add an output to a page, add a test named `book_output_...` to `portwright_bench/tests/it/`, run
`just book-outputs`, and include the new file. [Your own API method](own_api_method.md) shows a page that does this.
