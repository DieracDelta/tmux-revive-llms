#!/usr/bin/env bash

CURRENT_DIR="$( cd "$( dirname "${BASH_SOURCE[0]}" )" && pwd )"

set_defaults() {
  tmux set-option -gq @revive-save-key "e"
  tmux set-option -gq @revive-restore-key "v"
  tmux set-option -gq @revive-auto-save-interval-minutes "15"
  tmux set-option -gq @revive-auto-restore "on"
  tmux set-option -gq @revive-notify-mode "tmux+log"
  tmux set-option -gq @revive-codex-resume-template 'nix run "github:sadjow/codex-nix" -- resume {id}'
  tmux set-option -gq @revive-claude-resume-template 'nix run "github:sadjow/claude-code-nix" -- resume {id}'
}

bind_keys() {
  local save_key restore_key
  save_key="$(tmux show-option -gqv @revive-save-key)"
  restore_key="$(tmux show-option -gqv @revive-restore-key)"

  tmux bind-key "$save_key" run-shell "$CURRENT_DIR/scripts/save.sh"
  tmux bind-key "$restore_key" run-shell "$CURRENT_DIR/scripts/restore.sh"
}

start_daemon() {
  tmux run-shell -b "$CURRENT_DIR/scripts/daemon.sh"
}

main() {
  set_defaults
  bind_keys
  start_daemon
}

main
