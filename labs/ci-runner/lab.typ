#import "../lib.typ": *

#show: lab.with(
  title: [A hardware CI runner],
  time: "1 h",
  needs: ([Portwright], [the board under test, on Portwright's plug], [a PC as a GitHub Actions self-hosted runner]),
  features: ("CLI-11", "CLI-34", "CLI-35", "CLI-77", "FW-97", "CORE-8", "PKG-7", "FW-15", "FW-89"),
)

== Goal

Every push builds the firmware, flashes it into a real board, runs it, and passes or fails on what the board prints
and how much it draws: through one USB-C cable, with no person at the bench.

== Setup

The runner PC has Portwright in a USB port and the board on Portwright's plug. SWD and the console go over the plug's SBU
lines, one after the other, power through the switch.

#photo[A mini PC, Portwright and a board in a box labelled "CI"]

== Steps

Portwright's SBU lines work at the VIO level, which is off after a start, so the script sets VIO to the I/O voltage of the
board first.

#steps(cli: [
  ```yaml
  # .github/workflows/hil.yml
  jobs:
    hil:
      runs-on: [self-hosted, portwright]
      steps:
        - uses: actions/checkout@v7
        - run: cargo build --release
        - uses: vhrdtech/portwright/action@main         # holds the dongle's lock while `run` runs
          with:
            device: ci-board-1
            run: ci/hil.sh
            artifacts: |
              console.log
              power.json
  ```
  ```sh
  #!/usr/bin/env bash
  # ci/hil.sh
  set -euo pipefail
  pw power on
  pw vio set 3.3
  probe-rs download --probe c0de:cafe --chip STM32G0B1CETx target/thumbv6m-none-eabi/release/app
  pw uart expect "ALL TESTS PASSED" --power-cycle --timeout 60s --fail-on PANIC --log console.log
  pw power measure --for 10s -f json > power.json
  ```
])

== What you should see

The job's log has the console, the test result and the power numbers; a failure leaves the board's output as an
artifact. Two jobs never fight over the board: the action takes a lock on the dongle for the job.

== What next

- Lab "Hardware tests with pytest": the same steps from Python tests.
- Lab "A test farm": many boards, many runners.
