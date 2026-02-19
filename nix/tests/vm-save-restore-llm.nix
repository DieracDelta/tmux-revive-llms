{ pkgs, self, nixpkgs, system, codex-nix, claude-code-nix }:

pkgs.testers.runNixOSTest {
  name = "tmux-revive-vm-save-restore-llm";

  nodes.machine = { ... }: {
    imports = [
      (import ../common-vm-module.nix { inherit self system codex-nix claude-code-nix; })
    ];
  };

  testScript = ''
    start_all()
    machine.wait_for_unit("multi-user.target")

    codex_id = "019c6718-e41e-7623-8c59-830b4e49f289"
    claude_id = "09abaf3b-70ae-4b47-8bdd-5ca02c6657d9"

    machine.succeed("mkdir -p /tmp/revive-state /tmp/revive-config /tmp/work")

    machine.succeed(
      "printf '%s\\n' "
      "'codex_resume_template = \"echo CODRES-{id}\"' "
      "'claude_resume_template = \"echo CLARES-{id}\"' "
      "'notify_mode = \"log\"' "
      "> /tmp/revive-config/config.toml"
    )

    machine.succeed(
      "mkdir -p /root/.codex/sessions/2026/02/18 && "
      "printf '%s\\n' "
      "'{\"timestamp\":\"2026-02-18T12:10:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"019c6718-e41e-7623-8c59-830b4e49f289\",\"timestamp\":\"2026-02-18T12:10:00Z\",\"cwd\":\"/tmp/work\"}}' "
      "> /root/.codex/sessions/2026/02/18/rollout-019c6718-e41e-7623-8c59-830b4e49f289.jsonl"
    )

    machine.succeed(
      "mkdir -p /root/.claude/projects/-work && "
      "printf '%s\\n' "
      "'{\"sessionId\":\"09abaf3b-70ae-4b47-8bdd-5ca02c6657d9\",\"cwd\":\"/tmp/work\",\"timestamp\":\"2026-02-18T12:09:00Z\"}' "
      "> /root/.claude/projects/-work/09abaf3b-70ae-4b47-8bdd-5ca02c6657d9.jsonl"
    )

    machine.succeed("""
      export TMUX_REVIVE_SOCKET=/tmp/revive.sock
      export TMUX_REVIVE_STATE_DIR=/tmp/revive-state
      export TMUX_REVIVE_CONFIG_DIR=/tmp/revive-config

      tmux -f /dev/null -S "$TMUX_REVIVE_SOCKET" kill-server 2>/dev/null || true
      tmux -f /dev/null -S "$TMUX_REVIVE_SOCKET" new-session -d -s demo -n main -c /tmp/work bash
      tmux -f /dev/null -S "$TMUX_REVIVE_SOCKET" split-window -t demo:0 -d -c /tmp/work

      tmux -f /dev/null -S "$TMUX_REVIVE_SOCKET" send-keys -t demo:0.0 'codex' C-m
      tmux -f /dev/null -S "$TMUX_REVIVE_SOCKET" send-keys -t demo:0.1 'claude' C-m

      sleep 1

      tmux-revive save
      test -f /tmp/revive-state/snapshots/last.json
    """)

    machine.succeed("""
      export TMUX_REVIVE_SOCKET=/tmp/revive.sock
      export TMUX_REVIVE_STATE_DIR=/tmp/revive-state
      export TMUX_REVIVE_CONFIG_DIR=/tmp/revive-config

      tmux -f /dev/null -S "$TMUX_REVIVE_SOCKET" kill-server 2>/dev/null || true
      tmux -f /dev/null -S "$TMUX_REVIVE_SOCKET" new-session -d -s bootstrap -n hold 'sleep 99999'

      tmux-revive restore
      sleep 1
    """)

    machine.succeed("tmux -f /dev/null -S /tmp/revive.sock ls | grep -q '^demo:'")
    machine.succeed("test $(tmux -f /dev/null -S /tmp/revive.sock list-panes -t demo:0 | wc -l) -ge 2")

    cod_out = machine.succeed("tmux -f /dev/null -S /tmp/revive.sock capture-pane -p -t demo:0.0 -S -120")
    assert f"CODRES-{codex_id}" in cod_out, cod_out

    cla_out = machine.succeed("tmux -f /dev/null -S /tmp/revive.sock capture-pane -p -t demo:0.1 -S -120")
    assert f"CLARES-{claude_id}" in cla_out, cla_out

    machine.succeed("grep -q 'restore_pane' /tmp/revive-state/logs/*.jsonl")
    machine.succeed(f"grep -q '{codex_id}' /tmp/revive-state/logs/*.jsonl")
    machine.succeed(f"grep -q '{claude_id}' /tmp/revive-state/logs/*.jsonl")
  '';
}
