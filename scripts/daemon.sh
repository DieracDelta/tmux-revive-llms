#!/usr/bin/env bash
set -euo pipefail

source "$(cd "$(dirname "$0")" && pwd)/common.sh"

cmd="$(revive_bin)"
# shellcheck disable=SC2086
$cmd daemon --startup-restore "$@"
