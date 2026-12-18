use crate::adapter::{self, NormalizedEvent, Runtime};
use crate::audit;
use crate::dev_rules_env::build_reminder_context;
use crate::notice_flush;
use crate::user_diff;
use serde_json::{json, Map, Value};
use std::env;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::process;
use std::time::Instant;

fn abspath(p: &Path) -> String {
    let full = if p.is_absolute() { p.to_path_buf() } else { env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join(p) };
    let mut out = PathBuf::new();
    for c in full.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => { out.pop(); }
            other => out.push(other.as_os_str()),
        }
    }
    out.to_string_lossy().into_owned()
}

const RECENT_TTL_MS: f64 = 5.0 * 60.0 * 1000.0;
const PENDING_TTL_MS: f64 = 30.0 * 1000.0;
const TRANSCRIPT_MARKER: &str = "## **[IMPORTANT] Consider Modularization:**";

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let yr = y - i64::from(m <= 2);
    let era = if yr >= 0 { yr } else { yr - 399 } / 400;
    let yoe = yr - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn parse_iso_ms(s: &str) -> Option<f64> {
    if s.len() < 19 { return None; }
    let (y, mo, d): (i64, i64, i64) = (s.get(0..4)?.parse().ok()?, s.get(5..7)?.parse().ok()?, s.get(8..10)?.parse().ok()?);
    let (h, mi, se): (i64, i64, i64) = (s.get(11..13)?.parse().ok()?, s.get(14..16)?.parse().ok()?, s.get(17..19)?.parse().ok()?);
    let (mut rest, mut frac_ms) = (&s[19..], 0.0);
    if let Some(r) = rest.strip_prefix('.') {
        let digits: String = r.chars().take_while(char::is_ascii_digit).collect();
        frac_ms = format!("0.{digits}").parse::<f64>().unwrap_or(0.0) * 1000.0;
        rest = &r[digits.len()..];
    }
    let offset_sec: i64 = if rest.starts_with('+') || rest.starts_with('-') {
        let sign = if rest.starts_with('-') { -1 } else { 1 };
        let oh: i64 = rest.get(1..3)?.parse().ok()?;
        // "+HH", "+HHMM" and "+HH:MM" are all valid ISO-8601 offsets.
        let mins = rest[3..].trim_start_matches(':');
        let om: i64 = if mins.is_empty() { 0 } else { mins.get(0..2)?.parse().ok()? };
        sign * (oh * 3600 + om * 60)
    } else { 0 };
    Some(((days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + se - offset_sec) as f64) * 1000.0 + frac_ms)
}

fn parse_ts(val: Option<&Value>) -> Option<f64> {
    let v = val?;
    v.as_f64().or_else(|| v.as_str().and_then(parse_iso_ms))
}

fn prune_scopes(scopes: Option<&Value>, now_ms: f64) -> Map<String, Value> {
    let mut fresh = Map::new();
    let Some(obj) = scopes.and_then(Value::as_object) else { return fresh };
    for (k, st) in obj {
        if !st.is_object() {
            continue;
        }
        let recent = parse_ts(st.get("lastInjectedAt")).is_some_and(|t| (now_ms - t).abs() < RECENT_TTL_MS);
        let pending = parse_ts(st.get("pendingAt")).is_some_and(|t| (now_ms - t).abs() < PENDING_TTL_MS);
        if recent || pending {
            fresh.insert(k.clone(), st.clone());
        }
    }
    fresh
}

fn was_transcript_recently_injected(transcript_path: &str, scope_key: &str) -> bool {
    if transcript_path.is_empty() || transcript_path == "/dev/null" {
        return false;
    }
    let Ok(mut f) = File::open(transcript_path) else { return false };
    let Ok(len) = f.metadata().map(|m| m.len()) else { return false };
    if len == 0 {
        return false;
    }
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(65536)));
    let mut buf = Vec::new();
    if f.read_to_end(&mut buf).is_err() {
        return false;
    }
    let text = String::from_utf8_lossy(&buf);
    let all_lines: Vec<&str> = text.lines().collect();
    let tail = &all_lines[all_lines.len().saturating_sub(150)..];
    if !tail.iter().any(|l| l.contains(TRANSCRIPT_MARKER)) {
        return false;
    }
    let cwd_line = format!("- CWD: {scope_key}");
    let wd_line = format!("- Working directory: {scope_key}");
    tail.iter().any(|l| {
        let t = l.trim();
        t == cwd_line || t == wd_line
    })
}

