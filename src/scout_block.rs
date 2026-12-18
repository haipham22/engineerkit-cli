use crate::adapter::{self, NormalizedEvent, Runtime};
use crate::privacy;
use crate::scout_match::{compile_patterns, load_patterns, match_path, DEFAULT_PATTERNS};
use regex::Regex;
use serde_json::Value;
use std::env;
use std::sync::OnceLock;
use std::time::Instant;

const SPECIFIC_DIRS: &[&str] = &[
    "src", "lib", "app", "apps", "packages", "components", "pages", "api", "server", "client",
    "web", "mobile", "shared", "common", "utils", "helpers", "services", "hooks", "store",
    "routes", "models", "controllers", "views", "tests", "__tests__", "spec",
];
const COMMAND_KEYWORDS: &[&str] = &[
    "cd", "ls", "cat", "echo", "git", "find", "grep", "head", "tail", "sed", "awk", "rm", "mv",
    "cp", "mkdir", "touch", "chmod", "chown", "wc", "file", "stat", "which", "open", "code",
    "node", "npm", "pnpm", "python", "python3", "pip", "and", "or", "if", "then", "fi", "do",
    "done", "in", "for", "while", "export", "set", "true", "false", "null", "exit",
    "ek", "read", "patch", "patch-json", "edit", "write", "replace",
];

struct ScoutRegexes {
    build_cmd: Regex,
    tool_cmd: Regex,
    venv_exec: Regex,
    venv_create: Regex,
    shell_exec: Regex,
    compound_split: Regex,
    env_prefix: Regex,
    wrapper_prefix: Regex,
    looks_path: Regex,
    broad_pats: Vec<Regex>,
    high_risk: Vec<Regex>,
    ext_re: Regex,
}

fn rx() -> &'static ScoutRegexes {
    static R: OnceLock<ScoutRegexes> = OnceLock::new();
    R.get_or_init(|| ScoutRegexes {
        build_cmd: Regex::new(r"^(npm|pnpm|yarn|bun)\s+([^\s]+\s+)*(run\s+)?(build|test|lint|dev|start|install|ci|add|remove|update|publish|pack|init|create|exec)").unwrap(),
        tool_cmd: Regex::new(r"^(\./)?(npx|pnpx|bunx|tsc|esbuild|vite|webpack|rollup|turbo|nx|jest|vitest|mocha|eslint|prettier|go|cargo|rustup|make|mvn|mvnw|gradle|gradlew|dotnet|docker|podman|kubectl|helm|terraform|ansible|bazel|cmake|sbt|flutter|swift|ant|ninja|meson|python3?|pip|uv|deno|bundle|rake|gem|php|composer|ruby|mix|elixir)").unwrap(),
        venv_exec: Regex::new(r"(^|[\\/])\.?venv[\\/](bin|Scripts)[\\/]").unwrap(),
        venv_create: Regex::new(r"^(python3?|py)\s+(-[\w.]+\s+)*-m\s+venv\s+|^uv\s+venv(\s|$)|^virtualenv\s+").unwrap(),
        shell_exec: Regex::new(r#"^(?:(?:bash|sh|zsh)\s+-c|eval)\s+["'](.+)["']\s*$"#).unwrap(),
        compound_split: Regex::new(r"\s*(?:&&|\|\||;|\n)\s*").unwrap(),
        env_prefix: Regex::new(r"^(\w+=\S+\s+)+").unwrap(),
        wrapper_prefix: Regex::new(r"^(?:sudo|env|nice|nohup|time|timeout|(?:[^\s/]+/)?mise\s+exec(?:\s+\S+)*?\s+--)\s+").unwrap(),
        looks_path: Regex::new(r"([/\\]|\./|\.\./|^\.)").unwrap(),
        broad_pats: [r"^\*\*$", r"^\*$", r"^\*\*/\*$", r"^\*\*/\.\*$", r"^\*\.\w+$", r"^\*\.\{[^}]+\}$", r"^\*\*/\*\.\w+$", r"^\*\*/\*\.\{[^}]+\}$"]
            .iter().map(|p| Regex::new(p).unwrap()).collect(),
        high_risk: [r"/worktrees/[^/]+/?$", r"^\.?/?$", r"^[^/]+/?$"].iter().map(|p| Regex::new(p).unwrap()).collect(),
        ext_re: Regex::new(r"^\*+\.(\w+)(?:\.?\{|$)").unwrap(),
    })
}

