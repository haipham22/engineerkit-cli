use crate::adapter::NormalizedEvent;
use crate::fs_paths::{cli_display_path, is_archive_path, short_fs_path};
use serde_json::{json, Map, Value};
use std::path::PathBuf;

fn line_arg(ev: &NormalizedEvent, key: &str) -> Option<i64> {
    ev.raw_args.get(key).and_then(Value::as_i64)
}

fn is_edit_tool(tool_name: &str) -> bool {
    matches!(tool_name, "Edit" | "MultiEdit")
}

fn cli_read_reason(ev: &NormalizedEvent, target_path: &str, short: &str) -> String {
    if is_archive_path(target_path) {
        return format!("File CLI Routing: run `ek read '{short}'` via `run_command` (omit `--entry` to list members, or pass `--entry '<member>'`).");
    }
    let range = match (line_arg(ev, "StartLine"), line_arg(ev, "EndLine")) {
        (Some(a), Some(b)) => format!("{a}-{b}"),
        (Some(a), None) => format!("{a}-{}", a + 120),
        (None, Some(b)) => format!("1-{b}"),
        (None, None) => {
            return format!("File CLI Routing: run `ek read '{short}' --outline` (or `ek read '{short}:1-120'`, `ek read '{short}:-20'`, `ek read '{short}' -g '<pat>'`) via `run_command`.");
        }
    };
    format!("File CLI Routing: run `ek read '{short}:{range}'` via `run_command`.")
}

fn edit_candidates(ev: &NormalizedEvent) -> Vec<&str> {
    let mut cands: Vec<&str> = ev.raw_args.get("Target").or_else(|| ev.raw_args.get("old_string")).and_then(Value::as_str).into_iter().collect();
    if let Some(arr) = ev.raw_args.get("Edits").and_then(Value::as_array) {
        cands.extend(arr.iter().filter_map(|item| item.get("Target").and_then(Value::as_str)));
    }
    cands
}

fn cli_edit_reason(ev: &NormalizedEvent, target_path: &str, short: &str) -> String {
    if target_path.to_lowercase().ends_with(".json") {
        return format!("File CLI Routing: run `ek patch-json '{short}' --set 'key=value'` via `run_command` for JSON edits.");
    }
    let sample = edit_candidates(ev).into_iter().max_by_key(|s| s.len()).unwrap_or("");
    let non_empty: Vec<&str> = sample.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if sample.lines().count() >= 8 && non_empty.len() >= 2 {
        let sa: String = non_empty[0].chars().take(70).collect();
        let ea: String = non_empty[non_empty.len() - 1].chars().take(70).collect();
        return format!("File CLI Routing: large block edit (>=8 lines) — run `ek patch '{short}' --start {:?} --end {:?} <<'EOF' ... EOF` via `run_command`.", sa, ea);
    }
    format!("File CLI Routing: run `ek edit '{short}' --old '...' --new '...' [--old '...' --new '...']` (<=8 lines) or `ek patch '{short}' --start '...' --end '...' <<'EOF' ... EOF` (>=8 lines) via `run_command`.")
}

fn cli_reason(ev: &NormalizedEvent, target_path: &str, short: &str) -> String {
    if ev.tool_name == "Read" {
        return cli_read_reason(ev, target_path, short);
    }
    if is_edit_tool(&ev.tool_name) {
        return cli_edit_reason(ev, target_path, short);
    }
    format!("File CLI Routing: run `ek write '{short}' <<'EOF' ... EOF` via `run_command`.")
}

fn mcp_read_reason(ev: &NormalizedEvent, short: String) -> String {
    let mut r = Map::new();
    r.insert("file".into(), Value::String(short));
    let (s, e) = (line_arg(ev, "StartLine"), line_arg(ev, "EndLine"));
    if s.is_some() || e.is_some() {
        r.insert("start_line".into(), json!(s.unwrap_or(1)));
        if let Some(end) = e { r.insert("end_line".into(), json!(end)); }
    }
    format!("File MCP Pilot: use call_mcp_tool(ServerName='engineerkit_ek', ToolName='read', Arguments={}).", Value::Object(r))
}

fn mcp_reason(ev: &NormalizedEvent, target_path: &str, short: String) -> String {
    if ev.tool_name == "Read" {
        return mcp_read_reason(ev, short);
    }
    if is_edit_tool(&ev.tool_name) {
        if target_path.to_lowercase().ends_with(".json") {
            return format!("File MCP Pilot: use call_mcp_tool(ServerName='engineerkit_ek', ToolName='patch_json', Arguments={}) for JSON edits.", json!({"file": short, "updates": {}}));
        }
        return format!("File MCP Pilot: use call_mcp_tool(ServerName='engineerkit_ek', ToolName='patch', Arguments={}).", json!({"file": short, "start_anchor": "...", "end_anchor": "...", "new_text": "..."}));
    }
    format!("File MCP Pilot: use call_mcp_tool(ServerName='engineerkit_ek', ToolName='write', Arguments={}).", json!({"file": short, "text": "..."}))
}

pub(super) fn redirect_reason(ev: &NormalizedEvent, target_path: &str, roots: &[PathBuf], cli_mode: bool) -> String {
    if cli_mode {
        return cli_reason(ev, target_path, &cli_display_path(target_path, &ev.cwd));
    }
    mcp_reason(ev, target_path, short_fs_path(target_path, roots))
}

#[cfg(test)]
mod tests;
