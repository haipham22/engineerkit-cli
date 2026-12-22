use crate::adapter::{self, NormalizedEvent};
use crate::cli_grep::render_scopes;
use crate::cli_style::set_color_override;
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;

const MAX_FILES: usize = 50;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Native Grep content output as `path -> 0-based match rows`; context lines (`path-N-`) are skipped.
fn match_rows(content: &str) -> BTreeMap<String, Vec<usize>> {
    let rx = Regex::new(r"^(.+?):(\d+):").expect("static regex");
    let mut by_file: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for caps in content.lines().filter_map(|l| rx.captures(l)) {
        let Ok(n) = caps[2].parse::<usize>() else { continue };
        if n > 0 { by_file.entry(caps[1].to_string()).or_default().push(n - 1); }
    }
    by_file
}

fn grep_content(payload: &Value) -> Option<&str> {
    let resp = payload.get("tool_response")?;
    resp.as_str().or_else(|| resp.get("content").and_then(Value::as_str))
}

/// Enclosing-definition lines for a native `Grep` result, so the agent reads one def instead of guessing a window.
pub fn annotate_grep(payload: &Value, ev: &NormalizedEvent, cfg: &Value) -> Option<String> {
    if ev.tool_name != "Grep" || !adapter::is_hook_enabled(cfg, "grep-scope") { return None; }
    set_color_override(false);
    let mut out = Vec::new();
    for (path, rows) in match_rows(grep_content(payload)?).into_iter().take(MAX_FILES) {
        let abs = ev.cwd.join(&path);
        if abs.metadata().map_or(true, |m| m.len() > MAX_FILE_BYTES) { continue; }
        let Ok(text) = fs::read_to_string(&abs) else { continue };
        let name = abs.file_name().and_then(|n| n.to_str()).unwrap_or("");
        render_scopes(name, &text, &path, &rows, &mut out);
    }
    if out.is_empty() { return None; }
    Some(format!("Enclosing definitions for these grep matches — read one with `ek read <file> --def <Name@line>`:\n{}", out.join("\n")))
}

#[cfg(test)]
mod tests;
