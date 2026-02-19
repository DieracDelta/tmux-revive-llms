use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Utc};
use clap::{Parser, Subcommand};
use directories::BaseDirs;
use regex::Regex;
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

#[derive(Parser, Debug)]
#[command(name = "tmux-revive")]
#[command(about = "Rust replacement for tmux-resurrect + tmux-continuum with LLM-aware restore")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    Save {
        #[arg(long)]
        quiet: bool,
    },
    Restore,
    Daemon {
        #[arg(long)]
        startup_restore: bool,
    },
    Infer {
        #[arg(long)]
        pane: String,
    },
    Doctor,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AppConfig {
    save_key: String,
    restore_key: String,
    auto_save_interval_minutes: u64,
    auto_restore: bool,
    codex_resume_template: String,
    claude_resume_template: String,
    notify_mode: String,
    state_dir: String,
    config_dir: String,
}

impl AppConfig {
    fn load() -> Result<Self> {
        let base = BaseDirs::new().ok_or_else(|| anyhow!("failed to resolve home dirs"))?;
        let default_state_dir = base
            .state_dir()
            .unwrap_or_else(|| base.home_dir())
            .join("tmux-revive-llms");
        let default_config_dir = base.config_dir().join("tmux-revive-llms");

        let mut cfg = Self {
            save_key: tmux_opt("@revive-save-key", "e"),
            restore_key: tmux_opt("@revive-restore-key", "v"),
            auto_save_interval_minutes: tmux_opt("@revive-auto-save-interval-minutes", "15")
                .parse()
                .unwrap_or(15),
            auto_restore: tmux_opt("@revive-auto-restore", "on") == "on",
            codex_resume_template: tmux_opt(
                "@revive-codex-resume-template",
                "nix run \"github:sadjow/codex-nix\" -- resume {id}",
            ),
            claude_resume_template: tmux_opt(
                "@revive-claude-resume-template",
                "nix run \"github:sadjow/claude-code-nix\" -- resume {id}",
            ),
            notify_mode: tmux_opt("@revive-notify-mode", "tmux+log"),
            state_dir: tmux_opt(
                "@revive-state-dir",
                default_state_dir.to_string_lossy().as_ref(),
            ),
            config_dir: tmux_opt(
                "@revive-config-dir",
                default_config_dir.to_string_lossy().as_ref(),
            ),
        };

        // Apply env overrides for path resolution before reading config.toml.
        if let Ok(state_override) = std::env::var("TMUX_REVIVE_STATE_DIR") {
            if !state_override.is_empty() {
                cfg.state_dir = state_override;
            }
        }
        if let Ok(config_override) = std::env::var("TMUX_REVIVE_CONFIG_DIR") {
            if !config_override.is_empty() {
                cfg.config_dir = config_override;
            }
        }

        let config_file = Path::new(&cfg.config_dir).join("config.toml");
        if config_file.exists() {
            let data = fs::read_to_string(&config_file)
                .with_context(|| format!("reading {}", config_file.display()))?;
            let file_cfg: PartialAppConfig = toml::from_str(&data)
                .with_context(|| format!("parsing {}", config_file.display()))?;
            cfg.apply_partial(file_cfg);
        }

        if let Ok(state_override) = std::env::var("TMUX_REVIVE_STATE_DIR") {
            if !state_override.is_empty() {
                cfg.state_dir = state_override;
            }
        }
        if let Ok(config_override) = std::env::var("TMUX_REVIVE_CONFIG_DIR") {
            if !config_override.is_empty() {
                cfg.config_dir = config_override;
            }
        }

        Ok(cfg)
    }

    fn apply_partial(&mut self, partial: PartialAppConfig) {
        if let Some(v) = partial.save_key {
            self.save_key = v;
        }
        if let Some(v) = partial.restore_key {
            self.restore_key = v;
        }
        if let Some(v) = partial.auto_save_interval_minutes {
            self.auto_save_interval_minutes = v;
        }
        if let Some(v) = partial.auto_restore {
            self.auto_restore = v;
        }
        if let Some(v) = partial.codex_resume_template {
            self.codex_resume_template = v;
        }
        if let Some(v) = partial.claude_resume_template {
            self.claude_resume_template = v;
        }
        if let Some(v) = partial.notify_mode {
            self.notify_mode = v;
        }
        if let Some(v) = partial.state_dir {
            self.state_dir = v;
        }
        if let Some(v) = partial.config_dir {
            self.config_dir = v;
        }
    }

