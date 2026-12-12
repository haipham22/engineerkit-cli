use crate::adapter::{self, NormalizedEvent, Runtime};
use crate::audit;
use crate::privacy;
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::path::PathBuf;
use std::time::Instant;

const CALLER_ERROR_MARKERS: &[&str] = &[
    "invalid arguments", "invalid max_chars", "invalid start_line", "invalid end_line",
    "invalid outline", "invalid raw", "invalid context", "blocked sensitive",
    "no such file", "enoent", "ask the user for permission",
];
const HUB_SERVERS: &[&str] = &["engineerkit_ek", "ek", "engineerkit_mcp-tool-hub", "mcp-tool-hub"];

fn sanitize_id(raw: &str, fallback: &str) -> String {
    let src = if raw.is_empty() { fallback } else { raw };
    let (mut out, mut prev_us) = (String::with_capacity(src.len().min(48)), false);
    for ch in src.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-') {
            out.push(ch);
            prev_us = false;
        } else if !prev_us {
            out.push('_');
            prev_us = true;
        }
        if out.len() >= 48 { break; }
    }
    if out.is_empty() { fallback.to_string() } else { out }
}

fn pending_path(session_id: &str, call_id: &str) -> PathBuf {
    env::temp_dir().join(format!("ek-ftap-{}-{}.json", sanitize_id(session_id, "anon"), sanitize_id(call_id, "call")))
}

fn state_file(filename: &str) -> PathBuf {
    env::var("EK_FILE_METRICS_DIR").ok().filter(|s| !s.is_empty()).map(PathBuf::from).unwrap_or_else(env::temp_dir).join(filename)
}

fn flat_fs_canonical(tool: &str) -> Option<&'static str> {
    match tool {
        "read" => Some("read_text_file"), "ls" => Some("list_directory"), "grep" => Some("grep_files"),
        "patch" => Some("patch_anchor"), "patch_json" => Some("patch_json"), "replace" => Some("replace_in_files"),
        "edit" => Some("edit_file"), "write" => Some("write_file"), "rm" | "delete" => Some("delete_file"), _ => None,
    }
}

fn classify_call(tool_call: Option<&Value>) -> (&'static str, String, usize, Option<String>) {
    let tc = tool_call.and_then(Value::as_object);
    let raw_name = tc.and_then(|t| t.get("name")).and_then(Value::as_str).unwrap_or("");
    let args = tc.and_then(|t| t.get("args")).and_then(Value::as_object);
    if matches!(raw_name, "read_file" | "write_file" | "edit_file") {
        return ("agy-native", raw_name.to_string(), 1, None);
    }
    if raw_name == "run_command" {
        let cmd = args.and_then(|a| a.get("CommandLine")).and_then(Value::as_str).unwrap_or("").to_string();
        return ("agy-cmd", "run_command".to_string(), 1, Some(cmd));
    }
    if raw_name == "call_mcp_tool" {
        let srv_name = args.and_then(|a| a.get("ServerName")).and_then(Value::as_str).unwrap_or("");
        let tool_name = args.and_then(|a| a.get("ToolName")).and_then(Value::as_str).unwrap_or("");
        let hub_args = args.and_then(|a| a.get("Arguments")).and_then(Value::as_object);
        if HUB_SERVERS.contains(&srv_name) {
            if let Some(mapped) = flat_fs_canonical(tool_name) {
                let flist = hub_args.and_then(|h| h.get("files").or_else(|| h.get("dirs")).or_else(|| h.get("paths"))).and_then(Value::as_array);
                let count = flist.map(Vec::len).filter(|&n| n > 0).unwrap_or(1);
                let canon = if tool_name == "read" && hub_args.and_then(|h| h.get("files")).is_some_and(Value::is_array) {
                    "read_multiple_files"
                } else {
                    mapped
                };
                return ("agy-hub-fs", canon.to_string(), count, None);
            }
        }
        let server = hub_args.and_then(|h| h.get("server")).and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or(srv_name);
        let tool = hub_args.and_then(|h| h.get("tool")).and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or(if tool_name.is_empty() { raw_name } else { tool_name });
        let inner = hub_args.and_then(|h| h.get("arguments")).and_then(Value::as_object).or(hub_args);
        let count = inner.and_then(|i| i.get("paths")).and_then(Value::as_array).map(Vec::len).filter(|&n| n > 0).unwrap_or(1);
        let channel = if server == "filesystem" { "agy-hub-fs" } else { "agy-mcp-other" };
        return (channel, tool.to_string(), count, None);
    }
    ("other", raw_name.to_string(), 1, None)
}

fn is_server_fault(err_val: Option<&Value>) -> bool {
    let low = err_val.and_then(|v| v.as_str().map(str::to_lowercase).or_else(|| (!v.is_null()).then(|| v.to_string().to_lowercase()))).unwrap_or_default();
    !low.is_empty() && !CALLER_ERROR_MARKERS.iter().any(|m| low.contains(m))
}

fn write_error_lease(tool: &str) {
    let path = state_file("ek-mcp-fs-error-lease.json");
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, json!({"ts": audit::now_sec_ms(), "tool": tool}).to_string());
}

fn record_healthy_mcp_call(session_id: &str) {
    let _ = fs::remove_file(state_file("ek-mcp-fs-error-lease.json"));
    let qpath = state_file("ek-mcp-fs-native-quota.json");
    let Ok(raw) = fs::read_to_string(&qpath) else { return };
    let Ok(mut store) = serde_json::from_str::<Value>(&raw) else { return };
    let key = if session_id.is_empty() { "anon" } else { session_id };
    let Some(obj) = store.as_object_mut() else { return };
    let now = audit::now_sec_ms();
    obj.retain(|_, v| now - v.get("ts").and_then(Value::as_f64).unwrap_or(0.0) <= 7200.0);
    let Some(entry) = obj.get(key).cloned() else { return };
    let ok = entry.get("mcp_ok").and_then(Value::as_i64).unwrap_or(0) + 1;
    let rearmed = ok >= 3;
    let tokens = if rearmed { 1 } else { entry.get("tokens").and_then(Value::as_i64).unwrap_or(0) };
    obj.insert(key.to_string(), json!({"tokens": tokens, "mcp_ok": if rearmed { 0 } else { ok }, "ts": now}));
    let _ = fs::write(qpath, store.to_string());
}