fn is_allowed_command(cmd: &str) -> bool {
    let r = rx();
    let s1 = r.env_prefix.replace(cmd.trim(), "");
    let s2 = r.wrapper_prefix.replace(&s1, "");
    let s3 = r.env_prefix.replace(s2.trim(), "");
    let s = s3.trim();
    r.build_cmd.is_match(s) || r.tool_cmd.is_match(s) || r.venv_exec.is_match(s) || r.venv_create.is_match(s)
}

fn is_high_level_path(base: &str) -> bool {
    if base.is_empty() { return true; }
    let norm = base.replace('\\', "/");
    if rx().high_risk.iter().any(|r| r.is_match(&norm)) { return true; }
    let segs: Vec<&str> = norm.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
    if segs.len() <= 1 { return true; }
    !SPECIFIC_DIRS.iter().any(|d| norm.contains(&format!("/{d}/")) || norm.starts_with(&format!("{d}/")) || norm == *d)
}

fn detect_broad_pattern(tool_input: &Value) -> Option<String> {
    let pattern = tool_input.get("pattern").and_then(Value::as_str).filter(|s| !s.is_empty())?;
    let first = pattern.split('/').next().unwrap_or("");
    if !first.is_empty() && !first.contains('*') && first != "." { return None; }
    let r = rx();
    if !r.broad_pats.iter().any(|p| p.is_match(pattern)) { return None; }
    let base = tool_input.get("path").and_then(Value::as_str).unwrap_or("");
    if !is_high_level_path(base) { return None; }
    let ext = r.ext_re.captures(pattern).and_then(|c| c.get(1)).map(|m| m.as_str());
    let mut sugs: Vec<String> = SPECIFIC_DIRS[..6].iter().map(|d| match ext {
        Some(e) => format!("{d}/**/*.{e}"),
        None => format!("{d}/**/*"),
    }).collect();
    if matches!(ext, Some("ts" | "js")) { sugs.insert(0, format!("src/**/*.{}", ext.unwrap())); }
    sugs.truncate(4);
    let target = if base.is_empty() { "project root" } else { base };
    let list = sugs.iter().map(|s| format!("    - {s}")).collect::<Vec<_>>().join("\n");
    Some(format!(
        "\nNOTE: This is not an error - this block is intentional to optimize context.\n\n\
         BROAD PATTERN: Pattern '{pattern}' is too broad for {target}\n\n  More specific alternatives:\n{list}\n\n  \
         Tip: target specific directories to avoid context overflow\n"
    ))
}

fn strip_heredocs(command: &str) -> String {
    let (mut out, mut delim) = (Vec::new(), None::<String>);
    for line in command.lines() {
        if let Some(ref d) = delim { if line.trim() == d { delim = None; } continue; }
        if let Some((_, rhs)) = line.split_once("<<") {
            let w = rhs.trim_start_matches('-').trim().trim_matches(['\'', '"']).split_whitespace().next().unwrap_or("");
            if !w.is_empty() { delim = Some(w.to_string()); }
        }
        out.push(line);
    }
    out.join("\n")
}

fn extract_cmd_paths(command: &str) -> Vec<String> {
    let (home, r) = (env::var("HOME").unwrap_or_default(), rx());
    command.split(|c: char| c.is_whitespace() || c == '"' || c == '\'')
        .map(|t| t.trim_matches([',', ';', '(', ')', '[', ']', '{', '}']))
        .filter(|t| !t.is_empty() && !t.starts_with(['-', '$']) && !COMMAND_KEYWORDS.contains(&t.to_ascii_lowercase().as_str()))
        .filter(|t| r.looks_path.is_match(t) || DEFAULT_PATTERNS.contains(t))
        .map(|t| if let Some(rest) = t.strip_prefix('~') { format!("{home}{rest}") } else { t.to_string() })
        .collect()
}

/// Unwraps `bash -c '...'` / `eval '...'` to the inner command.
fn unwrap_shell_exec(cmd: String) -> String {
    let inner = rx().shell_exec.captures(cmd.trim()).and_then(|cap| cap.get(1)).map(|m| m.as_str().to_string());
    inner.unwrap_or(cmd)
}

/// None when every sub-command is an allowed build/tool command; otherwise the part still worth checking.
fn drop_allowed_subcommands(cmd: String) -> Option<String> {
    let subs: Vec<&str> = rx().compound_split.split(&cmd).map(str::trim).filter(|s| !s.is_empty()).collect();
    let non_allowed: Vec<&str> = subs.iter().copied().filter(|s| !is_allowed_command(s)).collect();
    if !subs.is_empty() && non_allowed.is_empty() { return None; }
    let filtered = (non_allowed.len() < subs.len()).then(|| non_allowed.join(" ; "));
    Some(filtered.unwrap_or(cmd))
}

