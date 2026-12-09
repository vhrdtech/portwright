#!/usr/bin/env bash
# Hot-plug test of the USB device on Portwright's plug: cut its data lines for 1 s, connect them again, and wait until
# the computer lists the device again, a number of rounds. The arguments are the device's VID:PID and the number of
# rounds, 1209:0001 and 100 without them. The board must be powered. Exits with 1 when the device does not come back.
set -euo pipefail

device=${1:-1209:0001}
rounds=${2:-100}

for round in $(seq "$rounds"); do
    if ! back=$(pw usb cycle --off 1s --wait "$device" --timeout 5s); then
        echo "round $round: $device did not come back within 5 s" >&2
        exit 1
    fi
    printf '%3d  %s\n' "$round" "$(tail -n 1 <<< "$back")"
done
echo "$device came back $rounds times"
