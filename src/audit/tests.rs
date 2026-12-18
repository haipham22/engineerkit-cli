use super::*;
use crate::adapter::{NormalizedEvent, Runtime};
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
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

fn ev(hook_event: &str) -> NormalizedEvent {
    NormalizedEvent {
        runtime: Runtime::Antigravity,
        hook_event: hook_event.into(),
        session_id: "sess-audit".into(),
        transcript_path: String::new(),
        cwd: PathBuf::from("/"),
        plugin_root: PathBuf::from("/"),
        artifact_dir: String::new(),
        invocation_num: None,
        tool_name: "Read".into(),
        tool_input: json!({}),
        raw_args: json!({}),
    }
}

fn read_rows(path: &Path) -> Vec<Value> {
    fs::read_to_string(path).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

#[test]
fn clocks_are_after_2020() {
    assert!(now_sec_ms() > 1_577_836_800.0);
    assert!(now_ns() > 1_577_836_800_000_000_000);
    let v = now_sec_ms();
    assert_eq!((v * 1000.0).round() / 1000.0, v, "rounded to ms");
}

#[test]
fn metrics_dir_prefers_explicit_env_then_home() {
    let _l = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut g = EnvGuard::default();
    g.set("EK_FILE_METRICS_DIR", "/some/explicit/dir");
    assert_eq!(metrics_dir(), PathBuf::from("/some/explicit/dir"));
    g.set("EK_FILE_METRICS_DIR", "");
    g.set("HOME", "/fake/home");
    assert_eq!(metrics_dir(), PathBuf::from("/fake/home/.cache/ek-file-metrics"));
    g.unset("EK_FILE_METRICS_DIR");
    assert_eq!(metrics_dir(), PathBuf::from("/fake/home/.cache/ek-file-metrics"));
}

#[test]
fn append_jsonl_appends_and_rotates() {
    let _l = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("audit-append");
    let dir = tmp.path().join("metrics");
    let mut g = EnvGuard::default();
    g.set("EK_FILE_METRICS_DIR", &dir);
    append_jsonl("x.jsonl", &json!({"a": 1}));
    append_jsonl("x.jsonl", &json!({"a": 2}));
    let rows = read_rows(&dir.join("x.jsonl"));
    assert_eq!(rows, vec![json!({"a": 1}), json!({"a": 2})]);

    // Oversized log is rotated to .1 before the next append.
    let f = fs::OpenOptions::new().write(true).open(dir.join("x.jsonl")).unwrap();
    f.set_len(MAX_LOG_BYTES).unwrap();
    drop(f);
    append_jsonl("x.jsonl", &json!({"a": 3}));
    assert_eq!(fs::metadata(dir.join("x.jsonl.1")).unwrap().len(), MAX_LOG_BYTES);
    assert_eq!(read_rows(&dir.join("x.jsonl")), vec![json!({"a": 3})]);
}

#[test]
fn append_jsonl_silently_skips_uncreatable_dir() {
    let _l = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("audit-baddir");
    let blocker = tmp.path().join("file");
    fs::write(&blocker, "x").unwrap();
    let mut g = EnvGuard::default();
    g.set("EK_FILE_METRICS_DIR", blocker.join("sub"));
    append_jsonl("x.jsonl", &json!({"a": 1}));
    assert!(!blocker.join("sub").exists());
    assert_eq!(fs::read_to_string(&blocker).unwrap(), "x");
}

#[test]
fn redact_command_masks_secrets() {
    assert_eq!(redact_command("aws AKIAABCDEFGHIJKLMNOP"), "aws [REDACTED]");
    assert_eq!(redact_command("x sk-abcdefghijklmnop y"), "x [REDACTED] y");
    assert_eq!(redact_command("ghp_abcdefghijklmnopqrst"), "[REDACTED]");
    assert_eq!(redact_command("glpat-abcdefghijkl1"), "[REDACTED]");
    assert_eq!(redact_command("curl -H 'Authorization: Bearer abcdefgh123'"), "curl -H 'Authorization: Bearer [REDACTED]'");
    assert_eq!(redact_command("mysql --password=hunter22 db"), "mysql --password=[REDACTED] db");
    assert_eq!(redact_command("API_KEY: abc123;"), "API_KEY: [REDACTED];");
    assert_eq!(redact_command("git clone https://user:pass@host/repo"), "git clone https://user:[REDACTED]@host/repo");
    assert_eq!(redact_command("  ls  "), "ls");
}

#[test]
fn redact_command_flattens_newlines_and_truncates() {
    assert_eq!(redact_command("a\r\nb\nc"), "a ↵ b ↵ c");
    let long = "é".repeat(500);
    let out = redact_command(&long);
    assert_eq!(out.chars().count(), MAX_CMD_CHARS);
}

#[test]
fn quote_state_tracks_quotes_and_escapes() {
    let mut q = QuoteState::default();
    assert!(q.step(b'a'));
    assert!(!q.step(b'\\'));
    assert!(!q.step(b'|'), "escaped byte is not unquoted");
    assert!(!q.step(b'\''));
    assert!(!q.step(b'|'));
    assert!(!q.step(b'"'), "double quote inside single quotes is literal");
    assert!(!q.step(b'\\'), "backslash in single quotes does not escape");
    assert!(!q.step(b'\''));
    assert!(q.step(b'x'));
    assert!(!q.step(b'"'));
    assert!(!q.step(b'\''), "single quote inside double quotes is literal");
    assert!(!q.step(b'"'));
    assert!(q.step(b'y'));
}

#[test]
fn scan_shell_flags_detects_operators() {
    assert_eq!(scan_shell_flags("ls"), (false, false, false));
    assert_eq!(scan_shell_flags("ls | wc"), (true, false, false));
    assert_eq!(scan_shell_flags("a || b"), (false, true, false));
    assert_eq!(scan_shell_flags("a && b"), (false, true, false));
    assert_eq!(scan_shell_flags("a; b"), (false, true, false));
    assert_eq!(scan_shell_flags("a\nb"), (false, true, false));
    assert_eq!(scan_shell_flags("a > f"), (false, false, true));
    assert_eq!(scan_shell_flags("a < f"), (false, false, true));
    assert_eq!(scan_shell_flags("echo 'a|b' \"c>d\" e\\;f"), (false, false, false));
    assert_eq!(scan_shell_flags("a | b > c && d"), (true, true, true));
}

#[test]
fn extract_cmd_head_skips_env_and_mise() {
    assert_eq!(extract_cmd_head("ls -la"), "ls");
    assert_eq!(extract_cmd_head("FOO=1 BAR=2 /usr/bin/git status"), "git");
    assert_eq!(extract_cmd_head("mise exec -- cargo test"), "cargo");
    assert_eq!(extract_cmd_head("/opt/bin/mise exec -- 'npm' run"), "npm");
    assert_eq!(extract_cmd_head("mise exec"), "mise");
    assert_eq!(extract_cmd_head("--flag=1"), "--flag=1");
    assert_eq!(extract_cmd_head(""), "");
    assert_eq!(extract_cmd_head("A=1"), "");
}

#[test]
fn record_hook_event_writes_row_with_redacted_reason() {
    let _l = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("audit-hook");
    let mut g = EnvGuard::default();
    g.set("EK_FILE_METRICS_DIR", tmp.path());
    let t0 = Instant::now();
    let long_reason = format!("token=abc123 {}", "x".repeat(400));
    record_hook_event("hook-a", &ev("PreToolUse"), "", "deny", Some(&long_reason), t0);
    record_hook_event("hook-b", &ev("X"), "PostToolUse", "allow", Some(""), t0);
    let rows = read_rows(&tmp.path().join("hook-events.jsonl"));
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["hook"], "hook-a");
    assert_eq!(rows[0]["event"], "PreToolUse", "falls back to ev.hook_event");
    assert_eq!(rows[0]["runtime"], "antigravity");
    assert_eq!(rows[0]["session_id"], "sess-audit");
    assert_eq!(rows[0]["tool"], "Read");
    assert_eq!(rows[0]["decision"], "deny");
    let reason = rows[0]["reason"].as_str().unwrap();
    assert!(reason.starts_with("token=[REDACTED] x"));
    assert_eq!(reason.chars().count(), MAX_REASON_CHARS);
    assert!(rows[0]["ms"].as_f64().unwrap() >= 0.0);
    assert_eq!(rows[1]["event"], "PostToolUse");
    assert!(rows[1].get("reason").is_none(), "empty reason omitted");
}

#[test]
fn record_command_event_writes_flags_and_head() {
    let _l = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("audit-cmd");
    let mut g = EnvGuard::default();
    g.set("EK_FILE_METRICS_DIR", tmp.path());
    record_command_event("s1", "claude", "PASSWORD=x cat a | grep b > out", 12.3456, true);
    record_command_event("s2", "antigravity", "ls", -5.0, false);
    let rows = read_rows(&tmp.path().join("command-events.jsonl"));
    assert_eq!(rows[0]["cmd_head"], "cat");
    assert_eq!(rows[0]["has_pipe"], true);
    assert_eq!(rows[0]["has_chain"], false);
    assert_eq!(rows[0]["has_redirect"], true);
    assert_eq!(rows[0]["wall_ms"], 12.35);
    assert_eq!(rows[0]["is_error"], true);
    assert_eq!(rows[0]["cmd"], "PASSWORD=[REDACTED] cat a | grep b > out");
    assert_eq!(rows[1]["wall_ms"], 0.0);
    assert_eq!(rows[1]["runtime"], "antigravity");
    assert_eq!(rows[1]["session_id"], "s2");
}
