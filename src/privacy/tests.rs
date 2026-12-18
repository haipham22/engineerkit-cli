use super::*;
use crate::adapter::NormalizedEvent;
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Unique, self-cleaning temp dir for one test.
struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let p = env::temp_dir().join(format!("ek-test-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        TempDir(fs::canonicalize(&p).unwrap())
    }
    fn path(&self) -> &Path { &self.0 }
}
impl Drop for TempDir {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

/// Sets env vars and restores previous values on drop. Hold TEST_ENV_LOCK while alive.
#[derive(Default)]
struct EnvGuard(Vec<(&'static str, Option<OsString>)>);
impl EnvGuard {
    fn remember(&mut self, k: &'static str) {
        if !self.0.iter().any(|(n, _)| *n == k) { self.0.push((k, env::var_os(k))); }
    }
    fn set(&mut self, k: &'static str, v: impl AsRef<OsStr>) { self.remember(k); env::set_var(k, v); }
    fn unset(&mut self, k: &'static str) { self.remember(k); env::remove_var(k); }
}
impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (k, v) in self.0.drain(..).rev() {
            match v { Some(val) => env::set_var(k, val), None => env::remove_var(k) }
        }
    }
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
    crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn event(runtime: Runtime, tool: &str, input: Value) -> NormalizedEvent {
    NormalizedEvent {
        runtime,
        hook_event: String::new(),
        session_id: "s-priv".into(),
        transcript_path: String::new(),
        cwd: PathBuf::from("/"),
        plugin_root: PathBuf::from("/"),
        artifact_dir: String::new(),
        invocation_num: None,
        tool_name: tool.into(),
        tool_input: input.clone(),
        raw_args: input,
    }
}

fn enabled() -> Value { json!({"hooks": {"privacy-block": true}}) }

/// Isolated env for run_* entry points: no real configs, audit rows into tmp.
fn hook_env(tmp: &TempDir) -> EnvGuard {
    let mut g = EnvGuard::default();
    g.set("HOME", tmp.path());
    g.set("EK_FILE_METRICS_DIR", tmp.path());
    g.set("EK_CONFIG_GLOBAL", "");
    g.set("EK_CONFIG_LOCAL", tmp.path().join("ek.json"));
    g.set("CLAUDE_PROJECT_DIR", tmp.path());
    g.set("CLAUDE_PLUGIN_ROOT", tmp.path());
    g
}

fn decisions(tmp: &TempDir) -> Vec<(String, String)> {
    fs::read_to_string(tmp.path().join("hook-events.jsonl")).unwrap_or_default().lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .map(|r| (r["hook"].as_str().unwrap().to_string(), r["decision"].as_str().unwrap().to_string()))
        .collect()
}

#[test]
fn percent_decode_handles_valid_and_invalid_escapes() {
    assert_eq!(percent_decode("%2Eenv"), ".env");
    assert_eq!(percent_decode("a%2fb"), "a/b");
    assert_eq!(percent_decode("%zz%"), "%zz%");
    assert_eq!(percent_decode("x%2"), "x%2");
    assert_eq!(percent_decode("plain"), "plain");
}

#[test]
fn safe_template_files() {
    assert!(is_safe_file("cfg/.env.example"));
    assert!(is_safe_file(".ENV.SAMPLE"));
    assert!(is_safe_file("x/secrets.yml.template"));
    assert!(!is_safe_file(".env"));
}

#[test]
fn privacy_sensitive_paths() {
    for p in [".env", ".env.local", "app/prod.env", "a/.env.dev", "Credentials.json", "secrets.yaml", "secret.yml",
              "tls/server.pem", "my.key", "~/.ssh/id_rsa.pub", "id_ed25519", "APPROVED:.env", "%2Eenv", "dir\\.env"] {
        assert!(is_privacy_sensitive(p), "{p}");
    }
    for p in ["", "src/main.rs", ".env.example", "environment.ts", "keys.rs"] {
        assert!(!is_privacy_sensitive(p), "{p}");
    }
}

#[test]
fn approval_prefix() {
    assert!(has_approval_prefix("APPROVED:.env"));
    assert!(!has_approval_prefix(".env"));
}

#[test]
fn extract_mcp_paths_scans_all_scopes() {
    let input = json!({
        "file": "a", "dir": "", "files": ["b", "", 3],
        "arguments": {"path": "c", "paths": ["d"]},
        "Arguments": {"source": "e", "destination": "f", "arguments": {"file_path": "g", "dirs": ["h"]}}
    });
    assert_eq!(extract_mcp_paths(&input), vec!["a", "b", "c", "d", "e", "f", "g", "h"]);
    assert!(extract_mcp_paths(&json!("str")).is_empty());
    assert!(extract_mcp_paths(&json!({"arguments": "not-object"})).is_empty());
}

#[test]
fn extract_tool_paths_fields_and_command() {
    let input = json!({"file_path": "a", "path": "", "pattern": "*.env", "command": "cat .env"});
    assert_eq!(extract_tool_paths(&input), vec!["a", "*.env", ".env"]);
    assert!(extract_tool_paths(&json!(null)).is_empty());
}

#[test]
fn claude_block_message_embeds_prompt_json() {
    let msg = format_claude_block_message("C:\\proj\\.env");
    assert!(msg.contains("PRIVACY BLOCK"));
    assert!(msg.contains("File:\x1b[0m C:\\proj\\.env"));
    let start = msg.find("@@PRIVACY_PROMPT_START@@\x1b[0m\n").unwrap() + "@@PRIVACY_PROMPT_START@@\x1b[0m\n".len();
    let end = msg.find("\n\x1b[90m@@PRIVACY_PROMPT_END@@").unwrap();
    let data: Value = serde_json::from_str(&msg[start..end]).unwrap();
    assert_eq!(data["type"], "PRIVACY_PROMPT");
    assert_eq!(data["basename"], ".env");
    assert_eq!(data["question"]["options"][0]["description"], "Allow reading .env this time");
    assert!(msg.contains("cat \"C:\\proj\\.env\""));
}

#[test]
fn mcp_privacy_violation_respects_config_and_approval() {
    let ev = event(Runtime::Claude, "call_tool", json!({"arguments": {"file": "src/a.rs", "files": ["APPROVED:.env", "x/.env"]}}));
    assert_eq!(check_mcp_privacy_violation(&ev, &enabled()).as_deref(), Some("x/.env"));
    assert_eq!(check_mcp_privacy_violation(&ev, &json!({"hooks": {"privacy-block": false}})), None);
    assert_eq!(check_mcp_privacy_violation(&ev, &json!({"privacyBlock": false})), None);
    let ok = event(Runtime::Claude, "call_tool", json!({"file": "APPROVED:.env"}));
    assert_eq!(check_mcp_privacy_violation(&ok, &enabled()), None);
}

#[test]
fn evaluate_privacy_block_cases() {
    let cfg = enabled();
    let read = event(Runtime::Claude, "Read", json!({"file_path": "/p/.env"}));
    assert_eq!(evaluate_privacy_block(&read, &cfg), Some(("/p/.env".to_string(), false)));
    let agy = event(Runtime::Antigravity, "Read", json!({"file_path": "/p/id_rsa"}));
    assert_eq!(evaluate_privacy_block(&agy, &cfg), Some(("/p/id_rsa".to_string(), true)));
    let ek = event(Runtime::Claude, "Bash", json!({"command": "ek read config/.env"}));
    // The bare ".env" regex hit precedes the ek argument "config/.env" in candidate order.
    assert_eq!(evaluate_privacy_block(&ek, &cfg), Some((".env".to_string(), false)));

    // Plain bash only warns; approval prefix logs and allows; clean path allows; disabled config allows.
    assert_eq!(evaluate_privacy_block(&event(Runtime::Claude, "Bash", json!({"command": "cat .env"})), &cfg), None);
    assert_eq!(evaluate_privacy_block(&event(Runtime::Claude, "Read", json!({"file_path": "APPROVED:../.env"})), &cfg), None);
    assert_eq!(evaluate_privacy_block(&event(Runtime::Claude, "Read", json!({"file_path": "APPROVED:/abs/.env"})), &cfg), None);
    assert_eq!(evaluate_privacy_block(&event(Runtime::Claude, "Read", json!({"file_path": "src/a.rs"})), &cfg), None);
    assert_eq!(evaluate_privacy_block(&read, &json!({"privacyBlock": false})), None);
}

#[test]
fn run_privacy_block_exit_codes() {
    let _l = lock();
    let tmp = TempDir::new("priv-run");
    let _g = hook_env(&tmp);
    let t0 = Instant::now();
    let claude_env = json!({"session_id": "s", "tool_name": "Read", "tool_input": {"file_path": "/p/.env"}});
    let claude_ok = json!({"session_id": "s", "tool_name": "Read", "tool_input": {"file_path": "/p/a.rs"}});
    let agy_env = json!({"conversationId": "c", "toolCall": {"name": "read_file", "args": {"Path": "/p/.env"}}});
    let agy_ok = json!({"conversationId": "c", "toolCall": {"name": "read_file", "args": {"Path": "/p/a.rs"}}});
    assert_eq!(run_privacy_block(&claude_env, t0), 2);
    assert_eq!(run_privacy_block(&claude_ok, t0), 0);
    assert_eq!(run_privacy_block(&agy_env, t0), 0);
    assert_eq!(run_privacy_block(&agy_ok, t0), 0);
    assert_eq!(run_privacy_block(&Value::Null, t0), 0);
    let d = decisions(&tmp);
    let got: Vec<&str> = d.iter().map(|(_, dec)| dec.as_str()).collect();
    assert_eq!(&got[..4], ["deny", "allow", "ask", "allow"]);
    assert!(d.iter().all(|(h, _)| h == "privacy_block.py"));
}

#[test]
fn run_mcp_privacy_guard_exit_codes() {
    let _l = lock();
    let tmp = TempDir::new("priv-mcp");
    let _g = hook_env(&tmp);
    let t0 = Instant::now();
    let claude_bad = json!({"session_id": "s", "tool_name": "call_tool", "tool_input": {"arguments": {"file": "x/.env"}}});
    let claude_ok = json!({"session_id": "s", "tool_name": "call_tool", "tool_input": {"arguments": {"file": "x/a.rs"}}});
    let agy_bad = json!({"conversationId": "c", "toolCall": {"name": "call_mcp_tool", "args": {"Arguments": {"file": "x/.env"}}}});
    let agy_ok = json!({"conversationId": "c", "toolCall": {"name": "call_mcp_tool", "args": {"Arguments": {"file": "x/a.rs"}}}});
    assert_eq!(run_mcp_privacy_guard(&claude_bad, t0), 2);
    assert_eq!(run_mcp_privacy_guard(&claude_ok, t0), 0);
    assert_eq!(run_mcp_privacy_guard(&agy_bad, t0), 0);
    assert_eq!(run_mcp_privacy_guard(&agy_ok, t0), 0);
    assert_eq!(run_mcp_privacy_guard(&Value::Null, t0), 0);
    let d = decisions(&tmp);
    let got: Vec<&str> = d.iter().map(|(_, dec)| dec.as_str()).collect();
    assert_eq!(&got[..4], ["deny", "allow", "ask", "allow"]);
    assert!(d.iter().all(|(h, _)| h == "mcp_file_privacy_guard.py"));
}

#[test]
fn run_entry_points_null_payload_under_antigravity_env() {
    let _l = lock();
    let tmp = TempDir::new("priv-null");
    let mut g = hook_env(&tmp);
    g.set("PLUGIN_ROOT", tmp.path());
    g.unset("CLAUDE_PLUGIN_ROOT");
    let t0 = Instant::now();
    assert_eq!(run_privacy_block(&Value::Null, t0), 0);
    assert_eq!(run_mcp_privacy_guard(&Value::Null, t0), 0);
    assert_eq!(decisions(&tmp), vec![
        ("privacy_block.py".to_string(), "allow".to_string()),
        ("mcp_file_privacy_guard.py".to_string(), "allow".to_string()),
    ]);
}
