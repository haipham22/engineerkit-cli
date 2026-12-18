use crate::adapter::{self, NormalizedEvent};
use crate::prototype_guard::evaluate_prototype_guard;
use crate::write_helpers::{evaluate_descriptive_name, new_write_lines, rel_inside_project, walk_files_rec};
use regex::Regex;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Instant;

mod integrity;
use integrity::{duplicate_findings, is_placeholder_zone, line_rule, mixed_script_finding, IntegrityCfg};

const TEST_SEGS: &[&str] = &["tests/", "test/", "e2e/", "__tests__/", ".test.", ".spec."];
const MOJIBAKE: &[&str] = &[
    "â€", "Ã©", "Ã¨", "Ãª", "Ã«", "Ã\u{AD}", "Ã³", "Ãº", "Ã±", "Ã£", "Ã§", "Ã´",
    "Ã¢", "Ã»", "Ã¼", "Ã¶", "ÃŸ", "Ã‰", "Ãˆ", "Ã‘", "â„¢", "Â«", "Â·",
    "å¥½", "å¤§", "çš„", "ä¸", "äº", "ä»¬", "ã€", "ã‚", "ãƒ", "ã®", "ã—", "ãŠ", "ãŒ",
];
const PLACEHOLDERS: &[&str] = &["{{PROJECT_NAME}}", "{{SCREEN_NO}}", "{{DATE}}", "_TO_FILL_"];
const TEMPLATE_ZONES: &[&str] = &["context/", "skills/", "docs/", "plans/", "guide/", "templates/"];

/// Up to 8 "  rule  <-  line" rows, each line trimmed to 100 chars.
fn format_findings(findings: &[(&str, String)]) -> String {
    findings.iter().take(8).map(|(r, l)| {
        let s: String = l.trim().chars().take(100).collect();
        format!("  {r}  <-  {s}")
    }).collect::<Vec<_>>().join("\n")
}

