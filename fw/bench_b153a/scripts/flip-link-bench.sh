#!/usr/bin/env bash
# The bench's linker: the release firmware's for an image with a boot page, flip-link alone for one without.
# rustc reads the kind of linker from the file name, so it keeps flip-link in it.
set -euo pipefail
case " $* " in
*" -Tboot_page.x "*) exec "$(dirname "$0")/../../portwright/scripts/flip-link-stamp.sh" "$@" ;;
*) exec flip-link "$@" ;;
esac
