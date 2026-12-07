//! Local Cursor Agent CLI (`agent`) and Claude Code (`claude`) sidecars.
//! Uses subscription login on the machine; Otto1890 Flow owns tool execution.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;
use tokio::time::timeout;
use tracing::warn;

const CLI_TIMEOUT: Duration = Duration::from_secs(180);
const STATUS_TIMEOUT: Duration = Duration::from_secs(20);
const LOGIN_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CliKind {
    Cursor,
    Claude,
}

impl CliKind {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "cursor" => Some(Self::Cursor),
            "claude" | "anthropic" => Some(Self::Claude),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cursor => "cursor",
            Self::Claude => "claude",
        }
    }

    pub fn binary_name(self) -> &'static str {
        match self {
            Self::Cursor => "agent",
            Self::Claude => "claude",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Cursor => "Cursor Agent CLI",
            Self::Claude => "Claude Code",
        }
    }

    pub fn install_hint(self) -> &'static str {
        match self {
            Self::Cursor => {
                "Install Cursor Agent CLI (Windows: irm 'https://cursor.com/install?win32=true' | iex), then run `agent login` and confirm with `agent status`."
            }
            Self::Claude => {
                "Install Claude Code (`claude`), then sign in with your Claude Pro/Max account (`claude` / login)."
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct CliStatus {
    pub kind: CliKind,
    pub installed: bool,
    pub binary: String,
    pub version: Option<String>,
    pub authenticated: bool,
    pub detail: String,
}

impl CliStatus {
    pub fn to_json(&self) -> Value {
        json!({
            "provider": self.kind.as_str(),
            "installed": self.installed,
            "binary": self.binary,
            "version": self.version,
            "authenticated": self.authenticated,
            "detail": self.detail,
            "installHint": self.kind.install_hint(),
        })
    }
}

#[derive(Clone, Debug)]
pub enum CliRoundResult {
    Message(String),
    ToolCalls(Vec<CliToolCall>),
}

#[derive(Clone, Debug)]
pub struct CliToolCall {
    pub name: String,
    pub arguments: Value,
}

/// How we invoke a local CLI. On Windows, Cursor's `agent.cmd` must be unwrapped to
/// `node.exe` + `index.js` — CreateProcess cannot pass multi-line / quoted prompts through
/// batch files (`batch file arguments are invalid`).
#[derive(Clone, Debug)]
struct CliLaunch {
    /// Path shown in status UI (e.g. `agent.cmd`).
    display: String,
    /// Executable actually spawned.
    program: String,
    /// Args inserted before user/CLI args (e.g. path to `index.js`).
    prefix_args: Vec<String>,
}

/// Resolve `agent` / `claude` on PATH (Windows: also try `.cmd` / `.exe`).
#[allow(dead_code)] // public helper for diagnostics / future callers
pub fn resolve_binary(kind: CliKind) -> Option<String> {
    resolve_launch(kind).map(|l| l.display)
}

fn resolve_launch(kind: CliKind) -> Option<CliLaunch> {
    let name = kind.binary_name();
    let mut candidates: Vec<String> = vec![name.to_string()];
    #[cfg(windows)]
    {
        for ext in [".cmd", ".exe", ".bat"] {
            candidates.push(format!("{name}{ext}"));
        }
    }

    let mut found: Option<String> = None;
    for candidate in &candidates {
        if which_ok(candidate) {
            found = Some(candidate.clone());
            break;
        }
    }
    let display = found?;

    #[cfg(windows)]
    if kind == CliKind::Cursor {
        if let Some((program, prefix_args)) = resolve_cursor_node_launch(&display) {
            return Some(CliLaunch {
                display,
                program,
                prefix_args,
            });
        }
    }

    Some(CliLaunch {
        display: display.clone(),
        program: display,
        prefix_args: Vec::new(),
    })
}

fn which_ok(bin: &str) -> bool {
    std::process::Command::new(bin)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let direct = dir.join(name);
        if direct.is_file() {
            return Some(direct);
        }
        #[cfg(windows)]
        {
            let lower = name.to_ascii_lowercase();
            if !(lower.ends_with(".cmd")
                || lower.ends_with(".exe")
                || lower.ends_with(".bat")
                || lower.ends_with(".ps1"))
            {
                for ext in [".cmd", ".exe", ".bat"] {
                    let candidate = dir.join(format!("{name}{ext}"));
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }
    }
    None
}

/// Mirror `cursor-agent.ps1`: prefer `node.exe` + `index.js` next to the shim, else latest
/// `versions/<ver>/`.
#[cfg(windows)]
fn resolve_cursor_node_launch(display_bin: &str) -> Option<(String, Vec<String>)> {
    let shim = find_on_path(display_bin).or_else(|| find_on_path("agent"))?;
    let script_dir = shim.parent()?;

    if let Some(pair) = cursor_node_pair(script_dir) {
        return Some(pair);
    }

    let versions_dir = script_dir.join("versions");
    let version = latest_cursor_version_dir(&versions_dir)?;
    cursor_node_pair(&version)
}

#[cfg(windows)]
fn cursor_node_pair(dir: &Path) -> Option<(String, Vec<String>)> {
    let node = dir.join("node.exe");
    let index = dir.join("index.js");
    if node.is_file() && index.is_file() {
        Some((
            node.to_string_lossy().into_owned(),
            vec![index.to_string_lossy().into_owned()],
        ))
    } else {
        None
    }
}

#[cfg(windows)]
fn latest_cursor_version_dir(versions_dir: &Path) -> Option<PathBuf> {
    if !versions_dir.is_dir() {
        return None;
    }
    let mut best: Option<(u64, PathBuf)> = None;
    let rd = std::fs::read_dir(versions_dir).ok()?;
    for entry in rd.flatten() {
        if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        // YYYY.MM.DD-commit or YYYY.MM.DD-HH-MM-SS-commit
        let date_part = name.split('-').next()?;
        let mut parts = date_part.split('.');
        let y: u64 = parts.next()?.parse().ok()?;
        let m: u64 = parts.next()?.parse().ok()?;
        let d: u64 = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            continue;
        }
        let key = y * 10_000 + m * 100 + d;
        match &best {
            Some((prev, _)) if *prev >= key => {}
            _ => best = Some((key, entry.path())),
        }
    }
    best.map(|(_, p)| p)
}

fn base_command(launch: &CliLaunch) -> Command {
    let mut cmd = Command::new(&launch.program);
    if !launch.prefix_args.is_empty() {
        cmd.args(&launch.prefix_args);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // Avoid inheriting interactive TTY assumptions on Windows.
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn apply_auth_env(cmd: &mut Command, kind: CliKind, optional_token: Option<&str>) {
    // Start from a cleaned env map so we can strip API keys that would bill separately.
    let mut env: HashMap<String, String> = std::env::vars().collect();
    match kind {
        CliKind::Cursor => {
            if let Some(tok) = optional_token.map(str::trim).filter(|s| !s.is_empty()) {
                env.insert("CURSOR_API_KEY".into(), tok.to_string());
            }
        }
        CliKind::Claude => {
            // Prefer subscription login / OAuth token — never force Anthropic Console API billing.
            env.remove("ANTHROPIC_API_KEY");
            env.remove("ANTHROPIC_AUTH_TOKEN");
            if let Some(tok) = optional_token.map(str::trim).filter(|s| !s.is_empty()) {
                env.insert("CLAUDE_CODE_OAUTH_TOKEN".into(), tok.to_string());
            }
        }
    }
    apply_system_ca_env(&mut env);
    cmd.env_clear();
    for (k, v) in env {
        cmd.env(k, v);
    }
}

/// Node-based CLIs ignore the Windows trust store, so TLS inspection proxies fail with
/// "self-signed certificate in certificate chain" unless we hand them the OS roots.
fn apply_system_ca_env(env: &mut HashMap<String, String>) {
    env.entry("NODE_USE_SYSTEM_CA".into())
        .or_insert_with(|| "1".into());
    if !env.contains_key("NODE_EXTRA_CA_CERTS") {
        if let Some(path) = botflow_storage::native_ca_bundle() {
            env.insert(
                "NODE_EXTRA_CA_CERTS".into(),
                path.display().to_string(),
            );
        }
    }
}

fn apply_system_ca_cmd(cmd: &mut Command) {
    let mut env: HashMap<String, String> = std::env::vars()
        .filter(|(k, _)| k == "NODE_EXTRA_CA_CERTS" || k == "NODE_USE_SYSTEM_CA")
        .collect();
    apply_system_ca_env(&mut env);
    cmd.envs(env);
}

async fn run_capture(
    mut cmd: Command,
    wait: Duration,
) -> Result<(i32, String, String)> {
    let child = cmd
        .spawn()
        .map_err(|e| anyhow!("failed to start CLI: {e}"))?;
    let output = timeout(wait, child.wait_with_output())
        .await
        .map_err(|_| anyhow!("CLI timed out after {}s", wait.as_secs()))?
        .map_err(|e| anyhow!("CLI failed: {e}"))?;
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    Ok((code, stdout, stderr))
}

pub async fn cli_status(kind: CliKind, optional_token: Option<&str>) -> CliStatus {
    let Some(launch) = resolve_launch(kind) else {
        return CliStatus {
            kind,
            installed: false,
            binary: kind.binary_name().into(),
            version: None,
            authenticated: false,
            detail: format!(
                "{} (`{}`) was not found on PATH. {}",
                kind.display_name(),
                kind.binary_name(),
                kind.install_hint()
            ),
        };
    };

    let mut ver_cmd = base_command(&launch);
    apply_auth_env(&mut ver_cmd, kind, optional_token);
    ver_cmd.arg("--version");
    let version = match run_capture(ver_cmd, STATUS_TIMEOUT).await {
        Ok((0, out, err)) => {
            let t = out.trim();
            if t.is_empty() {
                Some(err.lines().next().unwrap_or("").trim().to_string())
            } else {
                Some(t.lines().next().unwrap_or(t).trim().to_string())
            }
        }
        Ok((_, out, err)) => {
            let combined = format!("{out}{err}");
            if combined.trim().is_empty() {
                None
            } else {
                Some(combined.lines().next().unwrap_or("").trim().to_string())
            }
        }
        Err(e) => {
            return CliStatus {
                kind,
                installed: true,
                binary: launch.display.clone(),
                version: None,
                authenticated: false,
                detail: format!("Found `{}` but --version failed: {e}", launch.display),
            };
        }
    };

    let (authenticated, detail) = match kind {
        CliKind::Cursor => probe_cursor_auth(&launch, optional_token).await,
        CliKind::Claude => probe_claude_auth(&launch, optional_token).await,
    };

    CliStatus {
        kind,
        installed: true,
        binary: launch.display,
        version,
        authenticated,
        detail,
    }
}

async fn probe_cursor_auth(launch: &CliLaunch, optional_token: Option<&str>) -> (bool, String) {
    let mut cmd = base_command(launch);
    apply_auth_env(&mut cmd, CliKind::Cursor, optional_token);
    cmd.arg("status");
    match run_capture(cmd, STATUS_TIMEOUT).await {
        Ok((code, out, err)) => {
            let text = format!("{out}\n{err}").to_ascii_lowercase();
            let ok = code == 0
                && !text.contains("not authenticated")
                && !text.contains("not logged")
                && !text.contains("please log in")
                && !text.contains("login required");
            if ok {
                let summary = out
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                    .unwrap_or("Authenticated with Cursor.")
                    .to_string();
                (true, summary)
            } else {
                (
                    false,
                    "Cursor CLI is not logged in. In a terminal run `agent login`, complete browser sign-in, then `agent status` and Refresh status here."
                        .into(),
                )
            }
        }
        Err(e) => (false, format!("Could not check Cursor auth: {e}")),
    }
}

async fn probe_claude_auth(launch: &CliLaunch, optional_token: Option<&str>) -> (bool, String) {
    // A tiny print call is the most reliable non-interactive auth probe.
    let mut cmd = base_command(launch);
    apply_auth_env(&mut cmd, CliKind::Claude, optional_token);
    cmd.args([
        "-p",
        "--output-format",
        "text",
        "Reply with exactly: ok",
    ]);
    match run_capture(cmd, STATUS_TIMEOUT).await {
        Ok((0, out, err)) => {
            let combined = format!("{out}\n{err}").to_ascii_lowercase();
            if combined.contains("not logged")
                || combined.contains("please log")
                || combined.contains("authentication")
                    && (combined.contains("required") || combined.contains("failed"))
                || combined.contains("unauthorized")
            {
                (
                    false,
                    "Claude Code is not signed in. Click Sign in or run `claude` and complete login."
                        .into(),
                )
            } else {
                (true, "Authenticated with Claude Code (subscription).".into())
            }
        }
        Ok((_, out, err)) => {
            let combined = format!("{out}\n{err}");
            let lower = combined.to_ascii_lowercase();
            if lower.contains("login") || lower.contains("auth") || lower.contains("api key") {
                (
                    false,
                    "Claude Code is not signed in. Click Sign in or run `claude` and complete login."
                        .into(),
                )
            } else {
                (
                    false,
                    format!(
                        "Claude Code probe failed: {}",
                        combined.lines().next().unwrap_or("unknown error")
                    ),
                )
            }
        }
        Err(e) => (false, format!("Could not check Claude auth: {e}")),
    }
}

/// Best-effort: start interactive login (browser). Returns immediately with instructions.
pub async fn start_cli_login(kind: CliKind) -> Result<Value> {
    let launch = resolve_launch(kind).ok_or_else(|| {
        anyhow!(
            "{} not found on PATH. {}",
            kind.display_name(),
            kind.install_hint()
        )
    })?;

    match kind {
        CliKind::Cursor => {
            // Prefer detaching so the browser flow can complete outside Otto1890 Flow.
            let mut cmd = Command::new(&launch.program);
            if !launch.prefix_args.is_empty() {
                cmd.args(&launch.prefix_args);
            }
            apply_system_ca_cmd(&mut cmd);
            cmd.arg("login")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            #[cfg(windows)]
            {
                const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
                cmd.creation_flags(CREATE_NEW_CONSOLE);
            }
            match cmd.spawn() {
                Ok(_) => Ok(json!({
                    "ok": true,
                    "provider": kind.as_str(),
                    "message": "Started `agent login`. Complete browser sign-in, run `agent status` in a terminal to confirm, then Refresh status here.",
                })),
                Err(e) => Ok(json!({
                    "ok": false,
                    "provider": kind.as_str(),
                    "message": format!(
                        "Could not start login automatically ({e}). Run `agent login` in a terminal."
                    ),
                })),
            }
        }
        CliKind::Claude => {
            // Claude login is interactive TUI — guide the user rather than hanging the server.
            let _ = timeout(LOGIN_TIMEOUT, async {
                let mut cmd = Command::new(&launch.program);
                if !launch.prefix_args.is_empty() {
                    cmd.args(&launch.prefix_args);
                }
                cmd.arg("--help")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                let _ = cmd.status().await;
            })
            .await;
            Ok(json!({
                "ok": true,
                "provider": kind.as_str(),
                "message": "Open a terminal and run `claude` (or `claude auth login` if available), complete browser sign-in, then Refresh status in Otto1890 Flow.",
            }))
        }
    }
}

pub async fn list_cli_models(kind: CliKind, optional_token: Option<&str>) -> Result<Vec<String>> {
    let launch = resolve_launch(kind).ok_or_else(|| {
        anyhow!(
            "{} not found on PATH. {}",
            kind.display_name(),
            kind.install_hint()
        )
    })?;

    let mut models = match kind {
        CliKind::Cursor => {
            let mut cmd = base_command(&launch);
            apply_auth_env(&mut cmd, kind, optional_token);
            cmd.arg("models");
            let (code, out, err) = run_capture(cmd, STATUS_TIMEOUT).await?;
            if code != 0 {
                // Fallback flag used by some builds.
                let mut cmd2 = base_command(&launch);
                apply_auth_env(&mut cmd2, kind, optional_token);
                cmd2.arg("--list-models");
                let (code2, out2, err2) = run_capture(cmd2, STATUS_TIMEOUT).await?;
                if code2 != 0 {
                    return Err(anyhow!(
                        "Could not list Cursor models: {}",
                        first_line(&err2)
                            .or_else(|| first_line(&err))
                            .unwrap_or_else(|| "unknown error".into())
                    ));
                }
                parse_model_lines(&out2)
            } else {
                parse_model_lines(&out)
            }
        }
        CliKind::Claude => {
            // Claude Code does not always expose a stable models list; provide sensible defaults
            // and merge any lines that look like model ids from `claude --help` / print.
            let defaults = vec![
                "claude-sonnet-4-5".into(),
                "claude-opus-4-5".into(),
                "claude-haiku-4-5".into(),
                "sonnet".into(),
                "opus".into(),
                "haiku".into(),
            ];
            let mut cmd = base_command(&launch);
            apply_auth_env(&mut cmd, kind, optional_token);
            cmd.args(["-p", "--help"]);
            if let Ok((0, out, err)) = run_capture(cmd, STATUS_TIMEOUT).await {
                let mut extra = parse_model_lines(&format!("{out}\n{err}"));
                let mut all = defaults;
                for m in extra.drain(..) {
                    if !all.iter().any(|x| x == &m) {
                        all.push(m);
                    }
                }
                all
            } else {
                defaults
            }
        }
    };

    models.sort();
    models.dedup();
    if models.is_empty() {
        models.push(match kind {
            CliKind::Cursor => "auto".into(),
            CliKind::Claude => "sonnet".into(),
        });
    }
    Ok(models)
}

fn first_line(s: &str) -> Option<String> {
    s.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|s| s.to_string())
}

fn parse_model_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        // Skip help/noise lines.
        let lower = t.to_ascii_lowercase();
        if lower.contains("usage:")
            || lower.contains("options:")
            || lower.contains("commands:")
            || lower.starts_with('-') && t.len() < 4
        {
            continue;
        }
        // Take first token that looks like a model id.
        let token = t
            .split_whitespace()
            .next()
            .unwrap_or(t)
            .trim_matches(|c: char| c == ',' || c == '"' || c == '\'')
            .to_string();
        if token.len() < 2 || token.len() > 80 {
            continue;
        }
        if token.chars().all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c)) {
            out.push(token);
        }
    }
    out
}

