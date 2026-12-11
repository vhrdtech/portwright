---
level: basic
icon: lucide/book-open
---

# How to read this book

The book has four parts, and each part goes one level deeper than the one before. This page explains the parts and
their [[reading level]], suggests a path for a few kinds of reader, and explains where the labs fit. It also shows
how the outputs on the pages stay true to what `pw` prints.

## Four parts

| Part | What it gives you |
|---|---|
| Introduction | What Portwright is, a tour of the board, a first hour with a phone, and the limits to know before you connect a device. |
| [Basic](../basic/index.md) | Everyday work: switching and measuring power, USB data, the serial console and buses, scripts, and keeping Portwright up to date. |
| [Advanced](../advanced/index.md) | Portwright as part of a test setup: tests without a person at the bench, debugging a target through the plug, USB Power Delivery, and the libraries. |
| [Nomicon](../nomicon/index.md) | How Portwright works inside: the power path, the firmware, your own commands, and how to build every part. |

The [Reference](../reference/index.md) follows the four parts. It holds pages to look things up in, such as every
command of `pw`, every [[exit code]], and the pinout.

## Reading levels

Every page carries a badge above its title that names its level.

<div class="grid cards ww-level-cards" markdown>

-   <span class="ww-level ww-level--basic"><svg class="ww-level__icon" viewBox="0 0 14 12" aria-hidden="true"><rect x="0" y="7" width="3.2" height="5" rx="0.6"/><rect x="5.4" y="3.5" width="3.2" height="8.5" rx="0.6" class="ww-level__off"/><rect x="10.8" y="0" width="3.2" height="12" rx="0.6" class="ww-level__off"/></svg><span class="ww-level__label">Basic</span></span>

    ---
    What you need on a bench: what a feature is for, the common case, and a working example. Start here.

-   <span class="ww-level ww-level--advanced"><svg class="ww-level__icon" viewBox="0 0 14 12" aria-hidden="true"><rect x="0" y="7" width="3.2" height="5" rx="0.6"/><rect x="5.4" y="3.5" width="3.2" height="8.5" rx="0.6"/><rect x="10.8" y="0" width="3.2" height="12" rx="0.6" class="ww-level__off"/></svg><span class="ww-level__label">Advanced</span></span>

    ---
    Test setups and [[target|targets]]: automation, debugging, power negotiation, and the full libraries. Assumes the
    Basic part and some experience with Python and embedded targets.

-   <span class="ww-level ww-level--nomicon"><svg class="ww-level__icon" viewBox="0 0 14 12" aria-hidden="true"><rect x="0" y="7" width="3.2" height="5" rx="0.6"/><rect x="5.4" y="3.5" width="3.2" height="8.5" rx="0.6"/><rect x="10.8" y="0" width="3.2" height="12" rx="0.6"/></svg><span class="ww-level__label">Nomicon</span></span>

    ---
    The internals, as in the Rustonomicon: the circuits, the firmware, and the reasons behind design decisions.
    Assumes that you can read schematics and Rust.

</div>

A level says how much a page assumes, not how important it is. The Nomicon page on the power path can be the one you
need when a device misbehaves at power-up.

The Basic part is a course: read its chapters in order. The Advanced and Nomicon parts are shelves: read the chapter
you need.

## Paths through the book

- **You test a USB-C device on your bench.** Read the Basic part in order, starting with
  [switching power](../basic/switching_power.md).
- **You run hardware tests in continuous integration.** Read the Basic part up to
  [scripting](../basic/output_and_exit_codes.md), then the [automation chapters](../advanced/ci_runner.md) of the
  Advanced part.
- **You debug a microcontroller through its USB-C port.** Read [limits and safety](limits.md), then
  [debugging a target](../advanced/swd.md) in the Advanced part.
- **You want to know how Portwright protects your device.** Read [limits and safety](limits.md), then
  [the power path](../nomicon/power_path.md) in the Nomicon.

## Labs

A lab is one task that you carry out on a real device. Two examples are finding the standby current of a board and
testing a firmware update through power cuts. The chapters teach the commands, and the labs put them to work. Each lab
has a level of its own, and each lab level belongs to a part of the book:

| Lab levels | Part |
|---|---|
| First hour, bench user | Introduction and Basic |
| Test automation, embedded developer | Advanced |
| Hardware hacker, insane | Nomicon |

The [labs page](../lab_book.md) explains where to find them.

## Outputs on the pages

Every transcript of `pw` in this book is the output of a test. The test runs the same commands against a simulated
Portwright with a simulated device on its [[plug]]. One of them is the charging phone of [your first
hour](first_hour.md). When a command's output changes, the test fails until the page shows the new output. The numbers
on a real board differ a little from run to run, but the shape of the output is the same.
