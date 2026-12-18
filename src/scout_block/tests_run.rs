//! Tests for the hook entry points; they read env (HOME, CLAUDE_*), so each holds TEST_ENV_LOCK.
use super::*;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use serde_json::json;

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!("ek-scoutrun-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        fs::create_dir_all(&p).unwrap();
        TempDir(fs::canonicalize(&p).unwrap())
    }
    fn write(&self, rel: &str, body: &str) -> PathBuf {
        let p = self.0.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, body).unwrap();
        p
    }
    fn dir(&self, rel: &str) -> PathBuf {
        let p = self.0.join(rel);
        fs::create_dir_all(&p).unwrap();
        p
    }
}

impl Drop for TempDir {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

/// Saves env vars on first touch and restores them on drop. Hold TEST_ENV_LOCK while alive.
struct EnvGuard(Vec<(String, Option<std::ffi::OsString>)>);

impl EnvGuard {
    fn set(&mut self, key: &str, val: Option<&str>) {
        if !self.0.iter().any(|(k, _)| k == key) { self.0.push((key.to_string(), std::env::var_os(key))); }
        match val { Some(v) => std::env::set_var(key, v), None => std::env::remove_var(key) }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (k, v) in self.0.drain(..).rev() {
            match v { Some(v) => std::env::set_var(&k, v), None => std::env::remove_var(&k) }
        }
    }
}

struct Sandbox { t: TempDir, _env: EnvGuard }

fn sandbox(tag: &str) -> Sandbox {
    let t = TempDir::new(tag);
    let mut env = EnvGuard(Vec::new());
    env.set("HOME", Some(t.dir("home").to_str().unwrap()));
    env.set("EK_FILE_METRICS_DIR", Some(t.dir("metrics").to_str().unwrap()));
    env.set("CLAUDE_PROJECT_DIR", Some(t.dir("proj").to_str().unwrap()));
    env.set("CLAUDE_PLUGIN_ROOT", Some(t.dir("plugin").to_str().unwrap()));
    for k in ["PLUGIN_ROOT", "EK_CONFIG_GLOBAL", "EK_CONFIG_LOCAL"] { env.set(k, None); }
    Sandbox { t, _env: env }
}

impl Sandbox {
    fn last_event(&self) -> Value {
        let raw = fs::read_to_string(self.t.0.join("metrics/hook-events.jsonl")).expect("hook-events.jsonl");
        serde_json::from_str(raw.lines().last().unwrap()).unwrap()
    }
    fn disable_scout(&self) { self.t.write("proj/.ek.json", r#"{"hooks": {"scout-block": false}}"#); }
}

fn claude(tool: &str, input: Value) -> Value { json!({"session_id": "s1", "tool_name": tool, "tool_input": input}) }

fn agy(name: &str, args: Value) -> Value { json!({"conversationId": "c1", "toolCall": {"name": name, "args": args}}) }

#[test]
fn scout_block_claude_block_and_allow() {
    let _l = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let s = sandbox("claude");
    assert_eq!(run_scout_block(&claude("Read", json!({"file_path": "dist/a.js"})), Instant::now()), 2);
    let ev = s.last_event();
    assert_eq!((ev["hook"].as_str(), ev["decision"].as_str()), (Some("scout_block.py"), Some("deny")));
    assert!(ev["reason"].as_str().unwrap().contains("dist/a.js"));
    assert_eq!(run_scout_block(&claude("Read", json!({"file_path": "src/a.rs"})), Instant::now()), 0);
    assert_eq!(s.last_event()["decision"], "allow");
}

#[test]
fn scout_block_null_and_malformed_payloads() {
    let _l = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let s = sandbox("null");
    assert_eq!(run_scout_block(&Value::Null, Instant::now()), 2);
    assert!(s.last_event()["reason"].as_str().unwrap().contains("Empty input"));
    // tool_input not an object: warn and allow without logging a decision
    assert_eq!(run_scout_block(&json!({"tool_name": "Read", "tool_input": "dist/a.js"}), Instant::now()), 0);
    assert_eq!(s.last_event()["decision"], "deny", "no new event appended");
}

#[test]
fn scout_block_antigravity() {
    let _l = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let s = sandbox("agy");
    assert_eq!(run_scout_block(&agy("read_file", json!({"Path": "node_modules/x.js"})), Instant::now()), 0);
    let ev = s.last_event();
    assert_eq!((ev["runtime"].as_str(), ev["decision"].as_str()), (Some("antigravity"), Some("deny")));
    assert_eq!(run_scout_block(&agy("read_file", json!({"Path": "src/x.rs"})), Instant::now()), 0);
    assert_eq!(s.last_event()["decision"], "allow");
}

#[test]
fn scout_block_disabled_by_config() {
    let _l = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let s = sandbox("off");
    s.disable_scout();
    assert_eq!(run_scout_block(&claude("Read", json!({"file_path": "dist/a.js"})), Instant::now()), 0);
    assert!(!s.t.0.join("metrics/hook-events.jsonl").exists(), "claude disabled path logs nothing");
    assert_eq!(run_scout_block(&agy("read_file", json!({"Path": "dist/a.js"})), Instant::now()), 0);
    assert_eq!(s.last_event()["decision"], "allow");
}

#[test]
fn pre_guard_scout_and_null() {
    let _l = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let s = sandbox("pre");
    assert_eq!(run_pre_guard(&claude("Read", json!({"file_path": "dist/a.js"})), Instant::now()), 2);
    assert_eq!(s.last_event()["hook"], "scout_block.py");
    assert_eq!(run_pre_guard(&Value::Null, Instant::now()), 2);
    assert!(s.last_event()["reason"].as_str().unwrap().contains("Empty input"));
    assert_eq!(run_pre_guard(&claude("Read", json!({"file_path": "src/a.rs"})), Instant::now()), 0);
    let ev = s.last_event();
    assert_eq!((ev["hook"].as_str(), ev["decision"].as_str()), (Some("privacy_block.py"), Some("allow")));
}

#[test]
fn pre_guard_privacy_block() {
    let _l = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let s = sandbox("priv");
    assert_eq!(run_pre_guard(&claude("Read", json!({"file_path": ".env"})), Instant::now()), 2);
    let ev = s.last_event();
    assert_eq!((ev["hook"].as_str(), ev["decision"].as_str()), (Some("privacy_block.py"), Some("deny")));
    assert_eq!(run_pre_guard(&agy("read_file", json!({"Path": ".env"})), Instant::now()), 0);
    let ev = s.last_event();
    assert_eq!(ev["decision"], "ask");
    assert!(ev["reason"].as_str().unwrap().contains("Sensitive file access requires user approval"));
    assert_eq!(run_pre_guard(&agy("read_file", json!({"Path": "src/x.rs"})), Instant::now()), 0);
    assert_eq!(s.last_event()["decision"], "allow");
}

#[test]
fn pre_guard_null_with_scout_disabled() {
    let _l = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let s = sandbox("preoff");
    s.disable_scout();
    assert_eq!(run_pre_guard(&Value::Null, Instant::now()), 0);
    assert!(!s.t.0.join("metrics/hook-events.jsonl").exists());
    // a non-object tool_input skips the scout check but still runs privacy
    assert_eq!(run_pre_guard(&json!({"tool_name": "Read", "tool_input": 5}), Instant::now()), 0);
    assert_eq!(s.last_event()["decision"], "allow");
}