fn protocol_system_suffix(tools_json: &Value) -> String {
    format!(
        r#"

## Otto1890 Flow response protocol (required)
You are running as a headless sidecar. Do NOT edit files or run shell commands yourself.
Otto1890 Flow will execute tools. Reply with ONE JSON object only (no markdown fences), either:

1) Final answer:
{{"type":"message","content":"your reply to the user"}}

2) Tool calls (one or more):
{{"type":"tool_calls","calls":[{{"name":"get_workflow","arguments":{{}}}}]}}

Available tools (OpenAI-style definitions):
{tools}

After tool results are returned in a follow-up message, continue until you can send a final message."#
    , tools = tools_json)
}

/// The prompt is passed as a single command-line argument. Windows rejects command lines over
/// 32,767 UTF-16 units ("The filename or extension is too long", os error 206), so keep a margin
/// for the program path, flags and quote escaping.
const MAX_CMDLINE_PROMPT: usize = 29_000;
/// A single transcript entry (e.g. a big node schema or query result) never gets more than this.
const MAX_ENTRY_CHARS: usize = 6_000;

/// Length the prompt will occupy on a Windows command line: every `"` is escaped as `\"`
/// and a backslash may need doubling, so count those twice.
fn cmdline_len(s: &str) -> usize {
    s.chars()
        .map(|c| if c == '"' || c == '\\' { 2 } else { 1 })
        .sum()
}

