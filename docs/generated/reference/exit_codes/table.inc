| Code | Name | Meaning |
|---|---|---|
| 0 | `success` | The command did what was asked. |
| 1 | `failure` | No more specific category applies: the link to the dongle broke, a file could not be read, or the command ran but the result is not what was asked (VBUS tripped instead of turning on, a memory test found a mismatch). |
| 2 | `bad_args` | The command line is wrong: an unknown command or option, a missing or invalid value. |
| 3 | `no_device` | No dongle matched the selector, or the selector matched more than one dongle. |
| 4 | `device_error` | The dongle answered with an error, its firmware does not implement the item asked for, or it speaks an API this version of `pw` cannot talk to. |
| 5 | `timeout` | The dongle did not answer in time, or what a command waits for (`usb cycle --wait`) did not happen in time. |
| 6 | `locked` | Another job holds the dongle (`device lock`) and did not let go within `--lock-wait`; the message names the holder. |
