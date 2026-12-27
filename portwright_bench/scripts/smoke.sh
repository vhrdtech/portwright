#!/usr/bin/env bash
# Smoke test of a board on Portwright's plug: power it with a current limit, record its current for 2 s, and fail
# when Portwright had to cut its power. The first argument is the limit, 1A without one.
set -euo pipefail

trip=${1:-1A}

trap 'pw power off > /dev/null' EXIT
if ! pw power on --trip "$trip" --for 1m > /dev/null; then
    echo "FAIL: the power did not stay on with a limit of $trip" >&2
    exit 1
fi

pw power watch --interval 100ms --count 20 --format jsonl > current.jsonl
echo "recorded $(wc -l < current.jsonl) readings in current.jsonl"
pw power totals

status=$(pw power status --format json)
if ! jq -e '.plug.vbus == "on"' <<< "$status" > /dev/null; then
    echo "FAIL: Portwright cut the power: the board drew more than $trip" >&2
    exit 1
fi
echo "PASS"
