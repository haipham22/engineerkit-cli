use crate::adapter::{self, NormalizedEvent, Runtime};
use crate::audit;
use crate::cli_diff::clean_rel_path;
use crate::cli_style::use_diff;
use serde_json::{json, Value};
use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::process;

mod render;
use render::{build_all_lines_diff, build_unified_diff, render_entry};

const MAX_DIFF_LINES: usize = 40;
const MAX_NEW_LINES: usize = 20;
const MAX_DEL_LINES: usize = 10;
const MAX_FILES_PER_FLUSH: usize = 6;
const MAX_TOTAL_CHARS: usize = 8_000;
const ENTRY_TTL_SECS: f64 = 300.0;

fn env_truthy(name: &str) -> bool {
    env::var(name).map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on")).unwrap_or(false)
}

fn sanitize_key(raw: &str) -> String {
    let (mut out, mut prev_us) = (String::with_capacity(raw.len().min(64)), false);
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-') { out.push(ch); prev_us = false; }
        else if !prev_us { out.push('_'); prev_us = true; }
        if out.len() >= 64 { break; }
    }
    out
}

fn fnv1a_hex(s: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() { h ^= *b as u64; h = h.wrapping_mul(0x100000001b3); }
    format!("{h:016x}")
}

fn queue_path_for(key: &str) -> PathBuf {
    let base = env::var("EK_DIFF_QUEUE_DIR").ok().filter(|s| !s.is_empty()).map(PathBuf::from).unwrap_or_else(|| {
        let td = env::temp_dir();
        if td.to_string_lossy().contains("/oacp-") { audit::metrics_dir() } else { td }
    });
    let _ = fs::create_dir_all(&base);
    base.join(format!("ek-udiff-{}.jsonl", sanitize_key(key)))
}

fn active_queue_key() -> Option<String> {
    if env_truthy("EK_NO_USER_DIFF") || use_diff() { return None; }
    for var in ["ANTIGRAVITY_CONVERSATION_ID", "CLAUDE_SESSION_ID", "EK_SESSION_ID"] {
        if let Ok(val) = env::var(var) {
            let trimmed = val.trim();
            if !trimmed.is_empty() { return Some(sanitize_key(trimmed)); }
        }
    }
    if env::var_os("CLAUDECODE").is_some() || env::var_os("CLAUDE_CODE_ENTRYPOINT").is_some() {
        if let Ok(cwd) = env::current_dir() {
            let canon = fs::canonicalize(&cwd).unwrap_or(cwd);
            return Some(format!("cwd-{}", fnv1a_hex(&canon.to_string_lossy())));
        }
    }
    None
}

pub fn is_queue_active() -> bool { active_queue_key().is_some() }

pub fn plain_stat(added: usize, removed: usize) -> String {
    match (added > 0, removed > 0) {
        (true, true) => format!("Added {} line{}, removed {} line{}", added, if added == 1 { "" } else { "s" }, removed, if removed == 1 { "" } else { "s" }),
        (true, false) => format!("Added {} line{}", added, if added == 1 { "" } else { "s" }),
        (false, true) => format!("Removed {} line{}", removed, if removed == 1 { "" } else { "s" }),
        (false, false) => "No line changes".to_string(),
    }
}

fn append_entry(verb: &str, raw_path: &str, summary: &str, body: &str) {
    let Some(key) = active_queue_key() else { return };
    let path = queue_path_for(&key);
    if let Some(parent) = path.parent() { let _ = fs::create_dir_all(parent); }
    let row = json!({"ts": audit::now_sec_ms(), "verb": verb, "path": clean_rel_path(raw_path), "summary": summary, "body": body});
    if let Ok(mut fh) = OpenOptions::new().create(true).append(true).open(&path) { let _ = writeln!(fh, "{row}"); }
}

pub fn record_edit_diff(verb: &str, raw_path: &str, summary: &str, before: &str, after: &str) {
    if !is_queue_active() { return; }
    let body = build_unified_diff(before, after, MAX_DIFF_LINES);
    if !body.is_empty() { append_entry(verb, raw_path, summary, &body); }
}

pub fn record_new_file_diff(raw_path: &str, summary: &str, content: &str) {
    if !is_queue_active() { return; }
    append_entry("Write", raw_path, summary, &build_all_lines_diff(content, '+', MAX_NEW_LINES));
}

pub fn record_delete_diff(raw_path: &str, summary: &str, preview_content: Option<&str>) {
    if !is_queue_active() { return; }
    let body = preview_content.map(|c| build_all_lines_diff(c, '-', MAX_DEL_LINES)).unwrap_or_default();
    append_entry("Delete", raw_path, summary, &body);
}

fn pop_queue_file(key: &str) -> Vec<Value> {
    if key.is_empty() { return Vec::new(); }
    let path = queue_path_for(key);
    if !path.is_file() { return Vec::new(); }
    // Atomic rename avoids losing concurrent appends during read+unlink.
    let tmp = path.with_extension(format!("pop.{}.jsonl", process::id()));
    let target = if fs::rename(&path, &tmp).is_ok() { tmp } else { path };
    let raw = fs::read_to_string(&target).unwrap_or_default();
    let _ = fs::remove_file(&target);
    let now = audit::now_sec_ms();
    raw.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| { let ts = v.get("ts").and_then(Value::as_f64).unwrap_or(0.0); ts <= 0.0 || (now - ts) <= ENTRY_TTL_SECS })
        .collect()
}

fn pop_session_entries(ev: &NormalizedEvent) -> Vec<Value> {
    let entries = pop_queue_file(&ev.session_id);
    if !entries.is_empty() || ev.runtime == Runtime::Antigravity { return entries; }
    let canon = fs::canonicalize(&ev.cwd).unwrap_or_else(|_| ev.cwd.clone());
    pop_queue_file(&format!("cwd-{}", fnv1a_hex(&canon.to_string_lossy())))
}

pub fn flush_user_diffs(ev: &NormalizedEvent, cfg: &Value) -> Option<String> {
    if env_truthy("EK_NO_USER_DIFF") || !adapter::is_hook_enabled(cfg, "user-diff") { return None; }
    let entries = pop_session_entries(ev);
    if entries.is_empty() { return None; }
    let is_md = ev.runtime == Runtime::Antigravity;
    let (mut blocks, mut total_chars) = (Vec::new(), 0usize);
    for e in &entries {
        if blocks.len() >= MAX_FILES_PER_FLUSH || total_chars >= MAX_TOTAL_CHARS { break; }
        let blk = render_entry(e, is_md);
        total_chars += blk.len();
        blocks.push(blk);
    }
    let rem = entries.len() - blocks.len();
    if rem > 0 { blocks.push(format!("... (+{rem} more file change{})", if rem == 1 { "" } else { "s" })); }
    Some(blocks.join("\n\n"))
}

pub fn user_markdown_step(markdown: &str) -> Value {
    json!({"systemMessage": {"systemMessage": "", "metadata": {"user_markdown": markdown}}})
}

#[cfg(test)]
mod tests;
