---
level: advanced
icon: lucide/bug
---

# Crash reports

This page teaches you to catch a crash of the [[device under test]] on its serial console. It also shows how to read
the crash records that Portwright keeps about itself.

When firmware crashes, the processor stops in a fault handler, the code that runs after an illegal operation. A crash
report is what that handler saves before the device starts again. It holds the address of the instruction that failed,
a few registers, and for a Rust panic its message.

A device can print its report on its serial console as it crashes. It can also keep the report in memory and hand it
out after the next start. This page shows both, with a board that prints its report and with Portwright's own record.

<figure class="vz-figure" id="fig:crash-report-paths" markdown="0">
--8<-- "docs/figures/crash_report_paths.svg"
<figcaption>A report on the console must be read as the device crashes. A record in RAM that a reset keeps can be read
after the next start.</figcaption>
</figure>

## A crash on the console

The bench's simulated board has a shell command, `selftest`, that ends in a HardFault. A HardFault is the fault
exception of Arm Cortex-M processors. The board prints its report and starts again. With the board powered and booted,
a single line sent to the [serial console](../basic/serial_console.md) shows the whole sequence:

```console
--8<-- "docs/generated/advanced/crash_reports/console.txt"
```

The report gives four registers:

- `pc`, the program counter, is the address of the instruction that faulted.
- `lr`, the link register, is the return address of the function that was running, so it points into its caller.
- `xpsr` holds the processor state.
- `sp` is the stack pointer.

The board's processor is a Cortex-M0+, which has no registers that say why it faulted. The report therefore cannot
name the reason.

The addresses become source lines with the firmware's ELF file, the file that the build writes. Use the ELF of the
exact build that runs on the board:

```console
$ arm-none-eabi-addr2line -e firmware.elf -f -C 0x08004a1c 0x08003f07
```

The command prints the function and the source line of each address: first the one that faulted, then its caller.

After the report, the board boots again, and its boot log gives the cause of the reset. About one second later, the
board is idle again. A test that only checks the last line of the console therefore misses the crash. Give
`pw uart expect` a `--fail-on HardFault` option and a `--log` file, which the
[serial console](../basic/serial_console.md) page explains. The test then fails at the report and keeps it in the file.

To see what the board drew from its supply in the moments before a crash, see
[Logs and current together](logs_and_current.md).

## Crash records that survive a reset

A report on the console is lost when nobody reads the console at that moment. Firmware can also keep its report in a
part of the RAM that a reset does not clear, and serve it after the next start. Portwright does this for its own
firmware. Its fault handler and its panic handler save a record and reset the [[dongle]]. The command
`pw device reset-cause` reads the record:

```console
--8<-- "docs/generated/advanced/crash_reports/reset_cause.txt"
```

The lines mean the following:

- `cause` is why the dongle last started: `PowerOn` after power was applied, `Panic` or `Fault` after a crash, and
  `Watchdog`, `Brownout`, or `Software` for the other kinds of reset.
- `boot count` counts the starts since the counter was last cleared. A high count with a crash as the cause points at a
  reset loop instead of a single crash.
- `boots since crash` is 0 when the last reset was the crash itself. It grows with each normal start after it, so a
  kept record shows its age.
- `message` is the text of a panic. `HardFault: stack overflow` says that the firmware used up its stack. The registers
  `pc` and `lr` can be 0 then, and the call chain shows the functions that filled the stack.

The option `--clear` prints the record, then deletes it and sets the boot counter to zero. The next crash is then easy
to tell apart. The output above comes from the bench's simulated dongle, whose record holds only a cause and a message.

The record of a real dongle holds more:

- The time since its start.
- The registers of the fault.
- The top 32 words of the stack.
- The build ID of the firmware, which names the exact build.

With the build ID, `pw device reset-cause` finds that build's ELF file and prints the call chain of the crash as source
lines. The option `--elf FILE` names the ELF file instead.

## More clues from the dongle

Two more commands help to explain a crash of the [[dongle]]. The command `pw device log` prints the stored log of its
firmware, decoded with the same ELF file. The command `pw device counters` prints its counters of rare events, such as
timeouts on the bus to its USB hub. A counter that grows before each crash points at its cause.

Portwright serves these records through the device contract of WireWeaver, the protocol that `pw` uses. Any firmware
that implements the same contract serves its crash records, log, and counters in the same way. The generic
`ww report` command reads them from such a device as well.

## Try it: Read Portwright's own crash reports

The lab [Read Portwright's own crash reports](https://github.com/vhrdtech/portwright/tree/main/labs/crash-reports) reads
the crash record, the log, and the counters of your own [[dongle]]. It also shows how to give your own firmware the same
reports.