fn session_state_path(session_id: &str) -> PathBuf {
    env::temp_dir().join(format!("session-{session_id}.json"))
}

fn reserve_and_mark_scope(session_id: &str, scope_key: &str, transcript_path: &str) -> bool {
    let already = was_transcript_recently_injected(transcript_path, scope_key);
    if session_id.is_empty() {
        return !already;
    }
    let now_ms = (audit::now_sec_ms() * 1000.0).round();
    let path = session_state_path(session_id);
    let mut state = fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let rem_orig = state.get("devRulesReminder").and_then(Value::as_object).cloned().unwrap_or_default();
    let mut scopes = prune_scopes(rem_orig.get("scopes"), now_ms);
    let sc = scopes.get(scope_key).and_then(Value::as_object).cloned().unwrap_or_default();
    if parse_ts(sc.get("lastInjectedAt")).is_some_and(|t| now_ms - t < RECENT_TTL_MS)
        || parse_ts(sc.get("pendingAt")).is_some_and(|t| now_ms - t < PENDING_TTL_MS)
    {
        return false;
    }
    let mut next_sc = sc;
    next_sc.remove("pendingAt");
    next_sc.insert("lastInjectedAt".into(), json!(now_ms));
    scopes.insert(scope_key.to_string(), Value::Object(next_sc));
    let mut next_rem = rem_orig;
    next_rem.insert("scopes".into(), Value::Object(scopes));
    if let Some(o) = state.as_object_mut() {
        o.insert("devRulesReminder".into(), Value::Object(next_rem));
    }
    let tmp = path.with_extension(format!("{}.tmp", process::id()));
    if fs::write(&tmp, serde_json::to_string_pretty(&state).unwrap_or_else(|_| state.to_string())).is_ok() {
        let _ = fs::rename(&tmp, &path);
    }
    !already
}

pub fn compute_dev_rules_text(payload: &Value, ev: &NormalizedEvent, cfg: &Value) -> String {
    if payload.is_null() || !adapter::is_hook_enabled(cfg, "dev-rules-reminder") {
        return String::new();
    }
    if ev.runtime == Runtime::Antigravity && !matches!(ev.invocation_num, None | Some(0)) {
        return String::new();
    }
    let scope_key = abspath(&ev.cwd);
    if !reserve_and_mark_scope(&ev.session_id, &scope_key, &ev.transcript_path) {
        return String::new();
    }
    build_reminder_context(&ev.cwd, &ev.plugin_root, ev.runtime, cfg)
}

pub fn run_dev_rules_reminder(payload: &Value, t0: Instant) -> i32 {
    if payload.is_null() {
        return 0;
    }
    let ev = adapter::normalize_event(payload);
    let cfg = adapter::load_config(&ev.cwd, ev.runtime);
    let text = compute_dev_rules_text(payload, &ev, &cfg);
    adapter::emit_inject(&ev, "dev_rules_reminder.py", "UserPromptSubmit", &text, t0)
}

pub fn run_pre_invocation(payload: &Value, t0: Instant) -> i32 {
    let ev = adapter::normalize_event(payload);
    if ev.runtime != Runtime::Antigravity { return run_dev_rules_reminder(payload, t0); }
    let cfg = adapter::load_config(&ev.cwd, ev.runtime);
    let mut parts = Vec::new();
    let rules_text = compute_dev_rules_text(payload, &ev, &cfg);
    let periodic_turn = ev.invocation_num.is_some_and(|n| n > 0 && n % 12 == 0);
    if !rules_text.is_empty() { parts.push(rules_text); }
    if !parts.is_empty() || periodic_turn {
        if let Some(rem) = crate::fs_router::compact_cli_reminder(&ev, &cfg) { parts.push(rem.to_string()); }
    }
    parts.extend(notice_flush::flush_notices_vec(&ev));
    let mut steps = Vec::new();
    let joined = parts.join("\n\n");
    if !joined.is_empty() { steps.push(json!({"systemMessage": {"systemMessage": joined}})); }
    if let Some(md) = user_diff::flush_user_diffs(&ev, &cfg) { steps.push(user_diff::user_markdown_step(&md)); }
    audit::record_hook_event("pre-invocation", &ev, "PreInvocation", if steps.is_empty() { "noop" } else { "inject" }, None, t0);
    if steps.is_empty() { println!("{{}}"); } else { println!("{}", json!({"injectSteps": steps})); }
    0
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_hooks;
