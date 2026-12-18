use crate::adapter::NormalizedEvent;
use regex::Regex;
use serde_json::{json, Value};
use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const MAX_LOG_BYTES: u64 = 10 * 1024 * 1024;
const MAX_CMD_CHARS: usize = 300;
const MAX_REASON_CHARS: usize = 180;

pub fn now_sec_ms() -> f64 {
    let dur = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    (dur.as_secs_f64() * 1000.0).round() / 1000.0
}

pub fn now_ns() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos()
}

pub fn metrics_dir() -> PathBuf {
    if let Ok(explicit) = env::var("EK_FILE_METRICS_DIR") {
        if !explicit.is_empty() {
            return PathBuf::from(explicit);
        }
    }
    let home = env::var_os("HOME").or_else(|| env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(env::temp_dir);
    home.join(".cache").join("ek-file-metrics")
}

pub fn append_jsonl(filename: &str, row: &Value) {
    let dir = metrics_dir();
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join(filename);
    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() >= MAX_LOG_BYTES {
            let rotated = dir.join(format!("{filename}.1"));
            let _ = fs::rename(&path, rotated);
        }
    }
    if let Ok(mut fh) = OpenOptions::new().create(true).append(true).open(&path) {
        if let Ok(line) = serde_json::to_string(row) {
            let _ = writeln!(fh, "{line}");
        }
    }
}

fn secret_regexes() -> &'static [(Regex, &'static str)] {
    static PATS: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    PATS.get_or_init(|| {
        vec![
            (Regex::new(r"AKIA[0-9A-Z]{16}").unwrap(), "[REDACTED]"),
            (Regex::new(r"\b(?:sk-[A-Za-z0-9_-]{12,}|gh[po]_[A-Za-z0-9]{16,}|glpat-[A-Za-z0-9_-]{12,})\b").unwrap(), "[REDACTED]"),
            (Regex::new(r"(?i)\b(Bearer|Basic)\s+[A-Za-z0-9._~+/=-]{8,}").unwrap(), "$1 [REDACTED]"),
            (Regex::new(r#"(?i)((?:api[_-]?key|auth[_-]?token|access[_-]?token|token|password|passwd|pwd|secret|credential)[A-Za-z0-9_]*\s*[=:]\s*)([^\s'"`;&|]+)"#).unwrap(), "$1[REDACTED]"),
            (Regex::new(r"(?i)([a-z][a-z0-9+.-]*://[^:\s/]+:)([^@\s/]+)(@)").unwrap(), "$1[REDACTED]$3"),
        ]
    })
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

pub fn redact_command(command: &str) -> String {
    let mut text = command.trim().replace("\r\n", "\n").replace('\n', " ↵ ");
    for (rx, repl) in secret_regexes() {
        text = rx.replace_all(&text, *repl).into_owned();
    }
    truncate_chars(&text, MAX_CMD_CHARS)
}

/// Shell quoting/escape tracker for a byte-wise scan.
#[derive(Default)]
struct QuoteState {
    in_sq: bool,
    in_dq: bool,
    esc: bool,
}

impl QuoteState {
    /// Advances the state by one byte; true when `ch` is an unquoted, unescaped byte.
    fn step(&mut self, ch: u8) -> bool {
        if self.esc {
            self.esc = false;
            return false;
        }
        match ch {
            b'\\' if !self.in_sq => self.esc = true,
            b'\'' if !self.in_dq => self.in_sq = !self.in_sq,
            b'"' if !self.in_sq => self.in_dq = !self.in_dq,
            _ => return !self.in_sq && !self.in_dq,
        }
        false
    }
}

fn scan_shell_flags(cmd: &str) -> (bool, bool, bool) {
    let bytes = cmd.as_bytes();
    let mut quotes = QuoteState::default();
    let (mut has_pipe, mut has_chain, mut has_redir) = (false, false, false);
    let mut i = 0;
    while i < bytes.len() {
        let ch = bytes[i];
        if quotes.step(ch) {
            match ch {
                b'|' if bytes.get(i + 1) == Some(&b'|') => {
                    has_chain = true;
                    i += 1;
                }
                b'|' => has_pipe = true,
                b'&' | b';' | b'\n' => has_chain = true,
                b'>' | b'<' => has_redir = true,
                _ => {}
            }
        }
        i += 1;
    }
    (has_pipe, has_chain, has_redir)
}

fn extract_cmd_head(command: &str) -> String {
    let tokens: Vec<&str> = command.split_whitespace().collect();
    let mut i = 0;
    while i < tokens.len() && tokens[i].contains('=') && !tokens[i].starts_with(['=', '-']) {
        i += 1;
    }
    if i + 2 < tokens.len()
        && tokens[i].rsplit('/').next().unwrap_or(tokens[i]) == "mise"
        && tokens[i + 1] == "exec"
        && tokens[i + 2] == "--"
    {
        i += 3;
    }
    let raw = tokens.get(i).copied().unwrap_or("").trim_matches(['\'', '"']);
    raw.rsplit('/').next().unwrap_or(raw).to_string()
}

pub fn record_hook_event(hook_name: &str, ev: &NormalizedEvent, hook_event: &str, decision: &str, reason: Option<&str>, t0: Instant) {
    let ms = (t0.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0;
    let event_label = if hook_event.is_empty() { &ev.hook_event } else { hook_event };
    let mut row = json!({
        "ts": now_sec_ms(),
        "runtime": ev.runtime.as_str(),
        "session_id": ev.session_id,
        "hook": hook_name,
        "event": event_label,
        "tool": ev.tool_name,
        "decision": decision,
        "ms": ms,
    });
    if let (Some(r), Some(obj)) = (reason.filter(|s| !s.is_empty()), row.as_object_mut()) {
        obj.insert("reason".to_string(), Value::String(truncate_chars(&redact_command(r), MAX_REASON_CHARS)));
    }
    append_jsonl("hook-events.jsonl", &row);
}

pub fn record_command_event(session_id: &str, runtime: &str, command: &str, wall_ms: f64, is_error: bool) {
    let (has_pipe, has_chain, has_redir) = scan_shell_flags(command);
    let rounded_ms = (wall_ms.max(0.0) * 100.0).round() / 100.0;
    let row = json!({
        "ts": now_sec_ms(),
        "runtime": runtime,
        "session_id": session_id,
        "cmd_head": extract_cmd_head(command),
        "has_pipe": has_pipe,
        "has_chain": has_chain,
        "has_redirect": has_redir,
        "wall_ms": rounded_ms,
        "is_error": is_error,
        "cmd": redact_command(command),
    });
    append_jsonl("command-events.jsonl", &row);
}

#[cfg(test)]
mod tests;
