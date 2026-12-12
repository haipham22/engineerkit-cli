use crate::adapter::{self, NormalizedEvent, Runtime};
use regex::Regex;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::OnceLock;
use std::time::Instant;

const APPROVED_PREFIX: &str = "APPROVED:";
const PATH_FIELDS: &[&str] = &["file", "dir", "file_path", "path", "source", "destination"];
const LIST_FIELDS: &[&str] = &["files", "dirs", "paths"];

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = ((bytes[i + 1] as char).to_digit(16), (bytes[i + 2] as char).to_digit(16)) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn privacy_regexes() -> &'static [Regex] {
    static PATS: OnceLock<Vec<Regex>> = OnceLock::new();
    PATS.get_or_init(|| {
        [r"^\.env$", r"^\.env\.", r"\.env$", r"/\.env\.", r"(?i)credentials", r"(?i)secrets?\.ya?ml$", r"\.pem$", r"\.key$", r"id_rsa", r"id_ed25519"]
            .iter().map(|p| Regex::new(p).unwrap()).collect()
    })
}

fn bash_regexes() -> &'static (Regex, Regex, Regex, Regex) {
    static RX: OnceLock<(Regex, Regex, Regex, Regex)> = OnceLock::new();
    RX.get_or_init(|| (
        Regex::new(r"APPROVED:\S+").unwrap(),
        Regex::new(r"\.env\S*").unwrap(),
        Regex::new(r"\w+=\S*\.env\S*").unwrap(),
        Regex::new(r"\$\([^)]*?(\.env\S*)[^)]*\)").unwrap(),
    ))
}

fn is_safe_file(clean_path: &str) -> bool {
    let base = clean_path.rsplit('/').next().unwrap_or(clean_path).to_ascii_lowercase();
    base.ends_with(".example") || base.ends_with(".sample") || base.ends_with(".template")
}

pub fn has_approval_prefix(path: &str) -> bool { path.starts_with(APPROVED_PREFIX) }

pub fn is_privacy_sensitive(raw_path: &str) -> bool {
    if raw_path.is_empty() { return false; }
    let stripped = raw_path.strip_prefix(APPROVED_PREFIX).unwrap_or(raw_path).replace('\\', "/");
    let clean = percent_decode(&stripped);
    if is_safe_file(&clean) { return false; }
    let base = clean.rsplit('/').next().unwrap_or(&clean);
    privacy_regexes().iter().any(|rx| rx.is_match(base) || rx.is_match(&clean))
}

pub fn extract_mcp_paths(tool_input: &Value) -> Vec<String> {
    let mut paths = Vec::new();
    let Some(top) = tool_input.as_object() else { return paths };
    let agy_args = top.get("Arguments");
    let scopes = [Some(tool_input), top.get("arguments"), agy_args, agy_args.and_then(|a| a.get("arguments"))];
    for scope in scopes.into_iter().flatten() {
        let Some(obj) = scope.as_object() else { continue };
        for field in PATH_FIELDS {
            if let Some(s) = obj.get(*field).and_then(Value::as_str).filter(|s| !s.is_empty()) { paths.push(s.to_string()); }
        }
        for lfield in LIST_FIELDS {
            if let Some(arr) = obj.get(*lfield).and_then(Value::as_array) {
                paths.extend(arr.iter().filter_map(Value::as_str).filter(|s| !s.is_empty()).map(String::from));
            }
        }
    }
    paths
}

fn extract_tool_paths(tool_input: &Value) -> Vec<String> {
    let mut paths = Vec::new();
    let Some(obj) = tool_input.as_object() else { return paths };
    for field in ["file_path", "path", "pattern"] {
        if let Some(s) = obj.get(field).and_then(Value::as_str).filter(|s| !s.is_empty()) { paths.push(s.to_string()); }
    }
    if let Some(cmd) = obj.get("command").and_then(Value::as_str) {
        let (rx_app, rx_env, rx_assign, rx_subst) = bash_regexes();
        let approved: Vec<String> = rx_app.find_iter(cmd).map(|m| m.as_str().to_string()).collect();
        if !approved.is_empty() {
            paths.extend(approved);
        } else {
            paths.extend(rx_env.find_iter(cmd).map(|m| m.as_str().to_string()));
            if cmd.trim_start().starts_with("ek ") || cmd.contains("/ek ") {
                paths.extend(cmd.split_whitespace().skip(2).filter(|t| !t.starts_with('-')).map(|t| t.split(':').next().unwrap_or(t).to_string()));
            }
            for m in rx_assign.find_iter(cmd) {
                if let Some((_, val)) = m.as_str().split_once('=') {
                    if !val.is_empty() { paths.push(val.to_string()); }
                }
            }
            for cap in rx_subst.captures_iter(cmd) {
                if let Some(m) = cap.get(1) { paths.push(m.as_str().to_string()); }
            }
        }
    }
    paths
}

