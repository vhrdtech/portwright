---
level: advanced
icon: lucide/server-cog
---

# A continuous integration runner

In continuous integration, a server builds and tests every change to a project as soon as someone pushes it.
Most CI tests run on the server alone. A test of real hardware needs a board, and Portwright lets a computer power,
meter, and reset that board without a person at the bench. This page sets up such a bench for GitHub Actions and
turns the [shell script](../basic/shell_script.md) of the Basic part into a CI job.

## The bench

A self-hosted runner is a computer of your own that runs jobs for GitHub Actions. On this bench, the runner has
Portwright in one of its USB ports and the board under test on Portwright's [[plug]], as [[fig:ci-bench]] shows.

<figure class="vz-figure" id="fig:ci-bench" markdown="0">
--8<-- "docs/figures/ci_bench.svg"
<figcaption>GitHub sends each job to the runner. The runner drives Portwright over USB, and Portwright powers and
meters the board.</figcaption>
</figure>

Set the bench up once, on the runner:

1. Install `pw` and `jq` as for [your first hour](../intro/first_hour.md#installing-pw).
2. Give the [[dongle]] a label, so that the job finds it by name: `pw device label board`.
3. Let the runner's user open the dongle (see the next section).
4. Register the runner with GitHub as its runner settings page shows, and add the label `portwright` with
   `--labels portwright`. A job picks the runner by this label.

## Access for the runner's user

On Linux, a [[udev rule]] decides who may open the [[dongle]]. The default rule gives access to the user logged in at
the computer's own screen and keyboard. A runner usually runs as a service with a user of its own. That user is never
logged in this way, so the default rule does not help it.

Install the rule for a group instead, because group membership works without a login at the computer. Then add the
runner's user to that group:

```console
$ pw udev generate --group plugdev | sudo tee /etc/udev/rules.d/60-portwright.rules
$ sudo udevadm control --reload-rules
$ sudo udevadm trigger
$ sudo usermod -aG plugdev github-runner
```

Replace `github-runner` with the user that your runner service runs as, then restart the service so that it gets the
new group. The command `pw udev status`, run as that user, tells you whether it can open the dongle.

## The test script

The job runs a script that checks two numbers: the peak current while the board starts, and its current once it is
idle. It powers the board up from off, records 30 readings over 3 s, and compares both numbers with limits:

```bash title="ci/hil.sh"
--8<-- "portwright_bench/scripts/hil.sh"
```

The script works like the smoke test of the Basic part, with three differences:

- It turns the power off and resets the totals first, so every run starts the board from the same state.
- It takes the idle current from the readings after the first 2 s, with `jq` selecting them by their time `t_s`.
- It prints one line per check, so the job's log shows which limit failed.

A run with the default limits of 800 mA and 50 mA passes:

```console
--8<-- "docs/generated/advanced/ci_runner/pass.txt"
```

With an idle limit of 40 mA, the same board fails, and the script exits with 1:

```console
--8<-- "docs/generated/advanced/ci_runner/fail.txt"
```

## The workflow

A workflow file tells GitHub Actions what to run. This one runs the script on every push and every pull request,
through the Portwright action:

```yaml title=".github/workflows/hardware.yml"
--8<-- "portwright_bench/scripts/hil.yml"
```

The action does three things for the step. It installs `pw` when the runner has none, and it runs your command while it
holds the [[dongle]], as [Keeping jobs off each other's dongle](#keeping-jobs-off-each-others-dongle) explains. Then it
uploads the recording. Each input has one job:

| Input | What it does |
|---|---|
| `run` | The command to run; the step passes when it exits with 0 |
| `device` | Makes every `pw` line use the dongle with this label or serial number |
| `lock-wait` | How long to wait when another job holds the dongle, 30 minutes here; the step then fails with exit code 6 |
| `artifacts` | The files that stay with the job, also when the check fails, when it matters most |
| `install` | `if-missing` (the default) builds `pw` from the action's own version when the runner has none; `never` leaves it to you |

The line `runs-on: [self-hosted, portwright]` runs the job only on a runner with the label `portwright`. A newer job
waits for the running one on the dongle's lock, so the workflow needs no `concurrency` setting.

When a check fails, GitHub marks the job failed. The files `current.jsonl` and `totals.json` stay with the job as an
artifact, which you can download and plot.

## Flashing the board first

A test of new firmware has to put that firmware on the board before it checks the board. Add a step before the check
that builds the firmware and flashes it. The page [SWD over USB-C](swd.md) shows how to flash a microcontroller
through Portwright's [[plug]], so the bench needs no second cable for it.

Start the check from off, as `hil.sh` does, after flashing. The board then starts the new firmware the same way it
starts in the field.

## Checking that the board boots

Before the current checks, a job can make sure that the new firmware starts at all. This command restarts the board,
waits for its console to report that it is idle, and fails the job when the board panics or stays silent. The console
needs [[VIO]] at the board's I/O voltage, which the first command sets:

```console
$ pw vio set 3.3
$ pw uart expect 'app: idle' --fail-on panic --power-cycle --timeout 10s --log boot.log
```

The second command exits with code 1 after a panic and with code 5 when the line does not come in time. Upload
`boot.log` as an artifact to see why a job failed. The [serial
console](../basic/serial_console.md#waiting-for-a-line-from-the-device) page describes the options.

## Keeping jobs off each other's dongle

Two jobs that drive one [[dongle]] at the same time spoil each other's measurements: one cuts VBUS while the other reads
the meter. The runner prevents this with a lock per dongle, and the action takes the lock for you.

The lock is a file named after the dongle's serial number, in the system's directory for temporary files. Every user
of the runner shares that directory, so a job of one user finds the lock of another. Set `PORTWRIGHT_LOCK_DIR` to keep
the lock files elsewhere.

The lock is advisory: `pw` and the Python package ask for it, but other programs are not stopped. It covers one
computer, so a dongle shared over a network is not locked.

### Holding the dongle for a job

Outside the action, the command `pw device lock` runs a command while the [[dongle]] is yours. The `pw` calls and Python
scripts that the command starts know that they run under the lock, and they carry on:

```console
$ pw --device bench-1 device lock -- ./run_power_cut_tests.sh
```

Any other `pw` call on that dongle meanwhile fails at once with [[exit code]] 6, `locked`. Its message names the
holder: its command, process, user, and how long it has held the dongle. The option `--lock-wait` waits for the holder
to finish instead. It takes a duration, and it also reads the environment variable `PORTWRIGHT_LOCK_WAIT`:

```console
$ pw --lock-wait 30m --device bench-1 device lock -- ./run_power_cut_tests.sh
```

When the job ends, however it ends, the system releases the lock. A call that only reads, such as `pw power status`,
shares the dongle with other calls and waits only for a job.

### Holding the dongle from Python

The function `portwright.lock()` does the same for a script. Inside its `with` block, `portwright.open()` opens the
[[dongle]] at once. Another process fails with `portwright.Locked`, or it waits when it passes `lock_wait` in seconds to
`open()`:

```python
import portwright

with portwright.lock("bench-1", wait=1800):
    pw = portwright.open("bench-1")
    pw.power.off()
```

## Try it: A hardware CI runner

The lab [A hardware CI runner](https://github.com/vhrdtech/portwright/tree/main/labs/ci-runner) builds this bench for a
board of your own, with GitHub Actions and one USB-C cable.