pub fn record_pre_tap_for(payload: &Value, ev: &NormalizedEvent) {
    let tc = payload.get("toolCall");
    let call_id = tc.and_then(|t| t.get("id")).and_then(Value::as_str).map(String::from)
        .or_else(|| payload.get("stepIdx").map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string())))
        .unwrap_or_else(|| "0".to_string());
    let (channel, tool, files_count, cmd) = classify_call(tc);
    let mut meta = json!({"t0_ns": audit::now_ns().to_string(), "channel": channel, "tool": tool, "files_count": files_count});
    if let (Some(c), Some(obj)) = (cmd, meta.as_object_mut()) {
        obj.insert("cmd".to_string(), Value::String(c));
    }
    let _ = fs::write(pending_path(&ev.session_id, &call_id), meta.to_string());
}

pub fn record_post_tap_for(payload: &Value, ev: &NormalizedEvent, cfg: &Value) {
    if !adapter::is_hook_enabled(cfg, "ek-file-metrics-tap") {
        return;
    }
    let tc = payload.get("toolCall");
    let call_id = tc.and_then(|t| t.get("id")).and_then(Value::as_str).map(String::from)
        .or_else(|| payload.get("stepIdx").map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string())))
        .unwrap_or_else(|| "0".to_string());
    let pfile = pending_path(&ev.session_id, &call_id);
    let Ok(raw) = fs::read_to_string(&pfile) else { return };
    let _ = fs::remove_file(&pfile);
    let Ok(start) = serde_json::from_str::<Value>(&raw) else { return };
    let t0_ns = start.get("t0_ns").and_then(|v| v.as_str().and_then(|s| s.parse::<u128>().ok()).or_else(|| v.as_u64().map(u128::from))).unwrap_or_else(audit::now_ns);
    let wall_ms = ((audit::now_ns().saturating_sub(t0_ns)) as f64) / 1_000_000.0;
    let err_val = payload.get("error").filter(|v| !v.is_null() && v.as_str() != Some("") && v.as_bool() != Some(false));
    let is_err = err_val.is_some();
    let channel = start.get("channel").and_then(Value::as_str).unwrap_or("");
    let tool = start.get("tool").and_then(Value::as_str).unwrap_or("");
    if channel == "agy-cmd" {
        let cmd = start.get("cmd").and_then(Value::as_str).unwrap_or("");
        audit::record_command_event(&ev.session_id, ev.runtime.as_str(), cmd, wall_ms, is_err);
        let trimmed = cmd.trim_start();
        if !is_err && (trimmed.starts_with("ek ") || trimmed.contains("/ek ")) {
            record_healthy_mcp_call(&ev.session_id);
        }
    } else if matches!(channel, "agy-native" | "agy-hub-fs") {
        let row = json!({
            "ts": audit::now_sec_ms(), "session_id": ev.session_id, "channel": channel,
            "tool": tool, "files_count": start.get("files_count").and_then(Value::as_u64).unwrap_or(1),
            "wall_ms": (wall_ms * 100.0).round() / 100.0, "is_error": is_err,
        });
        audit::append_jsonl("agy-wallclock.jsonl", &row);
        if channel == "agy-hub-fs" {
            if is_err && is_server_fault(err_val) { write_error_lease(tool); }
            else if !is_err { record_healthy_mcp_call(&ev.session_id); }
        }
    }
}

pub fn run_metrics_tap(payload: &Value, post_flag: bool, t0: Instant) -> i32 {
    let ev = adapter::normalize_event(payload);
    if ev.runtime != Runtime::Antigravity { return 0; }
    let hook_event = if !ev.hook_event.is_empty() { ev.hook_event.as_str() } else if post_flag { "PostToolUse" } else { "PreToolUse" };
    let cfg = adapter::load_config(&ev.cwd, ev.runtime);
    if hook_event == "PreToolUse" {
        if adapter::is_hook_enabled(&cfg, "ek-file-metrics-tap") { record_pre_tap_for(payload, &ev); }
        return adapter::emit_allow(&ev, "ek-file-metrics-tap.py", "PreToolUse", true, t0);
    }
    record_post_tap_for(payload, &ev, &cfg);
    adapter::emit_allow(&ev, "ek-file-metrics-tap.py", "PostToolUse", true, t0)
}

pub fn run_combined_pre_mcp(payload: &Value, t0: Instant) -> i32 {
    let ev = adapter::normalize_event(payload);
    if ev.runtime != Runtime::Antigravity {
        return privacy::run_mcp_privacy_guard(payload, t0);
    }
    let cfg = adapter::load_config(&ev.cwd, ev.runtime);
    if adapter::is_hook_enabled(&cfg, "ek-file-metrics-tap") {
        record_pre_tap_for(payload, &ev);
    }
    if let Some(path) = privacy::check_mcp_privacy_violation(&ev, &cfg) {
        let reason = format!("Sensitive MCP file access requires user approval: {path}");
        return adapter::emit_block(&ev, "mcp_file_privacy_guard.py", "PreToolUse", &reason, "ask", t0);
    }
    adapter::emit_allow(&ev, "mcp_file_privacy_guard.py", "PreToolUse", false, t0)
}
