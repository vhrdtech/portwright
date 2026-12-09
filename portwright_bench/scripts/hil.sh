#!/usr/bin/env bash
# Hardware check of the board on Portwright's plug, for a continuous integration job: power it up from off, record
# its current for 3 s, and compare its peak and idle current with limits. The arguments are the limits in mA, 800
# and 50 without them. Exits with 1 when a check fails.
set -euo pipefail

peak_max_ma=${1:-800}
idle_max_ma=${2:-50}

pw power off > /dev/null
pw power totals --reset > /dev/null
pw power on --trip 1A > /dev/null
trap 'pw power off > /dev/null' EXIT

pw power watch --interval 100ms --count 30 --format jsonl > current.jsonl
pw power totals --format json > totals.json
status=$(pw power status --format json)

peak_ma=$(jq '.peak_current_ma' totals.json)
# the board is idle after its first 2 s: the mean of the readings from then on
idle_ma=$(jq -s '[.[] | select(.t_s >= 2) | .current_ma] | add / length' current.jsonl)

failed=0
check() { # NAME VALUE MAX
    if jq -en "$2 <= $3" > /dev/null; then verdict=ok; else verdict=FAIL; failed=1; fi
    printf '%-4s  %-4s %6.1f mA, at most %s mA\n' "$verdict" "$1" "$2" "$3"
}
check peak "$peak_ma" "$peak_max_ma"
check idle "$idle_ma" "$idle_max_ma"

if ! jq -e '.plug.vbus == "on"' <<< "$status" > /dev/null; then
    echo "FAIL  Portwright cut the power" >&2
    failed=1
fi
[ "$failed" -eq 0 ] && echo PASS || echo FAIL
exit "$failed"
