---
level: advanced
icon: lucide/memory-stick
---

# Testing the debug link

This page teaches you to check that an SWD link moves data without errors. It also shows how to find the fastest SWD
clock that a cable and a board allow.

A debug link that loses a bit now and then is hard to notice. The debugger still connects, but a flash write fails once
in a while, or a variable shows a value it never had. Before you look for such a fault in the firmware, rule out the
link.

The command `pw swd memtest` checks the link. It writes test patterns into the RAM of the [[target]] over SWD and reads
them back. A bit that comes back wrong shows up with its address, the value written, and the value read. The RAM itself
is reliable, so a mismatch almost always points at the link. The cause is then the cable, the SBU path on the board, or
a clock that is too fast for them.

The test runs where `pw swd port` puts SWD: on the SBU pins of the [[plug]], or on [the
header](swd.md#swd-on-the-header). On the header, the jumper wires take the place of the cable, so keep them short.

## Running the test

The command needs the chip's name as probe-rs knows it, such as `STM32G0B1CETx`. With that name, it finds the RAM in the
chip's memory map. Like a debugger, it needs [[VIO]] at the target's I/O voltage and a powered [[target]]:

```console
--8<-- "docs/generated/advanced/swd_memtest/no_power.txt"
```

With the power on, the test runs in five steps. It halts the core and saves the RAM region. Then it runs every pattern,
writes the saved contents back, and lets the core run again. The firmware on the board therefore continues as if
nothing happened.

<figure class="vz-figure" id="fig:memtest-steps" markdown="0">
--8<-- "docs/figures/swd_memtest_steps.svg"
<figcaption>One run of the test: the patterns run between a save and a restore of the RAM region, so the firmware
continues afterwards.</figcaption>
</figure>

By default, the test covers the chip's largest RAM region at an SWD clock of 1000 kHz. The option `--size` tests a
smaller part, which is faster:

```console
--8<-- "docs/generated/advanced/swd_memtest/pass.txt"
```

Each line is one pattern, with the words it covers, its time, and the rate at which data moved over the link. The
`byte-lanes` pattern writes single bytes, which take as long on the link as whole words, so its rate is lower. The last
line counts the pattern runs and the data moved in both directions. The output above comes from the bench's simulated
board, whose times the bench counts from the clock instead of measuring them.

## What the patterns find

Each pattern looks for a different kind of fault:

| Pattern | What it writes | What it finds |
|---|---|---|
| `data-bus` | A single 1 bit, and a single 0 bit, walking through all 32 bits of one word | A data bit that is stuck or shorted to another |
| `address-bus` | One word at each power-of-two offset | An address bit that is stuck or shorted, so two addresses alias |
| `solid` | All zeros, then all ones | Bits that cannot change |
| `checkerboard` | 0x55555555 and 0xAAAAAAAA in turn, then inverted | Neighbouring bits that disturb each other |
| `address-in-address` | Each word's own address, then its inverse | Writes that land at the wrong address |
| `moving-inversions` | A fill, then each word checked and inverted, upward and downward | Faults that depend on the order of accesses |
| `byte-lanes` | Bytes written one at a time, read back as words | A probe or bus that mixes up the bytes of a word |
| `random` | Pseudo-random data from the seed | Faults that only some data patterns cause |

The option `--pattern` runs a subset, for example `--pattern checkerboard,random`. The random data comes from a seed,
which the command prints. By default, the seed comes from the clock. To repeat a failed run with the same data, pass the
printed value to `--seed`. The option `--passes` repeats the whole test, which helps to catch errors that come rarely.

## Finding the fastest clean clock

The option `--speed` takes a list of SWD clocks in kHz and runs the test at each. Bit errors usually appear above a
certain clock, when the edges on the cable become too slow for it:

```console
--8<-- "docs/generated/advanced/swd_memtest/speeds.txt"
```

Here the board passes at 1000 kHz and 2000 kHz, and at 3000 kHz one word comes back with one bit flipped. A mismatch
line gives the address, the value written, the value read, and the bits that differ. The command exits with code 1
when any pattern fails, so a script can use it as a check before a long test.

The pattern of the errors tells their cause apart:

- A wrong bit in a different place on every run means a noisy link.
- The same bit at the same address on every run means a fault that stays, such as a faulty RAM cell.
- Errors in almost every word mean a broken line.

Use a clock with some margin below the first one that fails, for example 1500 kHz in this case. Give it to your debugger
in kHz: `probe-rs run --speed 1500`. Portwright's clock reaches about [[fact:swd.clock.max]] at most. The test prints
the clock in use, so a higher request shows up as the lower one. On a real board, the result depends on the cable, the
board, and the supply voltage of the [[target]]. Run the test again when one of them changes.

## Leaving the test data in RAM

The option `--no-restore` skips the last two steps: the core stays halted and the RAM keeps the last pattern. A debugger
can then read the RAM and compare it with the pattern itself. The firmware on the board does not run until it is reset,
because its RAM no longer holds its data.

## Try it: Is the SWD link clean?

The lab [Is the SWD link clean?](https://github.com/vhrdtech/portwright/tree/main/labs/swd-memtest) finds the fastest
clean SWD clock of your own cable and board before you trust the link.
