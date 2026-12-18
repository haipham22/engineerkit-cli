use crate::audit;
use serde_json::{json, Value};
use std::env;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

const PREFIXES: &[&str] = &["/__native__", "/__bypass__", "/native:", "/bypass:", "native:", "bypass:"];
const PROMPT_KEYWORDS: &[&str] = &["bypass mcp", "no mcp", "native tool", "dùng native", "dung native"];
const TRANSCRIPT_ERRORS: &[&str] = &["filesystem: child exited", "filesystem: timed out", "unknown server: filesystem", "no hub config at"];

fn state_file(filename: &str) -> PathBuf {
    env::var("EK_FILE_METRICS_DIR").ok().filter(|s| !s.is_empty()).map(PathBuf::from).unwrap_or_else(env::temp_dir).join(filename)
}

pub fn session_is_pilot_ready(session_id: &str) -> bool {
    if session_id.is_empty() { return true; }
    let path = env::temp_dir().join(format!("session-{session_id}.json"));
    fs::read_to_string(path).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get("mcpFsPilotReady").and_then(Value::as_bool))
        .unwrap_or(false)
}

pub fn mark_session_pilot_ready(session_id: &str) {
    if session_id.is_empty() { return; }
    let path = env::temp_dir().join(format!("session-{session_id}.json"));
    let mut cur = fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or_else(|| json!({}));
    if let Some(obj) = cur.as_object_mut() {
        obj.insert("mcpFsPilotReady".into(), Value::Bool(true));
        let _ = fs::write(path, serde_json::to_string_pretty(&cur).unwrap_or_default());
    }
}

pub fn has_error_lease() -> bool {
    let path = state_file("ek-mcp-fs-error-lease.json");
    let Ok(raw) = fs::read_to_string(path) else { return false };
    let ts = serde_json::from_str::<Value>(&raw).ok().and_then(|v| v.get("ts").and_then(Value::as_f64)).unwrap_or(0.0);
    let age = audit::now_sec_ms() - ts;
    (0.0..=120.0).contains(&age)
}

pub fn has_transcript_mcp_error(transcript_path: &str) -> bool {
    if transcript_path.is_empty() { return false; }
    let Ok(mut fh) = File::open(transcript_path) else { return false };
    let size = fh.metadata().map(|m| m.len()).unwrap_or(0);
    if size > 12288 { let _ = fh.seek(SeekFrom::End(-12288)); }
    let mut buf = Vec::new();
    if fh.read_to_end(&mut buf).is_err() { return false; }
    let tail = String::from_utf8_lossy(&buf);
    let lines: Vec<&str> = tail.lines().rev().take(6).collect();
    let blob = lines.join("\n");
    if TRANSCRIPT_ERRORS.iter().any(|m| blob.contains(m)) {
        let lpath = state_file("ek-mcp-fs-error-lease.json");
        if let Some(p) = lpath.parent() { let _ = fs::create_dir_all(p); }
        let _ = fs::write(lpath, json!({"ts": audit::now_sec_ms(), "tool": "transcript_detected"}).to_string());
        return true;
    }
    false
}

pub fn strip_native_prefix(raw_path: &str) -> Option<String> {
    let low = raw_path.to_lowercase();
    for pfx in PREFIXES {
        if low.starts_with(pfx) {
            let s = raw_path[pfx.len()..].trim();
            return if s.is_empty() { None } else { Some(s.to_string()) };
        }
    }
    None
}

pub fn has_prompt_bypass(payload: &Value) -> bool {
    let low = payload.get("lastUserInput").and_then(Value::as_str).unwrap_or("").to_lowercase();
    PROMPT_KEYWORDS.iter().any(|kw| low.contains(kw))
}

pub fn check_or_mark_redirect(session_id: &str, tool_name: &str, real_path: &str) -> bool {
    if real_path.is_empty() { return false; }
    let path = state_file("ek-mcp-fs-redirects.json");
    let now = audit::now_sec_ms();
    let sid = if session_id.is_empty() { "anon" } else { session_id };
    let key = format!("{sid}|{tool_name}|{real_path}");
    let mut store: serde_json::Map<String, Value> = fs::read_to_string(&path).ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, v)| v.as_f64().is_some_and(|t| now - t <= 300.0))
        .collect();
    if let Some(prev) = store.get(&key).and_then(Value::as_f64) {
        if (0.0..=60.0).contains(&(now - prev)) {
            store.remove(&key);
            let _ = fs::write(path, Value::Object(store).to_string());
            return true;
        }
    }
    store.insert(key, json!(now));
    if let Some(p) = path.parent() { let _ = fs::create_dir_all(p); }
    let _ = fs::write(path, Value::Object(store).to_string());
    false
}

pub fn record_bypass(session_id: &str, reason: &str, tool_name: &str, target_path: &str) {
    let row = json!({"ts": audit::now_sec_ms(), "session_id": session_id, "reason": reason, "tool": tool_name, "path": target_path});
    audit::append_jsonl("bypass-events.jsonl", &row);
}

pub fn consume_native_prefix_quota(session_id: &str) -> bool {
    let path = state_file("ek-mcp-fs-native-quota.json");
    let now = audit::now_sec_ms();
    let key = if session_id.is_empty() { "anon" } else { session_id };
    let mut store: serde_json::Map<String, Value> = fs::read_to_string(&path).ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, v)| v.get("ts").and_then(Value::as_f64).is_some_and(|t| now - t <= 3600.0))
        .collect();
    let tokens = store.get(key).and_then(|e| e.get("tokens")).and_then(Value::as_i64).unwrap_or(1);
    if tokens <= 0 { return false; }
    store.insert(key.to_string(), json!({"tokens": tokens - 1, "mcp_ok": 0, "ts": now}));
    if let Some(p) = path.parent() { let _ = fs::create_dir_all(p); }
    let _ = fs::write(path, Value::Object(store).to_string());
    true
}

#[cfg(test)]
mod tests;
