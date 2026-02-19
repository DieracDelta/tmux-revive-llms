use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::json;
use serde_json::Value;
use tempfile::TempDir;

fn have_tmux() -> bool {
    Command::new("tmux").arg("-V").output().map(|o| o.status.success()).unwrap_or(false)
}

fn tmux(socket: &Path, args: &[&str]) -> std::process::Output {
    Command::new("tmux")
        .arg("-S")
        .arg(socket)
        .args(args)
        .output()
        .expect("failed to run tmux")
}

#[test]
fn save_and_restore_in_isolated_tmux_server() {
    if !have_tmux() {
        return;
    }

    let temp = TempDir::new().expect("tempdir");
    let socket = temp.path().join("tmux.sock");
    let state_dir = temp.path().join("state");
    let config_dir = temp.path().join("config");

    let _ = tmux(&socket, &["kill-server"]);

    let out = tmux(
        &socket,
        &[
            "new-session",
            "-d",
            "-s",
            "revive_int",
            "-n",
            "main",
            "-c",
            temp.path().to_str().unwrap(),
            "bash",
        ],
    );
    assert!(out.status.success(), "failed to start isolated tmux server");

    assert!(tmux(&socket, &["split-window", "-t", "revive_int:0", "-d"]).status.success());

    assert!(tmux(
        &socket,
        &[
            "set-option",
            "-g",
            "@revive-state-dir",
            state_dir.to_str().unwrap(),
        ],
    )
    .status
    .success());
    assert!(tmux(
        &socket,
        &[
            "set-option",
            "-g",
            "@revive-config-dir",
            config_dir.to_str().unwrap(),
        ],
    )
    .status
    .success());

    let bin = assert_cmd::cargo::cargo_bin!("tmux-revive");
    let save_status = Command::new(&bin)
        .arg("save")
        .env("TMUX_REVIVE_SOCKET", &socket)
        .env("TMUX_REVIVE_STATE_DIR", &state_dir)
        .env("TMUX_REVIVE_CONFIG_DIR", &config_dir)
        .status()
        .expect("run save");
    assert!(save_status.success(), "save command failed");

    let last = state_dir.join("snapshots/last.json");
    assert!(last.exists(), "missing last snapshot");
    let json: Value = serde_json::from_slice(&fs::read(&last).unwrap()).unwrap();
    let pane_count = json["panes"].as_array().map(|a| a.len()).unwrap_or(0);
    assert!(pane_count >= 2, "expected >=2 panes, got {}", pane_count);

    assert!(tmux(&socket, &["kill-server"]).status.success());

    let restore_status = Command::new(&bin)
        .arg("restore")
        .env("TMUX_REVIVE_SOCKET", &socket)
        .env("TMUX_REVIVE_STATE_DIR", &state_dir)
        .env("TMUX_REVIVE_CONFIG_DIR", &config_dir)
        .status()
        .expect("run restore");
    assert!(restore_status.success(), "restore command failed");

    let pane_list = tmux(&socket, &["list-panes", "-t", "revive_int:0", "-F", "#{pane_index}"]);
    assert!(pane_list.status.success(), "list-panes after restore failed");
    let panes = String::from_utf8_lossy(&pane_list.stdout);
    let restored_count = panes.lines().count();
    assert!(restored_count >= 2, "expected >=2 restored panes, got {}", restored_count);

    let _ = tmux(&socket, &["kill-server"]);
}

