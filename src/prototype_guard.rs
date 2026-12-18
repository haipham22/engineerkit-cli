use crate::adapter::{self, NormalizedEvent};
use crate::write_helpers::{new_write_lines, rel_inside_project};
use regex::Regex;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Instant;

mod screens;
mod spans;
use screens::new_ui_needs_screen;
use spans::color_spans_exempt;

const GENERATED_MARKER: &str = "GENERATED \u{2014} do not edit";

fn rx() -> &'static (Regex, Regex, Regex, Regex) {
    static R: OnceLock<(Regex, Regex, Regex, Regex)> = OnceLock::new();
    R.get_or_init(|| (
        Regex::new(r"#[0-9a-fA-F]{3,8}\b|\brgb\(|\brgba\(|\bhsl\(").unwrap(),
        Regex::new(r"var\(\s*(--[A-Za-z0-9-]+)").unwrap(),
        Regex::new(r"^s\d+$").unwrap(),
        Regex::new(r"^s\d+\.html$").unwrap(),
    ))
}

fn declared_tokens(tokens_path: &Path) -> HashSet<String> {
    fn walk(v: &Value, out: &mut HashSet<String>) {
        if let Some(obj) = v.as_object() {
            for (k, val) in obj {
                if val.is_object() { walk(val, out); }
                else if k.starts_with("--") { out.insert(k.clone()); }
            }
        }
    }
    let mut out = HashSet::new();
    if let Ok(raw) = fs::read_to_string(tokens_path) {
        if let Ok(v) = serde_json::from_str::<Value>(&raw) { walk(&v, &mut out); }
    }
    out
}

fn nudge_message(matched: &str) -> String {
    format!(
        "## Prototype is the spec:\n\
         - this file maps to gallery screen {matched}\n\
         - re-read that tile before writing; match its layout, tokens (prototype/tokens.json) and component states\n\
         - the dogfood gate diffs measured computed styles against the tile; 'matches the prototype' needs measured evidence"
    )
}

fn check_screen_name(ev: &NormalizedEvent, fp: &str) -> Result<(), String> {
    let s_html_re = &rx().3;
    let screens_dir = ev.cwd.join("prototype/gallery/screens");
    let fp_path = Path::new(fp);
    let is_gallery_screen = ev.tool_name == "Write" && !fp.is_empty() && screens_dir.is_dir()
        && fp_path.parent() == Some(screens_dir.as_path()) && fp_path.extension().and_then(|e| e.to_str()) == Some("html");
    if !is_gallery_screen { return Ok(()); }
    let fname = fp_path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if s_html_re.is_match(fname) { return Ok(()); }
    Err(format!("prototype guard: blocked - gallery screens are named s<id>.html\n  {fname} does not match s<id>.html (no descriptive suffix)\n"))
}

/// tokens.json path when `fp` is a prototype source file under token law.
fn guarded_tokens_path(ev: &NormalizedEvent, fp: &str) -> Option<PathBuf> {
    let rel = rel_inside_project(&ev.cwd, fp)?;
    if rel == "prototype/tokens.json" || rel.ends_with(".md") || !rel.starts_with("prototype/") { return None; }
    let tokens_path = ev.cwd.join("prototype/tokens.json");
    tokens_path.is_file().then_some(tokens_path)
}

fn token_violations(ev: &NormalizedEvent, tokens_path: &Path, disk_text: &str) -> Vec<String> {
    let (ref color_re, ref var_re, _, _) = *rx();
    let declared = declared_tokens(tokens_path);
    let lines = new_write_lines(&ev.tool_name, &ev.tool_input, true);
    let joined = lines.join("\n");
    let mut violations: Vec<String> = var_re.captures_iter(&joined)
        .filter_map(|cap| cap.get(1))
        .filter(|m| !declared.is_empty() && !declared.contains(m.as_str()))
        .map(|m| format!("var({}) is not declared in prototype/tokens.json", m.as_str()))
        .collect();
    let spans = color_spans_exempt(&ev.tool_name, &ev.tool_input, disk_text);
    for (i, line) in lines.iter().enumerate() {
        let exempt = spans.iter().any(|(a, b)| *a <= i && i <= *b);
        if !exempt && color_re.is_match(line) {
            violations.push(format!("raw color literal outside a :root block (line ~{} of the new content)", i + 1));
        }
    }
    violations
}

pub fn evaluate_prototype_guard(ev: &NormalizedEvent, cfg: &Value) -> Result<Option<String>, String> {
    if !adapter::is_hook_enabled(cfg, "ek-prototype-guard") || !matches!(ev.tool_name.as_str(), "Write" | "Edit" | "MultiEdit") {
        return Ok(None);
    }
    let fp = ev.tool_input.get("file_path").and_then(Value::as_str).unwrap_or("");
    let nudge = new_ui_needs_screen(&ev.cwd, &ev.tool_name, fp)?;
    check_screen_name(ev, fp)?;
    let Some(tokens_path) = guarded_tokens_path(ev, fp) else { return Ok(nudge) };
    let disk_text = fs::read_to_string(fp).unwrap_or_default();
    if disk_text.lines().take(5).any(|l| l.contains(GENERATED_MARKER)) {
        return Err("prototype guard: this file is generated\n  First lines contain 'GENERATED - do not edit'. Edit the generator (the script/skill that wrote it) and regenerate.\n".into());
    }
    if !(fp.ends_with(".html") || fp.ends_with(".css")) { return Ok(nudge); }
    let violations = token_violations(ev, &tokens_path, &disk_text);
    if !violations.is_empty() {
        let detail = violations.iter().take(8).map(|v| format!("  {v}")).collect::<Vec<_>>().join("\n");
        return Err(format!("prototype guard: blocked - tokens.json is the only color law\n{detail}\ndeclare the token in prototype/tokens.json and use var(--name)\n"));
    }
    Ok(nudge)
}

pub fn run_prototype_guard(payload: &Value, t0: Instant) -> i32 {
    let ev = adapter::normalize_event(payload);
    let cfg = adapter::load_config(&ev.cwd, ev.runtime);
    match evaluate_prototype_guard(&ev, &cfg) {
        Ok(nudge) => adapter::emit_allow_ctx(&ev, "ek_prototype_guard.py", "PreToolUse", nudge.as_deref(), t0),
        Err(msg) => adapter::emit_block(&ev, "ek_prototype_guard.py", "PreToolUse", &msg, "deny", t0),
    }
}

#[cfg(test)]
mod tests;
