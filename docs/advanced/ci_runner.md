---
level: advanced
icon: lucide/server-cog
---

# A continuous integration runner

This page will teach you to put Portwright into a continuous integration job that tests real hardware.

## Keeping jobs off each other's dongle

Two jobs that drive one dongle at the same time spoil each other's measurements: one cuts VBUS while the other reads the meter. The runner PC prevents this with a lock per dongle, kept as a file named after the dongle's serial number in the system's temporary folder. Every user of the PC shares the folder, so a job of one user finds the lock of another. Set `PORTWRIGHT_LOCK_DIR` to keep the lock files elsewhere.

The lock is advisory: `pw` and the Python package ask for it, other programs are not stopped. It covers one PC; a dongle shared over a network is not locked.

### Holding the dongle for a job

`pw device lock` runs a command while the dongle is yours. The `pw` calls and Python scripts the command starts know they run under the lock and carry on.

```sh
pw --device bench-1 device lock -- ./run_power_cut_tests.sh
```

Any other `pw` call on that dongle meanwhile fails at once with exit code 6, `locked`, and names the holder: its command, process, user and how long it has held the dongle. `--lock-wait` waits for the holder to finish instead. It takes a duration and also reads `PORTWRIGHT_LOCK_WAIT`.

```sh
pw --lock-wait 30m --device bench-1 device lock -- ./run_power_cut_tests.sh
```

When the job ends, however it ends, the system releases the lock. A call that only reads, such as `pw power status`, shares the dongle with other calls and waits for a job only.

### Holding it from Python

`portwright.lock()` does the same for a script. Inside the `with` block `portwright.open()` opens the dongle at once; another process fails with `portwright.Locked`, or waits when it passes `lock_wait` (seconds) to `open`.

```python
import portwright

with portwright.lock("bench-1", wait=1800):
    pw = portwright.open("bench-1")
    pw.power.off()
```