    fn snapshots_dir(&self) -> PathBuf {
        Path::new(&self.state_dir).join("snapshots")
    }

    fn logs_dir(&self) -> PathBuf {
        Path::new(&self.state_dir).join("logs")
    }

    fn locks_dir(&self) -> PathBuf {
        Path::new(&self.state_dir).join("locks")
    }

    fn ensure_dirs(&self) -> Result<()> {
        fs::create_dir_all(&self.state_dir)?;
        fs::create_dir_all(self.snapshots_dir())?;
        fs::create_dir_all(self.logs_dir())?;
        fs::create_dir_all(self.locks_dir())?;
        fs::create_dir_all(&self.config_dir)?;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct PartialAppConfig {
    save_key: Option<String>,
    restore_key: Option<String>,
    auto_save_interval_minutes: Option<u64>,
    auto_restore: Option<bool>,
    codex_resume_template: Option<String>,
    claude_resume_template: Option<String>,
    notify_mode: Option<String>,
    state_dir: Option<String>,
    config_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Snapshot {
    version: u32,
    created_at: DateTime<Utc>,
    tmux_socket: Option<String>,
    panes: Vec<PaneSnapshot>,
    windows: Vec<WindowSnapshot>,
    state: Option<StateSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PaneSnapshot {
    session_name: String,
    window_index: u32,
    window_name: String,
    pane_index: u32,
    pane_id: String,
    pane_title: String,
    cwd: String,
    pane_current_command: String,
    pane_full_command: String,
    pane_active: bool,
    history_tail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct WindowSnapshot {
    session_name: String,
    window_index: u32,
    window_name: String,
    window_layout: String,
    window_active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StateSnapshot {
    client_session: String,
    client_last_session: String,
}

#[derive(Debug, Clone)]
struct SessionCandidate {
    tool: ToolKind,
    id: String,
    cwd: String,
    timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolKind {
    Codex,
    Claude,
    Unknown,
}

#[derive(Debug, Clone)]
struct InferenceResult {
    tool: ToolKind,
    resolved_id: Option<String>,
    confidence: String,
    reason: String,
    candidates: Vec<String>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let cfg = AppConfig::load()?;
    cfg.ensure_dirs()?;

    match cli.command {
        Commands::Save { quiet } => save_snapshot(&cfg, quiet),
        Commands::Restore => restore_snapshot(&cfg),
        Commands::Daemon { startup_restore } => run_daemon(&cfg, startup_restore),
        Commands::Infer { pane } => infer_for_pane(&pane),
        Commands::Doctor => doctor(&cfg),
    }
}

fn save_snapshot(cfg: &AppConfig, quiet: bool) -> Result<()> {
    let panes = list_panes()?;
    let windows = list_windows()?;
    let state = list_state().ok();

    let snap = Snapshot {
        version: 1,
        created_at: Utc::now(),
        tmux_socket: std::env::var("TMUX")
            .ok()
            .map(|s| s.split(',').next().unwrap_or_default().to_string()),
        panes,
        windows,
        state,
    };

    let file_name = format!("snapshot-{}.json", snap.created_at.format("%Y%m%dT%H%M%SZ"));
    let snapshot_path = cfg.snapshots_dir().join(file_name);
    let last_path = cfg.snapshots_dir().join("last.json");

    fs::write(&snapshot_path, serde_json::to_vec_pretty(&snap)?)?;
    fs::write(&last_path, serde_json::to_vec_pretty(&snap)?)?;

    log_event(
        cfg,
        "save",
        serde_json::json!({
            "snapshot": snapshot_path,
            "panes": snap.panes.len(),
            "windows": snap.windows.len()
        }),
    )?;

    if !quiet {
        notify(cfg, "tmux-revive: snapshot saved")?;
    }
    Ok(())
}

fn restore_snapshot(cfg: &AppConfig) -> Result<()> {
    let last_path = cfg.snapshots_dir().join("last.json");
    if !last_path.exists() {
        bail!("no snapshot found at {}", last_path.display());
    }

    let snap: Snapshot = serde_json::from_slice(&fs::read(&last_path)?)?;
    let candidates = collect_candidates()?;

    let mut grouped: BTreeMap<(String, u32), Vec<&PaneSnapshot>> = BTreeMap::new();
    for pane in &snap.panes {
        grouped
            .entry((pane.session_name.clone(), pane.window_index))
            .or_default()
            .push(pane);
    }

    for ((session_name, window_index), panes) in grouped {
        let mut sorted = panes;
        sorted.sort_by_key(|p| p.pane_index);

        ensure_session_and_window(&snap, &session_name, window_index, sorted[0])?;
        ensure_pane_count(&session_name, window_index, sorted.len(), &sorted[0].cwd)?;

        for pane in sorted {
            restore_single_pane(cfg, pane, &candidates)?;
        }
    }

    notify(cfg, "tmux-revive: restore complete")?;
    Ok(())
}

fn run_daemon(cfg: &AppConfig, startup_restore: bool) -> Result<()> {
    let lock_path = cfg.locks_dir().join("daemon.lock");
    if lock_path.exists() {
        return Ok(());
    }
    fs::write(&lock_path, std::process::id().to_string())?;

    if startup_restore && cfg.auto_restore {
        let _ = restore_snapshot(cfg);
    }

    loop {
        let _ = save_snapshot(cfg, true);
        thread::sleep(Duration::from_secs(cfg.auto_save_interval_minutes.saturating_mul(60)));
    }
}

fn infer_for_pane(pane_id: &str) -> Result<()> {
    let panes = list_panes()?;
    let pane = panes
        .iter()
        .find(|p| p.pane_id == pane_id)
        .ok_or_else(|| anyhow!("pane not found"))?;

    let candidates = collect_candidates()?;
    let result = infer_session_for_pane(pane, &candidates);
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "pane_id": pane.pane_id,
            "pane_current_command": pane.pane_current_command,
            "pane_full_command": pane.pane_full_command,
            "cwd": pane.cwd,
            "inference": {
                "resolved_id": result.resolved_id,
                "confidence": result.confidence,
                "reason": result.reason,
                "candidates": result.candidates,
            }
        }))?
    );

    Ok(())
}

fn doctor(cfg: &AppConfig) -> Result<()> {
    println!("tmux-revive doctor");
    println!("state_dir: {}", cfg.state_dir);
    println!("config_dir: {}", cfg.config_dir);
    println!("codex_template: {}", cfg.codex_resume_template);
    println!("claude_template: {}", cfg.claude_resume_template);

    let candidates = collect_candidates()?;
    let codex = candidates.iter().filter(|c| c.tool == ToolKind::Codex).count();
    let claude = candidates.iter().filter(|c| c.tool == ToolKind::Claude).count();
    println!("codex_sessions_indexed: {}", codex);
    println!("claude_sessions_indexed: {}", claude);

    Ok(())
}

fn restore_single_pane(cfg: &AppConfig, pane: &PaneSnapshot, candidates: &[SessionCandidate]) -> Result<()> {
    let inference = infer_session_for_pane(pane, candidates);
    let target = format!("{}:{}.{}", pane.session_name, pane.window_index, pane.pane_index);

    let _ = run_tmux(&["select-pane", "-t", &target, "-T", &pane.pane_title]);

    let cmd = match inference.tool {
        ToolKind::Codex | ToolKind::Claude if inference.resolved_id.is_some() => {
            let id = inference.resolved_id.clone().unwrap_or_default();
            match inference.tool {
                ToolKind::Codex => cfg.codex_resume_template.replace("{id}", &id),
                ToolKind::Claude => cfg.claude_resume_template.replace("{id}", &id),
                ToolKind::Unknown => unreachable!(),
            }
        }
        ToolKind::Unknown => normalize_restore_command(pane),
        ToolKind::Codex | ToolKind::Claude => {
            fallback_launch_command(inference.tool, pane)
        }
    };

    let preface = format!("cd {}", shell_escape(&pane.cwd));
    send_keys(&target, &preface)?;
    send_keys(&target, &cmd)?;

    log_event(
        cfg,
        "restore_pane",
        serde_json::json!({
            "pane_id": pane.pane_id,
            "tool": tool_name(inference.tool),
            "resolved_id": inference.resolved_id,
            "confidence": inference.confidence,
            "reason": inference.reason,
            "command": cmd,
        }),
    )?;

    Ok(())
}

fn fallback_launch_command(tool: ToolKind, pane: &PaneSnapshot) -> String {
    let full = pane.pane_full_command.to_lowercase();
    let current = pane.pane_current_command.to_lowercase();
    let history = pane.history_tail.to_lowercase();

    match tool {
        ToolKind::Codex => {
            if full.contains("codex") {
                normalize_llm_command(ToolKind::Codex, &pane.pane_full_command)
            } else if current.contains("codex") {
                normalize_llm_command(ToolKind::Codex, &pane.pane_current_command)
            } else if history.contains("codex") {
                "codex".to_string()
            } else {
                "codex".to_string()
            }
        }
        ToolKind::Claude => {
            if full.contains("claude") || full.contains("ccn") {
                normalize_llm_command(ToolKind::Claude, &pane.pane_full_command)
            } else if current.contains("claude") || current.contains("ccn") {
                normalize_llm_command(ToolKind::Claude, &pane.pane_current_command)
            } else if history.contains("claude") || history.contains("ccn") {
                "claude".to_string()
            } else {
                "claude".to_string()
            }
        }
        ToolKind::Unknown => pane.pane_full_command.clone(),
    }
}

fn normalize_restore_command(pane: &PaneSnapshot) -> String {
    let full = pane.pane_full_command.trim();
    if full.is_empty() {
        return pane.pane_current_command.trim().to_string();
    }

    if let Some(first) = full.split_whitespace().next() {
        if first.starts_with('-') && first.len() > 1 {
            let shell = first.trim_start_matches('-');
            if !shell.is_empty() {
                return shell.to_string();
            }
        }
    }

    full.to_string()
}

fn normalize_llm_command(tool: ToolKind, cmd: &str) -> String {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return tool_name(tool).to_string();
    }

    let first = trimmed.split_whitespace().next().unwrap_or_default();
    let base = first.rsplit('/').next().unwrap_or(first);
    match tool {
        ToolKind::Codex if base == "codex-raw" => "codex".to_string(),
        ToolKind::Claude if base == ".claude-unwrapped" => "claude".to_string(),
        _ => trimmed.to_string(),
    }
}

fn infer_session_for_pane(pane: &PaneSnapshot, candidates: &[SessionCandidate]) -> InferenceResult {
    let tool = detect_tool(pane);
    if tool == ToolKind::Unknown {
        return InferenceResult {
            tool,
            resolved_id: None,
            confidence: "high".into(),
            reason: "non-llm pane".into(),
            candidates: Vec::new(),
        };
    }
    let all_ids: Vec<String> = candidates
        .iter()
        .filter(|c| c.tool == tool)
        .map(|c| c.id.clone())
        .take(5)
        .collect();

    let explicit_id = extract_uuid(&pane.pane_full_command).or_else(|| extract_uuid(&pane.history_tail));
    if let Some(id) = explicit_id {
        return InferenceResult {
            tool,
            resolved_id: Some(id),
            confidence: "high".into(),
            reason: "explicit session id found in pane command/history".into(),
            candidates: all_ids,
        };
    }

    let mut scoped: Vec<&SessionCandidate> = candidates
        .iter()
        .filter(|c| c.tool == tool && normalize_path(&c.cwd) == normalize_path(&pane.cwd))
        .collect();

    if scoped.is_empty() {
        return InferenceResult {
            tool,
            resolved_id: None,
            confidence: "low".into(),
            reason: "no matching sessions for pane cwd".into(),
            candidates: all_ids,
        };
    }

    scoped.sort_by_key(|c| c.timestamp);
    scoped.reverse();

    if scoped.len() == 1 {
        return InferenceResult {
            tool,
            resolved_id: Some(scoped[0].id.clone()),
            confidence: "high".into(),
            reason: "single metadata match for pane cwd".into(),
            candidates: scoped.iter().map(|c| c.id.clone()).collect(),
        };
    }

    let top = scoped[0];
    let second = scoped[1];
    let delta = top.timestamp.signed_duration_since(second.timestamp).num_seconds().abs();
    if delta < 300 {
        return InferenceResult {
            tool,
            resolved_id: None,
            confidence: "low".into(),
            reason: format!(
                "ambiguous cwd matches (top candidates within {} seconds)",
                delta
            ),
            candidates: scoped.iter().map(|c| c.id.clone()).take(5).collect(),
        };
    }

    InferenceResult {
        tool,
        resolved_id: Some(top.id.clone()),
        confidence: "medium".into(),
        reason: "multiple cwd matches; selected newest with clear time gap".into(),
        candidates: scoped.iter().map(|c| c.id.clone()).take(5).collect(),
    }
}

fn collect_candidates() -> Result<Vec<SessionCandidate>> {
    let mut out = Vec::new();
    out.extend(collect_codex_candidates()?);
    out.extend(collect_claude_candidates()?);
    Ok(out)
}

fn collect_codex_candidates() -> Result<Vec<SessionCandidate>> {
    let base = match BaseDirs::new() {
        Some(b) => b.home_dir().join(".codex/sessions"),
        None => return Ok(Vec::new()),
    };

    if !base.exists() {
        return Ok(Vec::new());
    }

    let mut out = Vec::new();
    for entry in WalkDir::new(base).into_iter().filter_map(|e| e.ok()) {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("jsonl") {
            continue;
        }

        let data = match fs::read_to_string(path) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let first = match data.lines().next() {
            Some(v) => v,
            None => continue,
        };
        let value: serde_json::Value = match serde_json::from_str(first) {
            Ok(v) => v,
            Err(_) => continue,
        };

        if value["type"] != "session_meta" {
            continue;
        }

        let id = value["payload"]["id"].as_str().unwrap_or_default().to_string();
        let cwd = value["payload"]["cwd"].as_str().unwrap_or_default().to_string();
        let ts = value["payload"]["timestamp"].as_str().unwrap_or_default();
        let timestamp = parse_ts(ts).unwrap_or_else(Utc::now);

        if id.is_empty() || cwd.is_empty() {
            continue;
        }

        out.push(SessionCandidate {
            tool: ToolKind::Codex,
            id,
            cwd,
            timestamp,
        });
    }

    Ok(out)
}

fn collect_claude_candidates() -> Result<Vec<SessionCandidate>> {
    let base = match BaseDirs::new() {
        Some(b) => b.home_dir().join(".claude/projects"),
        None => return Ok(Vec::new()),
    };

    if !base.exists() {
        return Ok(Vec::new());
    }

    let mut latest: HashMap<String, SessionCandidate> = HashMap::new();

    for entry in WalkDir::new(base).into_iter().filter_map(|e| e.ok()) {
        if !entry.file_type().is_file() {
            continue;
        }
        if entry.path().extension().and_then(|s| s.to_str()) != Some("jsonl") {
            continue;
        }

        let data = match fs::read_to_string(entry.path()) {
            Ok(v) => v,
            Err(_) => continue,
        };

        for line in data.lines().take(50) {
            let value: serde_json::Value = match serde_json::from_str(line) {
                Ok(v) => v,
                Err(_) => continue,
            };

            let id = value["sessionId"].as_str().unwrap_or_default().to_string();
            let cwd = value["cwd"].as_str().unwrap_or_default().to_string();
            let ts = value["timestamp"].as_str().unwrap_or_default();
            let timestamp = parse_ts(ts).unwrap_or_else(Utc::now);

            if id.is_empty() || cwd.is_empty() {
                continue;
            }

            let candidate = SessionCandidate {
                tool: ToolKind::Claude,
                id: id.clone(),
                cwd,
                timestamp,
            };

            match latest.get(&id) {
                Some(existing) if existing.timestamp >= candidate.timestamp => {}
                _ => {
                    latest.insert(id, candidate);
                }
            }
        }
    }

    Ok(latest.into_values().collect())
}

fn ensure_session_and_window(
    snap: &Snapshot,
    session_name: &str,
    window_index: u32,
    first_pane: &PaneSnapshot,
) -> Result<()> {
    if !session_exists(session_name) {
        run_tmux(&[
            "new-session",
            "-d",
            "-s",
            session_name,
            "-c",
            &first_pane.cwd,
        ])?;
    }

    let window_target = format!("{}:{}", session_name, window_index);
    if !window_exists(session_name, window_index) {
        run_tmux(&[
            "new-window",
            "-d",
            "-t",
            &window_target,
            "-c",
            &first_pane.cwd,
            "-n",
            &first_pane.window_name,
        ])?;
    }

    if let Some(w) = snap
        .windows
        .iter()
        .find(|w| w.session_name == session_name && w.window_index == window_index)
    {
        let _ = run_tmux(&["select-layout", "-t", &window_target, &w.window_layout]);
    }

    Ok(())
}

fn ensure_pane_count(session: &str, window: u32, target_count: usize, cwd: &str) -> Result<()> {
    let window_target = format!("{}:{}", session, window);
    let current_count = run_tmux(&["list-panes", "-t", &window_target, "-F", "#{pane_index}"])?
        .lines()
        .count();

    if current_count >= target_count {
        return Ok(());
    }

    for _ in current_count..target_count {
        run_tmux(&["split-window", "-d", "-t", &window_target, "-c", cwd])?;
    }

    Ok(())
}

fn list_panes() -> Result<Vec<PaneSnapshot>> {
    let fmt = [
        "#{session_name}",
        "#{window_index}",
        "#{window_name}",
        "#{pane_index}",
        "#{pane_id}",
        "#{pane_title}",
        "#{pane_current_path}",
        "#{pane_current_command}",
        "#{pane_pid}",
        "#{pane_active}",
    ]
    .join("\t");

    let raw = run_tmux(&["list-panes", "-a", "-F", &fmt])?;
    let mut panes = Vec::new();

    for line in raw.lines() {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 10 {
            continue;
        }

        let pane_pid = cols[8];
        let pane_full_command = pane_full_command(pane_pid).unwrap_or_else(|_| cols[7].to_string());
        let history_tail = capture_history_tail(cols[4]).unwrap_or_default();

        panes.push(PaneSnapshot {
            session_name: cols[0].to_string(),
            window_index: cols[1].parse().unwrap_or(0),
            window_name: cols[2].to_string(),
            pane_index: cols[3].parse().unwrap_or(0),
            pane_id: cols[4].to_string(),
            pane_title: cols[5].to_string(),
            cwd: cols[6].to_string(),
            pane_current_command: cols[7].to_string(),
            pane_full_command,
            pane_active: cols[9] == "1",
            history_tail,
        });
    }

    Ok(panes)
}

fn list_windows() -> Result<Vec<WindowSnapshot>> {
    let fmt = [
        "#{session_name}",
        "#{window_index}",
        "#{window_name}",
        "#{window_layout}",
        "#{window_active}",
    ]
    .join("\t");

    let raw = run_tmux(&["list-windows", "-a", "-F", &fmt])?;
    let mut windows = Vec::new();

    for line in raw.lines() {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 5 {
            continue;
        }

        windows.push(WindowSnapshot {
            session_name: cols[0].to_string(),
            window_index: cols[1].parse().unwrap_or(0),
            window_name: cols[2].to_string(),
            window_layout: cols[3].to_string(),
            window_active: cols[4] == "1",
        });
    }

    Ok(windows)
}

fn list_state() -> Result<StateSnapshot> {
    let fmt = ["#{client_session}", "#{client_last_session}"].join("\t");
    let raw = run_tmux(&["display-message", "-p", &fmt])?;
    let cols: Vec<&str> = raw.trim().split('\t').collect();
    if cols.len() < 2 {
        bail!("state output malformed");
    }

    Ok(StateSnapshot {
        client_session: cols[0].to_string(),
        client_last_session: cols[1].to_string(),
    })
}

fn session_exists(session: &str) -> bool {
    tmux_command()
        .args(["has-session", "-t", session])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn window_exists(session: &str, window: u32) -> bool {
    let target = format!("{}:{}", session, window);
    tmux_command()
        .args(["list-windows", "-t", &target])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn send_keys(target: &str, cmd: &str) -> Result<()> {
    run_tmux(&["send-keys", "-t", target, "--", cmd, "C-m"])?;
    Ok(())
}

fn pane_full_command(pid: &str) -> Result<String> {
    let output = Command::new("ps")
        .args(["-p", pid, "-o", "command="])
        .output()
        .context("running ps")?;

    if !output.status.success() {
        bail!("ps failed for pid {}", pid);
    }

    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn capture_history_tail(pane_id: &str) -> Result<String> {
    run_tmux(&["capture-pane", "-p", "-t", pane_id, "-S", "-60"])
}

fn detect_tool(pane: &PaneSnapshot) -> ToolKind {
    let hay = format!(
        "{}\n{}\n{}",
        pane.pane_current_command, pane.pane_full_command, pane.history_tail
    )
    .to_lowercase();

    if hay.contains("claude") || hay.contains("ccn") {
        ToolKind::Claude
    } else if hay.contains("codex") {
        ToolKind::Codex
    } else {
        ToolKind::Unknown
    }
}

fn extract_uuid(text: &str) -> Option<String> {
    let re = Regex::new(r"[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}")
        .ok()?;
    re.find(text).map(|m| m.as_str().to_string())
}

fn parse_ts(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn normalize_path(path: &str) -> String {
    path.trim_end_matches('/').to_string()
}

fn shell_escape(path: &str) -> String {
    if path.contains(' ') {
        format!("'{}'", path.replace('"', "\\\""))
    } else {
        path.to_string()
    }
}

fn tool_name(tool: ToolKind) -> &'static str {
    match tool {
        ToolKind::Codex => "codex",
        ToolKind::Claude => "claude",
        ToolKind::Unknown => "unknown",
    }
}

fn notify(cfg: &AppConfig, msg: &str) -> Result<()> {
    if cfg.notify_mode.contains("tmux") {
        let _ = run_tmux(&["display-message", msg]);
    }

    if cfg.notify_mode.contains("log") {
        log_event(cfg, "notify", serde_json::json!({ "message": msg }))?;
    }

    Ok(())
}

fn log_event(cfg: &AppConfig, event: &str, payload: serde_json::Value) -> Result<()> {
    let file = cfg
        .logs_dir()
        .join(format!("{}.jsonl", Utc::now().format("%Y-%m-%d")));

    let record = serde_json::json!({
        "ts": Utc::now().to_rfc3339(),
        "event": event,
        "payload": payload,
    });

    let mut content = String::new();
    if file.exists() {
        content = fs::read_to_string(&file).unwrap_or_default();
    }
    content.push_str(&serde_json::to_string(&record)?);
    content.push('\n');
    fs::write(file, content)?;

    Ok(())
}

fn run_tmux(args: &[&str]) -> Result<String> {
    let output = tmux_command()
        .args(args)
        .output()
        .with_context(|| "running tmux command")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        bail!("tmux command failed: {}", stderr);
    }

    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

fn tmux_opt(name: &str, default: &str) -> String {
    let output = tmux_command()
        .args(["show-option", "-gqv", name])
        .output();

    match output {
        Ok(out) if out.status.success() => {
            let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if v.is_empty() {
                default.to_string()
            } else {
                v
            }
        }
        _ => default.to_string(),
    }
}

fn tmux_command() -> Command {
    let mut cmd = Command::new("tmux");
    if let Ok(sock) = std::env::var("TMUX_REVIVE_SOCKET") {
        if !sock.is_empty() {
            cmd.args(["-S", &sock]);
        }
    } else if let Ok(label) = std::env::var("TMUX_REVIVE_LABEL") {
        if !label.is_empty() {
            cmd.args(["-L", &label]);
        }
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_pane(cmd: &str, full: &str, history: &str, cwd: &str) -> PaneSnapshot {
        PaneSnapshot {
            session_name: "s".into(),
            window_index: 1,
            window_name: "w".into(),
            pane_index: 0,
            pane_id: "%1".into(),
            pane_title: "t".into(),
            cwd: cwd.into(),
            pane_current_command: cmd.into(),
            pane_full_command: full.into(),
            pane_active: true,
            history_tail: history.into(),
        }
    }

    fn mk_candidate(tool: ToolKind, id: &str, cwd: &str, ts: &str) -> SessionCandidate {
        SessionCandidate {
            tool,
            id: id.into(),
            cwd: cwd.into(),
            timestamp: parse_ts(ts).unwrap(),
        }
    }

    #[test]
    fn infers_explicit_id_from_command() {
        let id = "09abaf3b-70ae-4b47-8bdd-5ca02c6657d9";
        let pane = mk_pane("claude", &format!("claude -r {}", id), "", "/repo");
        let res = infer_session_for_pane(&pane, &[]);
        assert_eq!(res.resolved_id.as_deref(), Some(id));
        assert_eq!(res.confidence, "high");
    }

    #[test]
    fn skips_ambiguous_close_candidates() {
        let pane = mk_pane("codex", "codex", "", "/repo");
        let candidates = vec![
            mk_candidate(
                ToolKind::Codex,
                "019c6718-e41e-7623-8c59-830b4e49f289",
                "/repo",
                "2026-02-18T10:00:00Z",
            ),
            mk_candidate(
                ToolKind::Codex,
                "019c6731-bb2d-7003-a538-56e1818f4054",
                "/repo",
                "2026-02-18T10:03:00Z",
            ),
        ];

        let res = infer_session_for_pane(&pane, &candidates);
        assert!(res.resolved_id.is_none());
        assert_eq!(res.confidence, "low");
        assert!(res.reason.contains("ambiguous"));
    }

    #[test]
    fn chooses_newest_when_gap_is_clear() {
        let pane = mk_pane("codex", "codex", "", "/repo");
        let candidates = vec![
            mk_candidate(
                ToolKind::Codex,
                "019c6718-e41e-7623-8c59-830b4e49f289",
                "/repo",
                "2026-02-18T10:00:00Z",
            ),
            mk_candidate(
                ToolKind::Codex,
                "019c6731-bb2d-7003-a538-56e1818f4054",
                "/repo",
                "2026-02-18T10:20:00Z",
            ),
        ];

        let res = infer_session_for_pane(&pane, &candidates);
        assert_eq!(
            res.resolved_id.as_deref(),
            Some("019c6731-bb2d-7003-a538-56e1818f4054")
        );
        assert_eq!(res.confidence, "medium");
    }

    #[test]
    fn fallback_launches_codex_when_id_missing() {
        let pane = mk_pane("bash", "bash", "previous command: codex", "/repo");
        let cmd = fallback_launch_command(ToolKind::Codex, &pane);
        assert_eq!(cmd, "codex");
    }

    #[test]
    fn fallback_launches_claude_when_id_missing() {
        let pane = mk_pane("bash", "bash", "ran claude before detach", "/repo");
        let cmd = fallback_launch_command(ToolKind::Claude, &pane);
        assert_eq!(cmd, "claude");
    }

    #[test]
    fn normalizes_login_shell_argv_for_unknown_pane() {
        let pane = mk_pane("fish", "-fish", "", "/repo");
        let cmd = normalize_restore_command(&pane);
        assert_eq!(cmd, "fish");
    }

    #[test]
    fn uses_current_command_when_full_command_empty() {
        let pane = mk_pane("bash", "", "", "/repo");
        let cmd = normalize_restore_command(&pane);
        assert_eq!(cmd, "bash");
    }

    #[test]
    fn normalizes_codex_raw_binary_to_codex_command() {
        let pane = mk_pane("codex-raw", "codex-raw", "", "/repo");
        let cmd = fallback_launch_command(ToolKind::Codex, &pane);
        assert_eq!(cmd, "codex");
    }

    #[test]
    fn normalizes_claude_unwrapped_binary_to_claude_command() {
        let pane = mk_pane(".claude-unwrapped", ".claude-unwrapped", "", "/repo");
        let cmd = fallback_launch_command(ToolKind::Claude, &pane);
        assert_eq!(cmd, "claude");
    }
}