pub fn format_claude_block_message(file_path: &str) -> String {
    let normalized = file_path.replace('\\', "/");
    let basename = normalized.rsplit('/').next().unwrap_or(file_path);
    let prompt_data = json!({
        "type": "PRIVACY_PROMPT", "file": file_path, "basename": basename,
        "question": {
            "header": "File Access",
            "text": format!("I need to read \"{basename}\" which may contain sensitive data (API keys, passwords, tokens). Do you approve?"),
            "options": [
                {"label": "Yes, approve access", "description": format!("Allow reading {basename} this time")},
                {"label": "No, skip this file", "description": "Continue without accessing this file"}
            ]
        }
    });
    let pretty = serde_json::to_string_pretty(&prompt_data).unwrap_or_else(|_| "{}".to_string());
    format!(
        "\n\x1b[36mNOTE:\x1b[0m This is not an error - this block protects sensitive data.\n\n\
         \x1b[33mPRIVACY BLOCK\x1b[0m: Sensitive file access requires user approval\n\n  \
         \x1b[33mFile:\x1b[0m {file_path}\n\n  \
         This file may contain secrets (API keys, passwords, tokens).\n\n\
         \x1b[90m@@PRIVACY_PROMPT_START@@\x1b[0m\n{pretty}\n\x1b[90m@@PRIVACY_PROMPT_END@@\x1b[0m\n\n  \
         \x1b[34mClaude:\x1b[0m Use AskUserQuestion tool with the JSON above, then:\n  \
         \x1b[32mIf \"Yes\":\x1b[0m Use bash to read: cat \"{file_path}\"\n  \
         \x1b[31mIf \"No\":\x1b[0m  Continue without this file.\n"
    )
}

pub fn check_mcp_privacy_violation(ev: &NormalizedEvent, cfg: &Value) -> Option<String> {
    if !adapter::is_hook_enabled(cfg, "privacy-block") || cfg.get("privacyBlock").and_then(Value::as_bool) == Some(false) { return None; }
    extract_mcp_paths(&ev.tool_input).into_iter().find(|p| is_privacy_sensitive(p) && !has_approval_prefix(p))
}

pub fn run_mcp_privacy_guard(payload: &Value, t0: Instant) -> i32 {
    let ev = adapter::normalize_event(payload);
    if payload.is_null() {
        return if ev.runtime == Runtime::Antigravity { adapter::emit_allow(&ev, "mcp_file_privacy_guard.py", "PreToolUse", false, t0) } else { 0 };
    }
    let cfg = adapter::load_config(&ev.cwd, ev.runtime);
    if let Some(path) = check_mcp_privacy_violation(&ev, &cfg) {
        if ev.runtime == Runtime::Antigravity {
            return adapter::emit_block(&ev, "mcp_file_privacy_guard.py", "PreToolUse", &format!("Sensitive MCP file access requires user approval: {path}"), "ask", t0);
        }
        return adapter::emit_block(&ev, "mcp_file_privacy_guard.py", "PreToolUse", &format_claude_block_message(&path), "deny", t0);
    }
    if ev.runtime == Runtime::Antigravity { adapter::emit_allow(&ev, "mcp_file_privacy_guard.py", "PreToolUse", false, t0) }
    else { crate::audit::record_hook_event("mcp_file_privacy_guard.py", &ev, "PreToolUse", "allow", None, t0); 0 }
}

pub fn evaluate_privacy_block(ev: &NormalizedEvent, cfg: &Value) -> Option<(String, bool)> {
    if !adapter::is_hook_enabled(cfg, "privacy-block") || cfg.get("privacyBlock").and_then(Value::as_bool) == Some(false) { return None; }
    let cmd = ev.tool_input.get("command").and_then(Value::as_str).unwrap_or("").trim_start();
    let is_plain_bash = ev.tool_name == "Bash" && !(cmd.starts_with("ek ") || cmd.contains("/ek "));
    for path in extract_tool_paths(&ev.tool_input) {
        if !is_privacy_sensitive(&path) { continue; }
        if has_approval_prefix(&path) {
            let stripped = path.strip_prefix(APPROVED_PREFIX).unwrap_or(&path);
            if stripped.contains("..") || Path::new(stripped).is_absolute() {
                eprintln!("{} Approved path is outside project: {stripped}", crate::cli_style::paint(crate::cli_style::YELLOW, "WARN:"));
            }
            let base = stripped.replace('\\', "/");
            let ok = if crate::cli_style::use_color() { crate::cli_style::paint(crate::cli_style::GREEN, "✓") } else { "OK".to_string() };
            eprintln!("{ok} Privacy: User-approved access to {}", base.rsplit('/').next().unwrap_or(stripped));
            return None;
        }
        if is_plain_bash {
            eprintln!("{} Bash command accesses sensitive file: {path}", crate::cli_style::paint(crate::cli_style::YELLOW, "WARN:"));
            return None;
        }
        return Some((path, ev.runtime == Runtime::Antigravity));
    }
    None
}

pub fn run_privacy_block(payload: &Value, t0: Instant) -> i32 {
    let ev = adapter::normalize_event(payload);
    if payload.is_null() {
        return if ev.runtime == Runtime::Antigravity { adapter::emit_allow(&ev, "privacy_block.py", "PreToolUse", false, t0) } else { 0 };
    }
    let cfg = adapter::load_config(&ev.cwd, ev.runtime);
    if let Some((path, is_agy)) = evaluate_privacy_block(&ev, &cfg) {
        if is_agy {
            let reason = format!("Sensitive file access requires user approval: {path} (may contain API keys, passwords, or tokens).");
            return adapter::emit_block(&ev, "privacy_block.py", "PreToolUse", &reason, "ask", t0);
        }
        return adapter::emit_block(&ev, "privacy_block.py", "PreToolUse", &format_claude_block_message(&path), "deny", t0);
    }
    if ev.runtime == Runtime::Antigravity { adapter::emit_allow(&ev, "privacy_block.py", "PreToolUse", false, t0) }
    else { crate::audit::record_hook_event("privacy_block.py", &ev, "PreToolUse", "allow", None, t0); 0 }
}
