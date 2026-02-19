#!/usr/bin/env bash

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

revive_bin() {
  if command -v tmux-revive >/dev/null 2>&1; then
    echo "tmux-revive"
    return
  fi

  # Fallback for local development when binary is not yet installed.
  echo "cargo run --manifest-path $PROJECT_DIR/Cargo.toml --"
}