fn truncate_entry(content: &str, max_chars: usize) -> String {
    if content.chars().count() <= max_chars {
        return content.to_string();
    }
    let kept: String = content.chars().take(max_chars).collect();
    format!(
        "{kept}\n…[truncated {} characters to fit the CLI prompt limit]",
        content.chars().count() - max_chars
    )
}

/// Build the prompt for one CLI round (system + transcript + protocol).
///
/// The transcript is trimmed to fit [`MAX_CMDLINE_PROMPT`]: oversized entries are truncated and
/// the oldest turns are dropped first, always keeping the most recent one.
pub fn build_round_prompt(
    system: &str,
    history: &[(String, String)],
    tools_json: &Value,
) -> String {
    let head = format!("{system}{}\n\n## Conversation\n", protocol_system_suffix(tools_json));
    let tail =
        "Respond now with a single JSON object as specified in the Otto1890 Flow response protocol.\n";
    let omitted_note = "[earlier conversation omitted to fit the CLI prompt limit]\n\n";

    let blocks: Vec<String> = history
        .iter()
        .map(|(role, content)| {
            format!("### {role}\n{}\n\n", truncate_entry(content, MAX_ENTRY_CHARS))
        })
        .collect();

    let fixed = cmdline_len(&head) + cmdline_len(tail) + cmdline_len(omitted_note);
    let mut budget = MAX_CMDLINE_PROMPT.saturating_sub(fixed);

    // Newest first; the latest block is always kept (shrunk if it alone is too big).
    let mut kept: Vec<String> = Vec::new();
    let mut dropped = false;
    for (i, block) in blocks.iter().enumerate().rev() {
        let len = cmdline_len(block);
        if len <= budget {
            budget -= len;
            kept.push(block.clone());
        } else if kept.is_empty() {
            let shrunk = truncate_entry(block, (budget / 2).max(500));
            kept.push(shrunk);
            dropped = i > 0;
            break;
        } else {
            dropped = true;
            break;
        }
    }
    kept.reverse();

    let mut prompt = head;
    if dropped {
        prompt.push_str(omitted_note);
    }
    for b in &kept {
        prompt.push_str(b);
    }
    prompt.push_str(tail);
    prompt
}