fn leak_rx() -> &'static (Regex, Regex, Regex, Regex) {
    static R: OnceLock<(Regex, Regex, Regex, Regex)> = OnceLock::new();
    R.get_or_init(|| (
        Regex::new(r"(?s)<[a-zA-Z][^>]*>").unwrap(),
        Regex::new(r#"data-component="([A-Za-z0-9_-]+)""#).unwrap(),
        Regex::new(r#"data-state="(default|sending|disabled)""#).unwrap(),
        Regex::new(r#"data-pattern="(empty|error|loading)""#).unwrap(),
    ))
}

fn gallery_inventory(root: &Path) -> HashSet<String> {
    let mut files = Vec::new();
    walk_files_rec(&root.join("prototype/gallery"), &mut files);
    let (ref tag_re, ref comp_re, _, _) = *leak_rx();
    let mut names = HashSet::new();
    for p in files {
        if p.extension().and_then(|e| e.to_str()) != Some("html") { continue; }
        let Ok(text) = fs::read_to_string(&p) else { continue };
        for tag in tag_re.find_iter(&text) {
            for cap in comp_re.captures_iter(tag.as_str()) {
                if let Some(m) = cap.get(1) { names.insert(m.as_str().to_string()); }
            }
        }
    }
    names
}

pub fn evaluate_demo_leak_guard(ev: &NormalizedEvent, cfg: &Value) -> Result<(), String> {
    if !adapter::is_hook_enabled(cfg, "ek-demo-leak-guard") || !matches!(ev.tool_name.as_str(), "Write" | "Edit" | "MultiEdit") {
        return Ok(());
    }
    let fp = ev.tool_input.get("file_path").and_then(Value::as_str).unwrap_or("");
    let Some(rel) = rel_inside_project(&ev.cwd, fp) else { return Ok(()) };
    let low = rel.to_lowercase();
    if rel.starts_with("prototype/") || rel.ends_with(".md") || TEST_SEGS.iter().any(|s| low.contains(s)) { return Ok(()); }
    if !ev.cwd.join("prototype/tokens.json").is_file() { return Ok(()); }
    let inv = gallery_inventory(&ev.cwd);
    let (_, ref comp_re, ref state_re, ref pat_re) = *leak_rx();
    let mut findings = Vec::new();
    for line in new_write_lines(&ev.tool_name, &ev.tool_input, false) {
        if line.contains("data-screen=\"") { findings.push(("S1 data-screen", line)); }
        else if comp_re.captures(&line).and_then(|c| c.get(1)).is_some_and(|m| inv.contains(m.as_str())) {
            findings.push(("S2 data-component", line));
        } else if state_re.is_match(&line) || pat_re.is_match(&line) {
            findings.push(("S3/S4 data-state|data-pattern", line));
        } else if line.contains("AC traceability:") {
            findings.push(("S5 AC-traceability-comment", line));
        }
    }
    if findings.is_empty() { return Ok(()); }
    let detail = format_findings(&findings);
    Err(format!(
        "demo leak guard: gallery/demo markup must not leak into app code\n{detail}\n\
         data-screen / data-component / data-state / data-pattern are prototype\n\
         instrumentation (prototype/gallery). Rebuild the element from real app\n\
         state - do not paste demo blocks. Attribute genuinely needed here?\n\
         Rename it: gallery-contract attributes stay prototype-only.\n\
         Disable per project: .ek.json hooks.\"ek-demo-leak-guard\": false\n"
    ))
}

pub fn evaluate_write_integrity_guard(ev: &NormalizedEvent, cfg: &Value) -> Result<Option<String>, String> {
    if !adapter::is_hook_enabled(cfg, "ek-write-integrity-guard") || !matches!(ev.tool_name.as_str(), "Write" | "Edit" | "MultiEdit") {
        return Ok(None);
    }
    let fp = ev.tool_input.get("file_path").and_then(Value::as_str).unwrap_or("");
    let Some(rel) = rel_inside_project(&ev.cwd, fp) else { return Ok(None) };
    let ic = IntegrityCfg::from(cfg);
    let placeholder_zone = is_placeholder_zone(&rel);

    let lines = new_write_lines(&ev.tool_name, &ev.tool_input, false);
    let mut findings: Vec<(&str, String)> = lines.iter()
        .filter_map(|line| line_rule(line, &ic, placeholder_zone).map(|r| (r, line.clone())))
        .collect();
    findings.extend(duplicate_findings(&lines, &ic));
    if let Some(line) = mixed_script_finding(&lines, ic.cjk_max_ratio) { findings.push(("C5 mixed-script", line)); }
    if findings.is_empty() { return Ok(None); }
    let detail = format_findings(&findings);
    let zones = TEMPLATE_ZONES.join(", ");
    let msg = format!(
        "write integrity guard: newly written lines look corrupted\n{detail}\n\
         Re-write the affected lines in small chunks and verify against the source. Never trust one long blind write.\n\
         False positive on purpose? disable: .ek.json hooks.\"ek-write-integrity-guard\": false\n\
         (placeholder rule skipped for: {zones}*.tmpl, *.example)\n"
    );
    if ic.enforce { Err(msg) } else { Ok(Some(msg)) }
}

pub fn run_demo_leak_guard(payload: &Value, t0: Instant) -> i32 {
    let ev = adapter::normalize_event(payload);
    match evaluate_demo_leak_guard(&ev, &adapter::load_config(&ev.cwd, ev.runtime)) {
        Ok(()) => adapter::emit_allow(&ev, "ek_demo_leak_guard.py", "PreToolUse", false, t0),
        Err(msg) => adapter::emit_block(&ev, "ek_demo_leak_guard.py", "PreToolUse", &msg, "deny", t0),
    }
}

pub fn run_write_integrity_guard(payload: &Value, t0: Instant) -> i32 {
    let ev = adapter::normalize_event(payload);
    match evaluate_write_integrity_guard(&ev, &adapter::load_config(&ev.cwd, ev.runtime)) {
        Ok(ctx) => adapter::emit_allow_ctx(&ev, "ek_write_integrity_guard.py", "PreToolUse", ctx.as_deref(), t0),
        Err(msg) => adapter::emit_block(&ev, "ek_write_integrity_guard.py", "PreToolUse", &msg, "deny", t0),
    }
}

pub fn evaluate_pre_write(ev: &NormalizedEvent, cfg: &Value) -> Result<Vec<String>, (&'static str, String)> {
    let mut ctxs: Vec<String> = evaluate_descriptive_name(ev, cfg).into_iter().map(String::from).collect();
    if let Some(nudge) = evaluate_prototype_guard(ev, cfg).map_err(|m| ("ek_prototype_guard.py", m))? { ctxs.push(nudge); }
    evaluate_demo_leak_guard(ev, cfg).map_err(|m| ("ek_demo_leak_guard.py", m))?;
    if let Some(warn) = evaluate_write_integrity_guard(ev, cfg).map_err(|m| ("ek_write_integrity_guard.py", m))? { ctxs.push(warn); }
    Ok(ctxs)
}

pub fn run_pre_write(payload: &Value, t0: Instant) -> i32 {
    let ev = adapter::normalize_event(payload);
    let cfg = adapter::load_config(&ev.cwd, ev.runtime);
    match evaluate_pre_write(&ev, &cfg) {
        Ok(ctxs) => {
            let joined = (!ctxs.is_empty()).then(|| ctxs.join("\n\n"));
            adapter::emit_allow_ctx(&ev, "pre-write", "PreToolUse", joined.as_deref(), t0)
        }
        Err((hook, msg)) => adapter::emit_block(&ev, hook, "PreToolUse", &msg, "deny", t0),
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_pre_write;
