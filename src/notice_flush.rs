use crate::adapter::{self, NormalizedEvent, Runtime};
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process;
use std::time::Instant;

fn sanitize_sid(raw: &str) -> String {
    let src = if raw.is_empty() { "default" } else { raw };
    let (mut out, mut prev_us) = (String::with_capacity(src.len().min(64)), false);
    for ch in src.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-') {
            out.push(ch);
            prev_us = false;
        } else if !prev_us {
            out.push('_');
            prev_us = true;
        }
        if out.len() >= 64 {
            break;
        }
    }
    if out.is_empty() { "default".to_string() } else { out }
}

fn notice_queue_path(ev: &NormalizedEvent) -> PathBuf {
    let sid = sanitize_sid(&ev.session_id);
    if !ev.artifact_dir.is_empty() {
        let scratch = PathBuf::from(&ev.artifact_dir).join("scratch");
        if fs::create_dir_all(&scratch).is_ok() {
            return scratch.join(format!(".ek_notices_{sid}.json"));
        }
    }
    env::temp_dir().join(format!("ek-notices-{sid}.json"))
}

pub fn queue_notice(ev: &NormalizedEvent, message: &str) -> bool {
    let text = message.trim();
    if text.is_empty() {
        return false;
    }
    let path = notice_queue_path(ev);
    let mut existing: Vec<String> = fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|x| x.as_str().map(String::from))
        .collect();
    if !existing.iter().any(|x| x == text) {
        existing.push(text.to_string());
    }
    let tmp = path.with_extension(format!("{}.tmp", process::id()));
    if fs::write(&tmp, json!(existing).to_string()).is_ok() {
        return fs::rename(&tmp, &path).is_ok();
    }
    false
}

pub fn flush_notices_vec(ev: &NormalizedEvent) -> Vec<String> {
    let path = notice_queue_path(ev);
    let Ok(raw) = fs::read_to_string(&path) else { return Vec::new() };
    let _ = fs::remove_file(&path);
    serde_json::from_str::<Value>(&raw)
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|x| x.as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from))
        .collect()
}

pub fn run_notice_flush(payload: &Value, t0: Instant) -> i32 {
    let ev = adapter::normalize_event(payload);
    if ev.runtime != Runtime::Antigravity {
        return 0;
    }
    let items = flush_notices_vec(&ev);
    if items.is_empty() {
        println!("{{}}");
        return 0;
    }
    adapter::emit_inject(&ev, "ek_notice_flush.py", "PreInvocation", &items.join("\n\n"), t0)
}

#[cfg(test)]
mod tests;