fn blocked_message(p: &str, pat: &str) -> String {
    format!(
        "\nNOTE: This is not an error - this block is intentional to optimize context.\n\n\
         BLOCKED: Access to '{p}' denied\n\n  Pattern:  {pat}\n  Reason:   Path matches blocked pattern: {pat}\n\n  \
         To allow, add to the .ekignore config:\n    !{pat}\n\n"
    )
}

pub fn evaluate_scout_block(ev: &NormalizedEvent, cfg: &Value) -> Option<String> {
    if !adapter::is_hook_enabled(cfg, "scout-block") { return None; }
    let cmd = match ev.tool_input.get("command").and_then(Value::as_str) {
        Some(raw) => Some(drop_allowed_subcommands(unwrap_shell_exec(strip_heredocs(raw)))?),
        None => None,
    };
    if let Some(broad_msg) = detect_broad_pattern(&ev.tool_input) { return Some(broad_msg); }
    let mut paths: Vec<String> = ["file_path", "path", "pattern"].iter()
        .filter_map(|f| ev.tool_input.get(*f).and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from))
        .collect();
    if let Some(ref c) = cmd { paths.extend(extract_cmd_paths(c)); }
    if paths.is_empty() { return None; }
    let compiled = compile_patterns(&load_patterns(&ev.plugin_root, &ev.cwd));
    paths.iter().find_map(|p| match_path(&compiled, p).map(|pat| blocked_message(p, &pat)))
}

pub fn run_scout_block(payload: &Value, t0: Instant) -> i32 {
    let ev = adapter::normalize_event(payload);
    let cfg = adapter::load_config(&ev.cwd, ev.runtime);
    if !adapter::is_hook_enabled(&cfg, "scout-block") {
        return if ev.runtime == Runtime::Antigravity { adapter::emit_allow(&ev, "scout_block.py", "PreToolUse", false, t0) } else { 0 };
    }
    if payload.is_null() {
        return adapter::emit_block(&ev, "scout_block.py", "PreToolUse", "ERROR: Empty input", "deny", t0);
    }
    if ev.runtime == Runtime::Claude && !payload.get("tool_input").is_some_and(Value::is_object) {
        eprintln!("WARN: Invalid JSON structure, allowing operation");
        return 0;
    }
    if let Some(msg) = evaluate_scout_block(&ev, &cfg) {
        return adapter::emit_block(&ev, "scout_block.py", "PreToolUse", &msg, "deny", t0);
    }
    if ev.runtime == Runtime::Antigravity { adapter::emit_allow(&ev, "scout_block.py", "PreToolUse", false, t0) }
    else { crate::audit::record_hook_event("scout_block.py", &ev, "PreToolUse", "allow", None, t0); 0 }
}

pub fn run_pre_guard(payload: &Value, t0: Instant) -> i32 {
    let ev = adapter::normalize_event(payload);
    let cfg = adapter::load_config(&ev.cwd, ev.runtime);
    if payload.is_null() {
        if adapter::is_hook_enabled(&cfg, "scout-block") {
            return adapter::emit_block(&ev, "scout_block.py", "PreToolUse", "ERROR: Empty input", "deny", t0);
        }
        return if ev.runtime == Runtime::Antigravity { adapter::emit_allow(&ev, "privacy_block.py", "PreToolUse", false, t0) } else { 0 };
    }
    if ev.runtime != Runtime::Claude || payload.get("tool_input").is_some_and(Value::is_object) {
        if let Some(msg) = evaluate_scout_block(&ev, &cfg) {
            return adapter::emit_block(&ev, "scout_block.py", "PreToolUse", &msg, "deny", t0);
        }
    }
    if let Some((path, is_agy)) = privacy::evaluate_privacy_block(&ev, &cfg) {
        if is_agy {
            let reason = format!("Sensitive file access requires user approval: {path} (may contain API keys, passwords, or tokens).");
            return adapter::emit_block(&ev, "privacy_block.py", "PreToolUse", &reason, "ask", t0);
        }
        return adapter::emit_block(&ev, "privacy_block.py", "PreToolUse", &privacy::format_claude_block_message(&path), "deny", t0);
    }
    if ev.runtime == Runtime::Antigravity { adapter::emit_allow(&ev, "privacy_block.py", "PreToolUse", false, t0) }
    else { crate::audit::record_hook_event("privacy_block.py", &ev, "PreToolUse", "allow", None, t0); 0 }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_run;
