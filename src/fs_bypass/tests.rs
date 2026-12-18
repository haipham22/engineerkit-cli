//! fs_bypass state lives under EK_FILE_METRICS_DIR / temp_dir, so every test holds TEST_ENV_LOCK.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::MutexGuard;

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!("ek-fsbypass-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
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

struct Sandbox { t: TempDir, _env: EnvGuard, _lock: MutexGuard<'static, ()> }

fn sandbox(tag: &str) -> Sandbox {
    let lock = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let t = TempDir::new(tag);
    let mut env = EnvGuard(Vec::new());
    env.set("EK_FILE_METRICS_DIR", Some(t.0.join("state").to_str().unwrap()));
    Sandbox { t, _env: env, _lock: lock }
}

impl Sandbox {
    fn state(&self, name: &str) -> PathBuf { self.t.0.join("state").join(name) }
    fn read_json(&self, name: &str) -> Value { serde_json::from_str(&fs::read_to_string(self.state(name)).unwrap()).unwrap() }
    fn put(&self, name: &str, v: &Value) {
        fs::create_dir_all(self.t.0.join("state")).unwrap();
        fs::write(self.state(name), v.to_string()).unwrap();
    }
}

/// Session id unique to this process; removes its temp_dir session file on drop.
struct Session(String);

impl Session {
    fn new(tag: &str) -> Self { Session(format!("ektest-{}-{tag}", std::process::id())) }
    fn path(&self) -> PathBuf { env::temp_dir().join(format!("session-{}.json", self.0)) }
}

impl Drop for Session {
    fn drop(&mut self) { let _ = fs::remove_file(self.path()); }
}

#[test]
fn state_file_honors_env_and_falls_back_to_temp() {
    let s = sandbox("statefile");
    assert_eq!(state_file("x.json"), s.state("x.json"));
    let mut env = EnvGuard(Vec::new());
    env.set("EK_FILE_METRICS_DIR", Some(""));
    assert_eq!(state_file("x.json"), env::temp_dir().join("x.json"));
}

#[test]
fn session_pilot_ready_roundtrip() {
    let _s = sandbox("pilot");
    assert!(session_is_pilot_ready(""), "empty session id is always ready");
    let sess = Session::new("pilot");
    assert!(!session_is_pilot_ready(&sess.0));
    fs::write(sess.path(), r#"{"other": 1}"#).unwrap();
    assert!(!session_is_pilot_ready(&sess.0));
    mark_session_pilot_ready(&sess.0);
    assert!(session_is_pilot_ready(&sess.0));
    let v: Value = serde_json::from_str(&fs::read_to_string(sess.path()).unwrap()).unwrap();
    assert_eq!(v["other"], 1, "existing keys preserved");
    mark_session_pilot_ready("");
}

#[test]
fn mark_pilot_ready_creates_file_and_ignores_non_objects() {
    let _s = sandbox("pilot2");
    let fresh = Session::new("fresh");
    mark_session_pilot_ready(&fresh.0);
    assert!(session_is_pilot_ready(&fresh.0));
    let arr = Session::new("arr");
    fs::write(arr.path(), "[1]").unwrap();
    mark_session_pilot_ready(&arr.0);
    assert_eq!(fs::read_to_string(arr.path()).unwrap(), "[1]", "non-object state left untouched");
    assert!(!session_is_pilot_ready(&arr.0));
}

#[test]
fn error_lease_age_window() {
    let s = sandbox("lease");
    assert!(!has_error_lease(), "no lease file");
    s.put("ek-mcp-fs-error-lease.json", &json!({"ts": audit::now_sec_ms() - 5.0}));
    assert!(has_error_lease());
    s.put("ek-mcp-fs-error-lease.json", &json!({"ts": audit::now_sec_ms() - 500.0}));
    assert!(!has_error_lease(), "expired");
    s.put("ek-mcp-fs-error-lease.json", &json!({"ts": audit::now_sec_ms() + 500.0}));
    assert!(!has_error_lease(), "future timestamp");
    s.put("ek-mcp-fs-error-lease.json", &json!("garbage"));
    assert!(!has_error_lease());
}

#[test]
fn transcript_error_detection_sets_lease() {
    let s = sandbox("transcript");
    assert!(!has_transcript_mcp_error(""));
    assert!(!has_transcript_mcp_error(s.t.0.join("missing.jsonl").to_str().unwrap()));
    let clean = s.t.write("clean.jsonl", "line1\nline2\n");
    assert!(!has_transcript_mcp_error(clean.to_str().unwrap()));
    assert!(!has_error_lease());
    let bad = s.t.write("bad.jsonl", "ok\n{\"error\": \"MCP filesystem: timed out after 30s\"}\n");
    assert!(has_transcript_mcp_error(bad.to_str().unwrap()));
    // NOTE: the lease write does not create the state dir (unlike check_or_mark_redirect), so when
    // EK_FILE_METRICS_DIR does not exist yet the error is reported but the lease is silently lost.
    assert!(!s.state("ek-mcp-fs-error-lease.json").exists());
    assert!(!has_error_lease());
    s.t.dir("state");
    assert!(has_transcript_mcp_error(bad.to_str().unwrap()));
    assert_eq!(s.read_json("ek-mcp-fs-error-lease.json")["tool"], "transcript_detected");
    assert!(has_error_lease());
}

#[test]
fn transcript_only_scans_last_lines_of_tail() {
    let s = sandbox("transcript2");
    let mut body = String::from("unknown server: filesystem\n");
    for i in 0..6 { body.push_str(&format!("later {i}\n")); }
    let old = s.t.write("old.jsonl", &body);
    assert!(!has_transcript_mcp_error(old.to_str().unwrap()), "error older than last 6 lines");
    let mut big = "x".repeat(20_000);
    big.push_str("\nno hub config at /x\n");
    let big = s.t.write("big.jsonl", &big);
    assert!(has_transcript_mcp_error(big.to_str().unwrap()), "large file: tail seek still finds it");
}

#[test]
fn strip_native_prefix_variants() {
    assert_eq!(strip_native_prefix("/__native__/a/b").as_deref(), Some("/a/b"));
    assert_eq!(strip_native_prefix("/__BYPASS__/x").as_deref(), Some("/x"));
    assert_eq!(strip_native_prefix("NATIVE:  rel/x ").as_deref(), Some("rel/x"));
    assert_eq!(strip_native_prefix("/bypass:/abs").as_deref(), Some("/abs"));
    assert_eq!(strip_native_prefix("bypass:   "), None);
    assert_eq!(strip_native_prefix("/home/x"), None);
}

#[test]
fn prompt_bypass_keywords() {
    assert!(has_prompt_bypass(&json!({"lastUserInput": "Please BYPASS MCP for this"})));
    assert!(has_prompt_bypass(&json!({"lastUserInput": "dùng native đi"})));
    assert!(!has_prompt_bypass(&json!({"lastUserInput": "read the file"})));
    assert!(!has_prompt_bypass(&json!({})));
}

#[test]
fn redirect_marker_second_hit_passes() {
    let s = sandbox("redirect");
    assert!(!check_or_mark_redirect("s", "Read", ""));
    assert!(!check_or_mark_redirect("s", "Read", "/a"), "first time: mark");
    assert!(check_or_mark_redirect("s", "Read", "/a"), "second time within 60s: allow");
    assert!(!check_or_mark_redirect("s", "Read", "/a"), "marker consumed");
    assert!(!check_or_mark_redirect("", "Read", "/b"));
    let store = s.read_json("ek-mcp-fs-redirects.json");
    assert!(store.get("anon|Read|/b").is_some() && store.get("s|Read|/a").is_some(), "{store}");
}

#[test]
fn redirect_marker_prunes_and_ignores_stale() {
    let s = sandbox("redirect2");
    let now = audit::now_sec_ms();
    s.put("ek-mcp-fs-redirects.json", &json!({"s|Read|/old": now - 1000.0, "s|Read|/mid": now - 100.0, "bad": "x"}));
    assert!(!check_or_mark_redirect("s", "Read", "/mid"), "prior mark older than 60s does not count");
    let store = s.read_json("ek-mcp-fs-redirects.json");
    assert!(store.get("s|Read|/old").is_none() && store.get("bad").is_none(), "{store}");
    assert!(store["s|Read|/mid"].as_f64().unwrap() >= now);
}

#[test]
fn record_bypass_appends_jsonl() {
    let s = sandbox("record");
    record_bypass("sid", "prefix", "Read", "/a/b");
    let raw = fs::read_to_string(s.state("bypass-events.jsonl")).unwrap();
    let row: Value = serde_json::from_str(raw.lines().last().unwrap()).unwrap();
    assert_eq!((row["session_id"].as_str(), row["reason"].as_str(), row["tool"].as_str(), row["path"].as_str()),
               (Some("sid"), Some("prefix"), Some("Read"), Some("/a/b")));
}

#[test]
fn native_prefix_quota_is_one_per_hour() {
    let s = sandbox("quota");
    assert!(consume_native_prefix_quota("s1"));
    assert!(!consume_native_prefix_quota("s1"));
    assert!(consume_native_prefix_quota("s2"));
    assert!(consume_native_prefix_quota(""));
    assert_eq!(s.read_json("ek-mcp-fs-native-quota.json")["anon"]["tokens"], 0);
    let old = audit::now_sec_ms() - 4000.0;
    s.put("ek-mcp-fs-native-quota.json", &json!({"s1": {"tokens": 0, "ts": old}}));
    assert!(consume_native_prefix_quota("s1"), "expired entry resets quota");
}