pub async fn complete_round(
    kind: CliKind,
    model: &str,
    prompt: &str,
    optional_token: Option<&str>,
) -> Result<CliRoundResult> {
    let launch = resolve_launch(kind).ok_or_else(|| {
        anyhow!(
            "{} not found on PATH. {}",
            kind.display_name(),
            kind.install_hint()
        )
    })?;

    let mut cmd = base_command(&launch);
    apply_auth_env(&mut cmd, kind, optional_token);

    match kind {
        CliKind::Cursor => {
            cmd.arg("-p");
            cmd.arg("--mode");
            cmd.arg("ask");
            cmd.arg("--output-format");
            cmd.arg("text");
            // Headless: never block on the interactive workspace-trust TUI.
            cmd.arg("--trust");
            if !model.trim().is_empty() && model != "auto" {
                cmd.arg("--model");
                cmd.arg(model);
            }
            cmd.arg(prompt);
        }
        CliKind::Claude => {
            // Headless print; prompt instructs the model not to mutate files — Otto1890 Flow owns tools.
            cmd.arg("-p");
            cmd.arg("--output-format");
            cmd.arg("text");
            if !model.trim().is_empty() {
                cmd.arg("--model");
                cmd.arg(model);
            }
            cmd.arg(prompt);
        }
    }

    let (code, stdout, stderr) = run_capture(cmd, CLI_TIMEOUT).await?;
    if code != 0 {
        let err = first_line(&stderr)
            .or_else(|| first_line(&stdout))
            .unwrap_or_else(|| format!("{} exited with code {code}", kind.display_name()));
        let lower = err.to_ascii_lowercase();
        if lower.contains("not authenticated")
            || lower.contains("not logged")
            || lower.contains("login")
            || lower.contains("unauthorized")
        {
            return Err(anyhow!(
                "{} is not authenticated. {}",
                kind.display_name(),
                kind.install_hint()
            ));
        }
        if lower.contains("certificate") || lower.contains("self-signed") {
            return Err(anyhow!(
                "{} could not verify the TLS certificate ({err}). Your network is likely using TLS inspection: make sure its root CA is in the Windows certificate store, or set NODE_EXTRA_CA_CERTS to the CA .pem file and restart Otto1890 Flow.",
                kind.display_name()
            ));
        }
        return Err(anyhow!("{err}"));
    }

    let text = if stdout.trim().is_empty() {
        stderr
    } else {
        stdout
    };
    parse_round_result(&text)
}