#[test]
fn restore_dispatches_codex_and_claude_resume_templates() {
    if !have_tmux() {
        return;
    }

    let temp = TempDir::new().expect("tempdir");
    let socket = temp.path().join("tmux.sock");
    let state_dir = temp.path().join("state");
    let config_dir = temp.path().join("config");
    let home_dir = temp.path().join("home");
    let work_dir = temp.path().join("work");

    fs::create_dir_all(state_dir.join("snapshots")).unwrap();
    fs::create_dir_all(&config_dir).unwrap();
    fs::create_dir_all(&home_dir).unwrap();
    fs::create_dir_all(&work_dir).unwrap();

    let codex_id = "019c6718-e41e-7623-8c59-830b4e49f289";
    let claude_id = "09abaf3b-70ae-4b47-8bdd-5ca02c6657d9";

    let codex_sessions = home_dir.join(".codex/sessions/2026/02/18");
    fs::create_dir_all(&codex_sessions).unwrap();
    fs::write(
        codex_sessions.join(format!("rollout-{}.jsonl", codex_id)),
        format!(
            "{{\"timestamp\":\"2026-02-18T12:10:00Z\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"{}\",\"timestamp\":\"2026-02-18T12:10:00Z\",\"cwd\":\"{}\"}}}}\n",
            codex_id,
            work_dir.display()
        ),
    )
    .unwrap();

    let claude_projects = home_dir.join(".claude/projects/-work");
    fs::create_dir_all(&claude_projects).unwrap();
    fs::write(
        claude_projects.join(format!("{}.jsonl", claude_id)),
        format!(
            "{{\"sessionId\":\"{}\",\"cwd\":\"{}\",\"timestamp\":\"2026-02-18T12:09:00Z\"}}\n",
            claude_id,
            work_dir.display()
        ),
    )
    .unwrap();

    let snapshot = json!({
        "version": 1,
        "created_at": "2026-02-18T12:11:00Z",
        "tmux_socket": null,
        "panes": [
            {
                "session_name": "revive_cmd",
                "window_index": 0,
                "window_name": "main",
                "pane_index": 0,
                "pane_id": "%1",
                "pane_title": "codex-pane",
                "cwd": work_dir.to_str().unwrap(),
                "pane_current_command": "codex",
                "pane_full_command": "codex",
                "pane_active": true,
                "history_tail": ""
            },
            {
                "session_name": "revive_cmd",
                "window_index": 0,
                "window_name": "main",
                "pane_index": 1,
                "pane_id": "%2",
                "pane_title": "claude-pane",
                "cwd": work_dir.to_str().unwrap(),
                "pane_current_command": "claude",
                "pane_full_command": "claude",
                "pane_active": false,
                "history_tail": ""
            }
        ],
        "windows": [
            {
                "session_name": "revive_cmd",
                "window_index": 0,
                "window_name": "main",
                "window_layout": "",
                "window_active": true
            }
        ],
        "state": null
    });
    fs::write(
        state_dir.join("snapshots/last.json"),
        serde_json::to_vec_pretty(&snapshot).unwrap(),
    )
    .unwrap();

    let _ = tmux(&socket, &["kill-server"]);
    assert!(tmux(
        &socket,
        &["new-session", "-d", "-s", "bootstrap", "bash"],
    )
    .status
    .success());

    assert!(tmux(
        &socket,
        &["set-option", "-g", "@revive-codex-resume-template", &format!("echo CODRES-{}", "{id}")],
    )
    .status
    .success());
    assert!(tmux(
        &socket,
        &["set-option", "-g", "@revive-claude-resume-template", &format!("echo CLARES-{}", "{id}")],
    )
    .status
    .success());

    let bin = assert_cmd::cargo::cargo_bin!("tmux-revive");
    let restore_status = Command::new(&bin)
        .arg("restore")
        .env("TMUX_REVIVE_SOCKET", &socket)
        .env("TMUX_REVIVE_STATE_DIR", &state_dir)
        .env("TMUX_REVIVE_CONFIG_DIR", &config_dir)
        .env("HOME", &home_dir)
        .status()
        .expect("run restore");
    assert!(restore_status.success(), "restore command failed");

    let pane0 = tmux(
        &socket,
        &["capture-pane", "-p", "-t", "revive_cmd:0.0", "-S", "-80"],
    );
    assert!(pane0.status.success());
    let pane0_text = String::from_utf8_lossy(&pane0.stdout);
    assert!(
        pane0_text.contains(&format!("CODRES-{}", codex_id)),
        "codex pane missing resume output: {}",
        pane0_text
    );

    let pane1 = tmux(
        &socket,
        &["capture-pane", "-p", "-t", "revive_cmd:0.1", "-S", "-80"],
    );
    assert!(pane1.status.success());
    let pane1_text = String::from_utf8_lossy(&pane1.stdout);
    assert!(
        pane1_text.contains(&format!("CLARES-{}", claude_id)),
        "claude pane missing resume output: {}",
        pane1_text
    );

    let _ = tmux(&socket, &["kill-server"]);
}
