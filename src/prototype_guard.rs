use crate::adapter::{self, NormalizedEvent};
use crate::write_helpers::{new_write_lines, path_matches, rel_inside_project, walk_files_rec};
use regex::Regex;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Instant;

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

fn root_line_spans(lines: &[&str]) -> Vec<(usize, usize)> {
    let (mut spans, mut depth, mut start) = (Vec::new(), None::<i32>, 0usize);
    for (i, line) in lines.iter().enumerate() {
        if let Some(d) = depth {
            let next = d + (line.matches('{').count() as i32) - (line.matches('}').count() as i32);
            if next <= 0 { spans.push((start, i)); depth = None; } else { depth = Some(next); }
        } else if line.trim().starts_with(":root") && line.contains('{') {
            let d = (line.matches('{').count() as i32) - (line.matches('}').count() as i32);
            start = i;
            if d <= 0 { spans.push((start, i)); } else { depth = Some(d); }
        }
    }
    if depth.is_some() && !lines.is_empty() { spans.push((start, lines.len() - 1)); }
    spans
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

fn color_spans_exempt(tool_name: &str, tool_input: &Value, disk_text: &str) -> Vec<(usize, usize)> {
    if tool_name == "Write" {
        let content = tool_input.get("content").and_then(Value::as_str).unwrap_or("");
        let lines: Vec<&str> = content.lines().collect();
        return root_line_spans(&lines);
    }
    let edits: Vec<(String, String)> = if tool_name == "Edit" {
        vec![(
            tool_input.get("old_string").and_then(Value::as_str).unwrap_or("").into(),
            tool_input.get("new_string").and_then(Value::as_str).unwrap_or("").into(),
        )]
    } else {
        tool_input.get("edits").and_then(Value::as_array).map(|arr| {
            arr.iter().map(|e| (
                e.get("old_string").and_then(Value::as_str).unwrap_or("").into(),
                e.get("new_string").and_then(Value::as_str).unwrap_or("").into(),
            )).collect()
        }).unwrap_or_default()
    };
    let mut spans = Vec::new();
    let disk_lines: Vec<&str> = disk_text.lines().collect();
    for (old, new_s) in edits {
        let nl: Vec<&str> = new_s.lines().collect();
        spans.extend(root_line_spans(&nl));
        if !old.is_empty() && !disk_text.is_empty() {
            if let Some(idx) = disk_text.find(&old) {
                let s_line = disk_text[..idx].matches('\n').count();
                let e_line = s_line + old.matches('\n').count();
                for (a, b) in root_line_spans(&disk_lines) {
                    if a <= s_line && e_line <= b { spans.push((0, 1_000_000_000)); break; }
                }
            }
        }
    }
    spans
}

fn nudge_message(matched: &str) -> String {
    format!(
        "## Prototype is the spec:\n\
         - this file maps to gallery screen {matched}\n\
         - re-read that tile before writing; match its layout, tokens (prototype/tokens.json) and component states\n\
         - the dogfood gate diffs measured computed styles against the tile; 'matches the prototype' needs measured evidence"
    )
}

fn new_ui_needs_screen(root: &Path, tool_name: &str, file_path: &str) -> Result<Option<String>, String> {
    if tool_name != "Write" || file_path.is_empty() || Path::new(file_path).exists() { return Ok(None); }
    let Some(rel) = rel_inside_project(root, file_path) else { return Ok(None) };
    if rel.starts_with("prototype/") || rel.ends_with(".md") { return Ok(None); }
    let Ok(raw) = fs::read_to_string(root.join("prototype/screens-map.json")) else { return Ok(None) };
    let Ok(cfg) = serde_json::from_str::<Value>(&raw) else { return Ok(None) };
    let str_vec = |k: &str| -> Vec<String> {
        cfg.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default()
    };
    let ui_dirs = str_vec("uiDirs");
    if ui_dirs.is_empty() || path_matches(&str_vec("waive"), &rel) || !path_matches(&ui_dirs, &rel) { return Ok(None); }
    let stem = Path::new(file_path).file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let g_dirs: Vec<PathBuf> = ["galleryScreens", "galleryEmails"].iter()
        .filter_map(|k| cfg.get(*k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(|d| root.join(d))).collect();
    let mut files = Vec::new();
    for d in &g_dirs { if d.is_dir() { walk_files_rec(d, &mut files); } }
    let (_, _, ref s_id_re, _) = *rx();
    let mut matched = files.iter().find(|p| {
        let s = p.file_stem().and_then(|x| x.to_str()).unwrap_or("");
        !s.is_empty() && !stem.is_empty() && (s.contains(stem) || stem.contains(s))
    }).and_then(|p| p.strip_prefix(root).ok().map(|r| r.to_string_lossy().replace('\\', "/")));
    if matched.is_none() {
        matched = files.iter().find(|p| p.file_stem().and_then(|x| x.to_str()).is_some_and(|s| s_id_re.is_match(s)))
            .and_then(|p| p.strip_prefix(root).ok().map(|r| r.to_string_lossy().replace('\\', "/")));
    }
    let Some(m) = matched else {
        let existing_hints: Vec<String> = g_dirs.iter().filter(|d| d.is_dir())
            .filter_map(|d| d.strip_prefix(root).ok().map(|r| r.to_string_lossy().replace('\\', "/"))).collect();
        let hint = if existing_hints.is_empty() { "prototype/gallery".to_string() } else { existing_hints.join(" or ") };
        return Err(format!(
            "prototype guard: blocked - new UI needs a gallery screen first\n  {rel} is new UI source but no gallery screen matches '{stem}'\n  in {hint}.\n  create the screen in the gallery first, or add a waive pattern\n  for this path in prototype/screens-map.json\n"
        ));
    };
    if cfg.get("requireApproval").and_then(Value::as_bool) == Some(true) && !root.join("prototype/APPROVED.md").is_file() {
        return Err(format!(
            "prototype guard: blocked - prototype not approved yet\n  a gallery screen exists for {rel}, but prototype/APPROVED.md is missing.\n  present the gallery to the user and ask them to approve the direction\n  (user-owned decision: ask, don't decide), record the approval in\n  prototype/APPROVED.md (screen ids + date), then write UI code\n"
        ));
    }
    Ok(Some(nudge_message(&m)))
}

pub fn evaluate_prototype_guard(ev: &NormalizedEvent, cfg: &Value) -> Result<Option<String>, String> {
    if !adapter::is_hook_enabled(cfg, "ek-prototype-guard") || !matches!(ev.tool_name.as_str(), "Write" | "Edit" | "MultiEdit") {
        return Ok(None);
    }
    let fp = ev.tool_input.get("file_path").and_then(Value::as_str).unwrap_or("");
    let nudge = new_ui_needs_screen(&ev.cwd, &ev.tool_name, fp)?;
    let (ref color_re, ref var_re, _, ref s_html_re) = *rx();
    let screens_dir = ev.cwd.join("prototype/gallery/screens");
    let fp_path = Path::new(fp);
    if ev.tool_name == "Write" && !fp.is_empty() && screens_dir.is_dir() && fp_path.parent() == Some(screens_dir.as_path()) && fp_path.extension().and_then(|e| e.to_str()) == Some("html") {
        let fname = fp_path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !s_html_re.is_match(fname) {
            return Err(format!("prototype guard: blocked - gallery screens are named s<id>.html\n  {fname} does not match s<id>.html (no descriptive suffix)\n"));
        }
    }
    let Some(rel) = rel_inside_project(&ev.cwd, fp) else { return Ok(nudge) };
    if rel == "prototype/tokens.json" || rel.ends_with(".md") || !rel.starts_with("prototype/") { return Ok(nudge); }
    let tokens_path = ev.cwd.join("prototype/tokens.json");
    if !tokens_path.is_file() { return Ok(nudge); }
    let disk_text = fs::read_to_string(fp).unwrap_or_default();
    if disk_text.lines().take(5).any(|l| l.contains(GENERATED_MARKER)) {
        return Err("prototype guard: this file is generated\n  First lines contain 'GENERATED - do not edit'. Edit the generator (the script/skill that wrote it) and regenerate.\n".into());
    }
    if !(fp.ends_with(".html") || fp.ends_with(".css")) { return Ok(nudge); }
    let declared = declared_tokens(&tokens_path);
    let lines = new_write_lines(&ev.tool_name, &ev.tool_input, true);
    let joined = lines.join("\n");
    let mut violations = Vec::new();
    for cap in var_re.captures_iter(&joined) {
        if let Some(m) = cap.get(1) {
            if !declared.is_empty() && !declared.contains(m.as_str()) {
                violations.push(format!("var({}) is not declared in prototype/tokens.json", m.as_str()));
            }
        }
    }
    let spans = color_spans_exempt(&ev.tool_name, &ev.tool_input, &disk_text);
    for (i, line) in lines.iter().enumerate() {
        if spans.iter().any(|(a, b)| *a <= i && i <= *b) { continue; }
        if color_re.is_match(line) {
            violations.push(format!("raw color literal outside a :root block (line ~{} of the new content)", i + 1));
        }
    }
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
