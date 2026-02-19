# tmux-revive-llms

Rust replacement for `tmux-resurrect` and `tmux-continuum` with Claude/Codex session resume by ID.

## Features

- `save` / `restore` tmux topology and pane process intent.
- `daemon` autosave loop with startup restore.
- Claude/Codex session-ID inference from local metadata:
  - `~/.codex/sessions/**/*.jsonl`
  - `~/.claude/projects/**/*.jsonl`
- Ambiguous matches are skipped with tmux + JSONL notifications.
- Configurable resume command templates for Claude/Codex.

## Nix Flake

This repo ships a flake using the oxalica Rust overlay and a `forAllSystems` output pattern.

### Build

```bash
nix build .#tmux-revive
```

### Run

```bash
nix run .#tmux-revive -- --help
```

### Dev shell

```bash
nix develop
```

## VM Tests

Automated NixOS VM check:

```bash
nix build .#checks.x86_64-linux.vm-save-restore-llm
```

Interactive SSH-able VM:

```bash
nix run .#dev-vm
ssh -p 2222 root@localhost
```

Manual VM walkthrough is in `nix/README-vm.md`.

## Tmux Plugin Shim

Source `revive.tmux` from tmux config (or package it as a tmux plugin). It binds:

- save key: `@revive-save-key` (default `e`)
- restore key: `@revive-restore-key` (default `v`)

and starts the autosave daemon.

### Example tmux options

```tmux
set -g @revive-save-key 'e'
set -g @revive-restore-key 'v'
set -g @revive-auto-restore 'on'
set -g @revive-auto-save-interval-minutes '15'
set -g @revive-codex-resume-template 'nix run "github:sadjow/codex-nix" -- resume {id}'
set -g @revive-claude-resume-template 'nix run "github:sadjow/claude-code-nix" -- resume {id}'
set -g @revive-notify-mode 'tmux+log'
```

## Runtime Paths

Defaults:

- config: `~/.config/tmux-revive-llms/config.toml`
- state: `~/.local/state/tmux-revive-llms`

Override via tmux options:

- `@revive-config-dir`
- `@revive-state-dir`

## Commands

```bash
tmux-revive save [--quiet]
tmux-revive restore
tmux-revive daemon --startup-restore
tmux-revive infer --pane %3
tmux-revive doctor
```