pub fn parse_round_result(text: &str) -> Result<CliRoundResult> {
    if let Some(v) = extract_json_object(text) {
        if let Some(ty) = v.get("type").and_then(|t| t.as_str()) {
            match ty {
                "message" => {
                    let content = v
                        .get("content")
                        .and_then(|c| c.as_str())
                        .unwrap_or("")
                        .to_string();
                    return Ok(CliRoundResult::Message(content));
                }
                "tool_calls" => {
                    let calls = v
                        .get("calls")
                        .and_then(|c| c.as_array())
                        .cloned()
                        .unwrap_or_default();
                    let mut out = Vec::new();
                    for c in calls {
                        let name = c
                            .get("name")
                            .and_then(|n| n.as_str())
                            .unwrap_or("")
                            .to_string();
                        if name.is_empty() {
                            continue;
                        }
                        let arguments = c.get("arguments").cloned().unwrap_or(json!({}));
                        out.push(CliToolCall { name, arguments });
                    }
                    if out.is_empty() {
                        return Ok(CliRoundResult::Message(
                            v.get("content")
                                .and_then(|c| c.as_str())
                                .unwrap_or("Done.")
                                .to_string(),
                        ));
                    }
                    return Ok(CliRoundResult::ToolCalls(out));
                }
                _ => {}
            }
        }
        // Fallback: treat unknown JSON with content as a message.
        if let Some(content) = v.get("content").and_then(|c| c.as_str()) {
            return Ok(CliRoundResult::Message(content.to_string()));
        }
    }

    let trimmed = text.trim();
    if trimmed.is_empty() {
        warn!("CLI returned empty output; treating as Done.");
        return Ok(CliRoundResult::Message("Done.".into()));
    }
    Ok(CliRoundResult::Message(trimmed.to_string()))
}

