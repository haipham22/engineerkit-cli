use super::*;
use std::ffi::OsString;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Unique, self-cleaning temp dir (pid + tag + counter keeps parallel tests apart).
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("ek-mt-test-{}-{tag}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        TempDir(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// Writes `rel` under the temp dir (parents created) and returns its absolute path string.
    fn write(&self, rel: &str, body: &str) -> String {
        let p = self.0.join(rel);
        fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
        fs::write(&p, body).expect("write file");
        p.to_string_lossy().into_owned()
    }

    fn abs(&self, rel: &str) -> String {
        self.0.join(rel).to_string_lossy().into_owned()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Sets/removes env vars and restores the previous values on drop. Hold TEST_ENV_LOCK while alive.
struct EnvGuard(Vec<(&'static str, Option<OsString>)>);

impl EnvGuard {
    fn set(vars: &[(&'static str, Option<&str>)]) -> Self {
        let saved = vars.iter().map(|(k, _)| (*k, std::env::var_os(k))).collect();
        for (k, v) in vars {
            match v {
                Some(val) => std::env::set_var(k, val),
                None => std::env::remove_var(k),
            }
        }
        EnvGuard(saved)
    }

    /// Hermetic hook env: HOME/metrics/config all inside `root`, no project/plugin overrides.
    fn hermetic(root: &Path) -> Self {
        let home = root.join("home").to_string_lossy().into_owned();
        let metrics = root.join("metrics").to_string_lossy().into_owned();
        EnvGuard::set(&[
            ("HOME", Some(&home)),
            ("EK_FILE_METRICS_DIR", Some(&metrics)),
            ("EK_CONFIG_GLOBAL", Some("")),
            ("EK_CONFIG_LOCAL", None),
            ("CLAUDE_PROJECT_DIR", None),
            ("CLAUDE_PLUGIN_ROOT", None),
            ("PLUGIN_ROOT", None),
        ])
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (k, v) in &self.0 {
            match v {
                Some(val) => std::env::set_var(k, val),
                None => std::env::remove_var(k),
            }
        }
    }
}

fn agy_event(cwd: &Path, session: &str) -> NormalizedEvent {
    NormalizedEvent {
        runtime: Runtime::Antigravity,
        hook_event: String::new(),
        session_id: session.into(),
        transcript_path: String::new(),
        cwd: cwd.to_path_buf(),
        plugin_root: cwd.to_path_buf(),
        artifact_dir: String::new(),
        invocation_num: None,
        tool_name: String::new(),
        tool_input: json!({}),
        raw_args: json!({}),
    }
}

/// Session id unique to this process + test so pending files in the shared temp dir never collide.
fn sid(tag: &str) -> String {
    format!("mt-{}-{tag}", std::process::id())
}

fn read_json(p: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(p).expect("read json")).expect("parse json")
}

#[test]
fn sanitize_id_collapses_and_caps() {
    assert_eq!(sanitize_id("", "anon"), "anon");
    assert_eq!(sanitize_id("a b//c.d-e_f", "x"), "a_b_c.d-e_f");
    assert_eq!(sanitize_id("@@@", "x"), "_");
    assert_eq!(sanitize_id(&"z".repeat(100), "x").len(), 48);
}

#[test]
fn pending_path_uses_sanitized_ids() {
    let p = pending_path("s/1", "");
    assert_eq!(p.file_name().unwrap().to_string_lossy(), "ek-ftap-s_1-call.json");
    assert_eq!(pending_path("", "c").file_name().unwrap().to_string_lossy(), "ek-ftap-anon-c.json");
}

#[test]
fn state_file_honours_metrics_dir_env() {
    let _g = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("state");
    let _e = EnvGuard::set(&[("EK_FILE_METRICS_DIR", Some(&tmp.abs("m")))]);
    assert_eq!(state_file("f.json"), tmp.path().join("m/f.json"));
    std::env::set_var("EK_FILE_METRICS_DIR", "");
    assert_eq!(state_file("f.json"), std::env::temp_dir().join("f.json"));
}

#[test]
fn server_fault_classification() {
    assert!(!is_server_fault(None));
    assert!(!is_server_fault(Some(&Value::Null)));
    assert!(!is_server_fault(Some(&json!(""))));
    assert!(!is_server_fault(Some(&json!("Invalid arguments: missing path"))));
    assert!(!is_server_fault(Some(&json!("ENOENT: no such file"))));
    assert!(is_server_fault(Some(&json!("connection reset"))));
    assert!(is_server_fault(Some(&json!({"code": 500}))));
    assert!(!is_server_fault(Some(&json!({"msg": "Blocked sensitive path"}))));
}

#[test]
fn error_lease_written_then_cleared_by_healthy_call() {
    let _g = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("lease");
    let _e = EnvGuard::set(&[("EK_FILE_METRICS_DIR", Some(&tmp.abs("m")))]);
    write_error_lease("read_text_file");
    let lease = tmp.path().join("m/ek-mcp-fs-error-lease.json");
    let v = read_json(&lease);
    assert_eq!(v["tool"], "read_text_file");
    assert!(v["ts"].as_f64().unwrap() > 0.0);
    record_healthy_mcp_call("s");
    assert!(!lease.exists());
}

#[test]
fn healthy_calls_rearm_native_quota_after_three() {
    let _g = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("quota");
    let _e = EnvGuard::set(&[("EK_FILE_METRICS_DIR", Some(&tmp.abs("")))]);
    let q = tmp.path().join("ek-mcp-fs-native-quota.json");
    let now = audit::now_sec_ms();
    fs::write(&q, json!({"s1": {"tokens": 0, "mcp_ok": 1, "ts": now}, "stale": {"tokens": 0, "ts": now - 9000.0}, "other": {"tokens": 5, "ts": now}}).to_string()).unwrap();
    record_healthy_mcp_call("s1");
    let v = read_json(&q);
    assert_eq!(v["s1"]["mcp_ok"], 2);
    assert_eq!(v["s1"]["tokens"], 0);
    assert!(v.get("stale").is_none(), "entries older than 2h are pruned");
    assert_eq!(v["other"]["tokens"], 5);
    record_healthy_mcp_call("s1");
    let v = read_json(&q);
    assert_eq!((v["s1"]["mcp_ok"].as_i64(), v["s1"]["tokens"].as_i64()), (Some(0), Some(1)));
}

#[test]
fn healthy_call_quota_edge_cases_leave_file_alone() {
    let _g = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("quota-edge");
    let _e = EnvGuard::set(&[("EK_FILE_METRICS_DIR", Some(&tmp.abs("")))]);
    let q = tmp.path().join("ek-mcp-fs-native-quota.json");
    record_healthy_mcp_call("s"); // no quota file: no-op
    assert!(!q.exists());
    for body in ["not json", "[1,2]"] {
        fs::write(&q, body).unwrap();
        record_healthy_mcp_call("s");
        assert_eq!(fs::read_to_string(&q).unwrap(), body);
    }
    let now = audit::now_sec_ms();
    let body = json!({"other": {"tokens": 0, "ts": now}}).to_string();
    fs::write(&q, &body).unwrap();
    record_healthy_mcp_call(""); // key "anon" missing: untouched
    assert_eq!(fs::read_to_string(&q).unwrap(), body);
    fs::write(&q, json!({"anon": {"tokens": 3, "ts": now}}).to_string()).unwrap();
    record_healthy_mcp_call("");
    assert_eq!(read_json(&q)["anon"]["mcp_ok"], 1);
}

#[test]
fn pre_tap_writes_pending_meta_with_call_ids() {
    let tmp = TempDir::new("pre");
    let s = sid("pre");
    let ev = agy_event(tmp.path(), &s);
    record_pre_tap_for(&json!({"toolCall": {"id": "c-1", "name": "run_command", "args": {"CommandLine": "ek read x"}}}), &ev);
    let p = pending_path(&s, "c-1");
    let v = read_json(&p);
    fs::remove_file(&p).unwrap();
    assert_eq!(v["channel"], "agy-cmd");
    assert_eq!(v["cmd"], "ek read x");
    assert!(v["t0_ns"].as_str().unwrap().parse::<u128>().is_ok());

    record_pre_tap_for(&json!({"stepIdx": 7, "toolCall": {"name": "read_file"}}), &ev);
    let p = pending_path(&s, "7");
    let v = read_json(&p);
    fs::remove_file(&p).unwrap();
    assert_eq!((v["channel"].as_str(), v["tool"].as_str(), v["files_count"].as_u64()), (Some("agy-native"), Some("read_file"), Some(1)));
    assert!(v.get("cmd").is_none());

    record_pre_tap_for(&json!({"stepIdx": "s9"}), &ev);
    let p = pending_path(&s, "s9");
    assert_eq!(read_json(&p)["channel"], "other");
    fs::remove_file(&p).unwrap();

    record_pre_tap_for(&json!({}), &ev);
    let p = pending_path(&s, "0");
    assert!(p.exists());
    fs::remove_file(&p).unwrap();
}

#[test]
fn post_tap_disabled_or_missing_pending_is_noop() {
    let _g = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("post-noop");
    let _e = EnvGuard::set(&[("EK_FILE_METRICS_DIR", Some(&tmp.abs("m")))]);
    let s = sid("post-noop");
    let ev = agy_event(tmp.path(), &s);
    let payload = json!({"toolCall": {"id": "n1", "name": "read_file"}});
    record_pre_tap_for(&payload, &ev);
    let p = pending_path(&s, "n1");
    record_post_tap_for(&payload, &ev, &json!({"hooks": {"ek-file-metrics-tap": false}}));
    assert!(p.exists(), "disabled tap leaves pending file");
    fs::write(&p, "garbage").unwrap();
    record_post_tap_for(&payload, &ev, &json!({}));
    assert!(!p.exists(), "corrupt pending file is consumed");
    record_post_tap_for(&payload, &ev, &json!({})); // nothing pending
    assert!(!tmp.path().join("m").exists(), "no metrics written");
}

#[test]
fn post_tap_native_and_hub_fs_rows_and_leases() {
    let _g = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("post-rows");
    let _e = EnvGuard::set(&[("EK_FILE_METRICS_DIR", Some(&tmp.abs("m")))]);
    let s = sid("post-rows");
    let ev = agy_event(tmp.path(), &s);
    let cfg = json!({});
    let native = json!({"toolCall": {"id": "a", "name": "write_file"}});
    record_pre_tap_for(&native, &ev);
    record_post_tap_for(&native, &ev, &cfg);

    let hub = |id: &str| json!({"toolCall": {"id": id, "name": "call_mcp_tool", "args": {"ServerName": "ek", "ToolName": "read", "Arguments": {"files": ["a", "b"]}}}});
    let lease = tmp.path().join("m/ek-mcp-fs-error-lease.json");
    let mut fault = hub("b");
    record_pre_tap_for(&fault, &ev);
    fault["error"] = json!("upstream crashed");
    record_post_tap_for(&fault, &ev, &cfg);
    assert_eq!(read_json(&lease)["tool"], "read_multiple_files");

    let mut caller = hub("c");
    record_pre_tap_for(&caller, &ev);
    fs::remove_file(&lease).unwrap();
    caller["error"] = json!("invalid arguments");
    record_post_tap_for(&caller, &ev, &cfg);
    assert!(!lease.exists(), "caller errors do not open a lease");

    write_error_lease("x");
    let ok = hub("d");
    record_pre_tap_for(&ok, &ev);
    record_post_tap_for(&json!({"toolCall": {"id": "d"}, "error": false}), &ev, &cfg);
    assert!(!lease.exists(), "healthy hub call clears lease");

    let rows: Vec<Value> = fs::read_to_string(tmp.path().join("m/agy-wallclock.jsonl")).unwrap()
        .lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0]["channel"], "agy-native");
    assert_eq!(rows[0]["tool"], "write_file");
    assert_eq!(rows[0]["is_error"], false);
    assert_eq!(rows[1]["files_count"], 2);
    assert_eq!(rows[1]["is_error"], true);
    assert_eq!(rows[3]["is_error"], false);
}

#[test]
fn post_tap_command_records_event_and_ek_success_clears_lease() {
    let _g = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("post-cmd");
    let _e = EnvGuard::set(&[("EK_FILE_METRICS_DIR", Some(&tmp.abs("m")))]);
    let s = sid("post-cmd");
    let ev = agy_event(tmp.path(), &s);
    write_error_lease("x");
    let lease = tmp.path().join("m/ek-mcp-fs-error-lease.json");
    let cmd = json!({"toolCall": {"id": "k", "name": "run_command", "args": {"CommandLine": "  ek read a.txt"}}});
    record_pre_tap_for(&cmd, &ev);
    // numeric t0_ns branch
    let p = pending_path(&s, "k");
    let mut meta = read_json(&p);
    meta["t0_ns"] = json!(1u64);
    fs::write(&p, meta.to_string()).unwrap();
    record_post_tap_for(&cmd, &ev, &json!({}));
    assert!(!lease.exists());
    let events = fs::read_to_string(tmp.path().join("m/command-events.jsonl")).unwrap();
    assert!(events.contains("\"runtime\":\"antigravity\""), "{events}");

    write_error_lease("x");
    let failed = json!({"toolCall": {"id": "k2", "name": "run_command", "args": {"CommandLine": "ls"}}});
    record_pre_tap_for(&failed, &ev);
    record_post_tap_for(&failed, &ev, &json!({}));
    assert!(lease.exists(), "non-ek command keeps lease");
    assert_eq!(fs::read_to_string(tmp.path().join("m/command-events.jsonl")).unwrap().lines().count(), 2);
}

#[test]
fn run_metrics_tap_pre_then_post_round_trip() {
    let _g = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("run");
    let _e = EnvGuard::hermetic(tmp.path());
    let s = sid("run");
    let t0 = Instant::now();
    assert_eq!(run_metrics_tap(&json!({"session_id": "c", "tool_name": "Read"}), false, t0), 0, "claude runtime is ignored");
    let base = json!({"conversationId": s, "workspacePaths": [tmp.abs("")], "toolCall": {"id": "r1", "name": "read_file", "args": {"Path": "a.txt"}}});
    let mut pre = base.clone();
    pre["hookEventName"] = json!("PreToolUse");
    assert_eq!(run_metrics_tap(&pre, true, t0), 0);
    assert!(pending_path(&s, "r1").exists());
    assert_eq!(run_metrics_tap(&base, true, t0), 0, "post_flag selects PostToolUse");
    assert!(!pending_path(&s, "r1").exists());
    let rows = fs::read_to_string(tmp.path().join("metrics/agy-wallclock.jsonl")).unwrap();
    assert_eq!(rows.lines().count(), 1);

    let mut b2 = base.clone();
    b2["toolCall"]["id"] = json!("r2");
    assert_eq!(run_metrics_tap(&b2, false, t0), 0, "no flag defaults to PreToolUse");
    assert!(pending_path(&s, "r2").exists());
    tmp.write(".ek.json", r#"{"hooks": {"ek-file-metrics-tap": false}}"#);
    b2["toolCall"]["id"] = json!("r3");
    assert_eq!(run_metrics_tap(&b2, false, t0), 0);
    assert!(!pending_path(&s, "r3").exists(), "disabled tap records nothing");
    let _ = fs::remove_file(pending_path(&s, "r2"));
}

#[test]
fn run_combined_pre_mcp_privacy_and_tap() {
    let _g = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("combined");
    let _e = EnvGuard::hermetic(tmp.path());
    let s = sid("combined");
    let t0 = Instant::now();
    let claude = json!({"session_id": "c", "tool_name": "mcp__fs__read", "cwd": tmp.abs(""), "tool_input": {"path": "README.md"}});
    assert_eq!(run_combined_pre_mcp(&claude, t0), 0);

    let call = |id: &str, path: &str| json!({"conversationId": s, "workspacePaths": [tmp.abs("")], "hookEventName": "PreToolUse",
        "toolCall": {"id": id, "name": "call_mcp_tool", "args": {"ServerName": "filesystem", "ToolName": "read_text_file", "Arguments": {"path": path}}}});
    assert_eq!(run_combined_pre_mcp(&call("m1", "src/main.rs"), t0), 0);
    assert_eq!(run_combined_pre_mcp(&call("m2", ".env"), t0), 0);
    assert!(pending_path(&s, "m1").exists() && pending_path(&s, "m2").exists());
    let log = fs::read_to_string(tmp.path().join("metrics/hook-events.jsonl")).unwrap();
    assert!(log.contains("\"decision\":\"ask\""), "{log}");
    assert!(log.contains("Sensitive MCP file access requires user approval"));
    tmp.write(".ek.json", r#"{"hooks": {"ek-file-metrics-tap": false}}"#);
    assert_eq!(run_combined_pre_mcp(&call("m3", "src/lib.rs"), t0), 0);
    assert!(!pending_path(&s, "m3").exists());
    for id in ["m1", "m2"] { let _ = fs::remove_file(pending_path(&s, id)); }
}