fn extract_json_object(text: &str) -> Option<Value> {
    let trimmed = text.trim();
    // Strip markdown fences if present.
    let body = if trimmed.starts_with("```") {
        let without_open = trimmed.trim_start_matches('`');
        let after_lang = without_open
            .find('\n')
            .map(|i| &without_open[i + 1..])
            .unwrap_or(without_open);
        after_lang
            .rsplit("```")
            .next()
            .unwrap_or(after_lang)
            .trim()
    } else {
        trimmed
    };

    if let Ok(v) = serde_json::from_str::<Value>(body) {
        if v.is_object() {
            return Some(v);
        }
    }
    let start = body.find('{')?;
    let end = body.rfind('}')?;
    if end <= start {
        return None;
    }
    serde_json::from_str::<Value>(&body[start..=end]).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_prompt_stays_under_windows_cmdline_limit() {
        let tools = json!([{ "type": "function", "function": { "name": "t", "description": "\"quoted\" \\ text" } }]);
        let big = "{\"k\":\"v\"}".repeat(20_000);
        let history: Vec<(String, String)> = (0..12)
            .map(|i| ("tool".to_string(), format!("[tool {i}] {big}")))
            .chain(std::iter::once(("user".to_string(), "latest question".to_string())))
            .collect();
        let p = build_round_prompt("system", &history, &tools);
        assert!(cmdline_len(&p) <= MAX_CMDLINE_PROMPT + 200, "len {}", cmdline_len(&p));
        assert!(p.contains("latest question"));
        assert!(p.contains("earlier conversation omitted"));
        assert!(p.contains("truncated"));
    }

    #[test]
    fn small_round_prompt_is_untouched() {
        let history = vec![("user".to_string(), "hi".to_string())];
        let p = build_round_prompt("sys", &history, &json!([]));
        assert!(p.contains("### user\nhi"));
        assert!(!p.contains("omitted"));
    }

    #[test]
    fn real_agent_prompts_leave_room_for_conversation() {
        // Fixed part (system + protocol + tool defs) must be well under the limit.
        let tools = json!([]);
        let base = cmdline_len(&build_round_prompt("", &[], &tools));
        assert!(base < 5_000, "{base}");
    }

    #[test]
    fn parses_message_envelope() {
        let r = parse_round_result(r#"{"type":"message","content":"hello"}"#).unwrap();
        match r {
            CliRoundResult::Message(m) => assert_eq!(m, "hello"),
            _ => panic!("expected message"),
        }
    }

    #[test]
    fn parses_tool_calls_envelope() {
        let r = parse_round_result(
            r#"{"type":"tool_calls","calls":[{"name":"get_workflow","arguments":{}}]}"#,
        )
        .unwrap();
        match r {
            CliRoundResult::ToolCalls(calls) => {
                assert_eq!(calls.len(), 1);
                assert_eq!(calls[0].name, "get_workflow");
            }
            _ => panic!("expected tool_calls"),
        }
    }

    #[test]
    fn falls_back_to_plain_text() {
        let r = parse_round_result("just text").unwrap();
        match r {
            CliRoundResult::Message(m) => assert_eq!(m, "just text"),
            _ => panic!("expected message"),
        }
    }

    #[cfg(windows)]
    #[test]
    fn picks_latest_cursor_version_dir() {
        let root = std::env::temp_dir().join(format!(
            "botflow-cursor-ver-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("2026.01.01-aaaaaaa")).unwrap();
        std::fs::create_dir_all(root.join("2026.12.02-8b70b6c")).unwrap();
        std::fs::create_dir_all(root.join("2025.12.31-ffffff")).unwrap();
        let latest = latest_cursor_version_dir(&root).expect("latest");
        assert!(latest.ends_with("2026.12.02-8b70b6c"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn cursor_node_pair_requires_both_files() {
        let root = std::env::temp_dir().join(format!(
            "botflow-cursor-node-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        assert!(cursor_node_pair(&root).is_none());
        std::fs::write(root.join("node.exe"), b"x").unwrap();
        assert!(cursor_node_pair(&root).is_none());
        std::fs::write(root.join("index.js"), b"x").unwrap();
        let (prog, prefix) = cursor_node_pair(&root).expect("pair");
        assert!(prog.ends_with("node.exe"));
        assert_eq!(prefix.len(), 1);
        assert!(prefix[0].ends_with("index.js"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
