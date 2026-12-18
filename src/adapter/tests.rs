use super::*;
use std::ffi::{OsStr, OsString};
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

fn event(runtime: Runtime, session: &str, artifact_dir: &str) -> NormalizedEvent {
    NormalizedEvent {
        runtime,
        hook_event: String::new(),
        session_id: session.into(),
        transcript_path: String::new(),
        cwd: PathBuf::from("/"),
        plugin_root: PathBuf::from("/"),
        artifact_dir: artifact_dir.into(),
        invocation_num: None,
        tool_name: "Write".into(),
        tool_input: json!({}),
        raw_args: json!({}),
    }
}

fn hook_rows(dir: &Path) -> Vec<Value> {
    fs::read_to_string(dir.join("hook-events.jsonl")).unwrap_or_default().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

#[test]
fn runtime_as_str() {
    assert_eq!(Runtime::Claude.as_str(), "claude");
    assert_eq!(Runtime::Antigravity.as_str(), "antigravity");
}

#[test]
fn detect_runtime_from_payload_keys() {
    for k in ["hookEventName", "conversationId", "toolCall", "workspacePaths"] {
        let mut m = serde_json::Map::new();
        m.insert(k.to_string(), json!(1));
        assert!(detect_runtime(&Value::Object(m)) == Runtime::Antigravity, "{k}");
    }
    assert!(detect_runtime(&json!({"session_id": "s"})) == Runtime::Claude);
    assert!(detect_runtime(&json!({"tool_name": "Read"})) == Runtime::Claude);
}

#[test]
fn detect_runtime_env_fallback() {
    let _l = lock();
    let mut g = EnvGuard::default();
    g.set("PLUGIN_ROOT", "/p");
    g.unset("CLAUDE_PLUGIN_ROOT");
    assert!(detect_runtime(&json!({})) == Runtime::Antigravity);
    assert!(detect_runtime(&Value::Null) == Runtime::Antigravity);
    g.set("CLAUDE_PLUGIN_ROOT", "/c");
    assert!(detect_runtime(&json!({})) == Runtime::Claude);
    g.unset("PLUGIN_ROOT");
    assert!(detect_runtime(&json!({"other": 1})) == Runtime::Claude);
}

#[test]
fn norm_agy_path_joins_relative() {
    let cwd = Path::new("/work");
    assert_eq!(norm_agy_path(Some(&json!("a/b.rs")), cwd), "/work/a/b.rs");
    assert_eq!(norm_agy_path(Some(&json!("/abs/c.rs")), cwd), "/abs/c.rs");
    assert_eq!(norm_agy_path(Some(&json!(5)), cwd), "");
    assert_eq!(norm_agy_path(None, cwd), "");
}

#[test]
fn resolve_antigravity_tool_maps_native_tools() {
    let cwd = Path::new("/w");
    let (n, ti, raw) = resolve_antigravity_tool(Some(&json!({"name": "write_file", "args": {"Path": "f.txt", "Content": "hi"}})), cwd);
    assert_eq!(n, "Write");
    assert_eq!(ti, json!({"file_path": "/w/f.txt", "content": "hi"}));
    assert_eq!(raw, json!({"Path": "f.txt", "Content": "hi"}));

    let (n, ti, _) = resolve_antigravity_tool(Some(&json!({"name": "edit_file", "args": {"Path": "/a.rs", "Target": "x", "Replacement": "y"}})), cwd);
    assert_eq!(n, "Edit");
    assert_eq!(ti, json!({"file_path": "/a.rs", "old_string": "x", "new_string": "y"}));

    let tc = json!({"name": "edit_file", "args": {"Path": "a.rs", "Edits": [{"Target": "1", "Replacement": "2"}, "bad", {"Target": "3"}]}});
    let (n, ti, _) = resolve_antigravity_tool(Some(&tc), cwd);
    assert_eq!(n, "MultiEdit");
    assert_eq!(ti, json!({"file_path": "/w/a.rs", "edits": [{"old_string": "1", "new_string": "2"}, {"old_string": "3", "new_string": ""}]}));

    let (n, ti, _) = resolve_antigravity_tool(Some(&json!({"name": "read_file", "args": {"Path": "r.md"}})), cwd);
    assert_eq!((n.as_str(), ti), ("Read", json!({"file_path": "/w/r.md"})));

    let (n, ti, _) = resolve_antigravity_tool(Some(&json!({"name": "run_command", "args": {"CommandLine": "ls"}})), cwd);
    assert_eq!((n.as_str(), ti), ("Bash", json!({"command": "ls"})));

    let (n, ti, raw) = resolve_antigravity_tool(Some(&json!({"name": "call_mcp_tool", "args": {"X": 1}})), cwd);
    assert_eq!((n.as_str(), &ti, &raw), ("call_mcp_tool", &json!({"X": 1}), &json!({"X": 1})));

    let (n, ti, _) = resolve_antigravity_tool(Some(&json!({})), cwd);
    assert_eq!((n.as_str(), ti), ("", json!({})));
    let (n, ti, raw) = resolve_antigravity_tool(Some(&json!("nope")), cwd);
    assert_eq!((n.as_str(), ti, raw), ("", json!({}), json!({})));
    assert_eq!(resolve_antigravity_tool(None, cwd).0, "");
}

#[test]
fn infer_exe_plugin_root_is_none_outside_scripts_dir() {
    // The test binary lives in deps/, not scripts/.
    assert!(infer_exe_plugin_root().is_none());
}

#[test]
fn normalize_event_claude_payload() {
    let _l = lock();
    let mut g = EnvGuard::default();
    g.unset("CLAUDE_PROJECT_DIR");
    g.set("CLAUDE_PLUGIN_ROOT", "/plug");
    let p = json!({"session_id": "s1", "tool_name": "Read", "tool_input": {"file_path": "/x"}, "cwd": "/proj", "transcript_path": "/t.jsonl"});
    let ev = normalize_event(&p);
    assert!(ev.runtime == Runtime::Claude);
    assert_eq!(ev.session_id, "s1");
    assert_eq!(ev.tool_name, "Read");
    assert_eq!(ev.tool_input, json!({"file_path": "/x"}));
    assert_eq!(ev.raw_args, ev.tool_input);
    assert_eq!(ev.cwd, PathBuf::from("/proj"));
    assert_eq!(ev.plugin_root, PathBuf::from("/plug"));
    assert_eq!(ev.transcript_path, "/t.jsonl");
    assert!(ev.hook_event.is_empty() && ev.artifact_dir.is_empty() && ev.invocation_num.is_none());

    let ev = normalize_event(&json!({"session_id": "s"}));
    assert_eq!(ev.tool_name, "");
    assert_eq!(ev.tool_input, json!({}));
    assert_eq!(ev.cwd, env::current_dir().unwrap());
}

#[test]
fn normalize_event_antigravity_payload_and_env_overrides() {
    let _l = lock();
    let mut g = EnvGuard::default();
    g.unset("CLAUDE_PROJECT_DIR");
    g.set("CLAUDE_PLUGIN_ROOT", "");
    g.set("PLUGIN_ROOT", "/agy-plug");
    let p = json!({
        "hookEventName": "PreToolUse", "conversationId": 42, "transcriptPath": "/tr",
        "workspacePaths": ["/ws1", "/ws2"], "artifactDirectoryPath": "/art", "invocationNum": 7,
        "toolCall": {"name": "read_file", "args": {"Path": "a.md"}}
    });
    let ev = normalize_event(&p);
    assert!(ev.runtime == Runtime::Antigravity);
    assert_eq!(ev.session_id, "42");
    assert_eq!(ev.transcript_path, "/tr");
    assert_eq!(ev.cwd, PathBuf::from("/ws1"));
    assert_eq!(ev.plugin_root, PathBuf::from("/agy-plug"));
    assert_eq!(ev.hook_event, "PreToolUse");
    assert_eq!(ev.artifact_dir, "/art");
    assert_eq!(ev.invocation_num, Some(7));
    assert_eq!(ev.tool_name, "Read");
    assert_eq!(ev.tool_input, json!({"file_path": "/ws1/a.md"}));

    g.set("CLAUDE_PROJECT_DIR", "/forced");
    g.unset("PLUGIN_ROOT");
    let ev = normalize_event(&p);
    assert_eq!(ev.cwd, PathBuf::from("/forced"));
    assert_eq!(ev.plugin_root, PathBuf::from("/forced"), "falls back to cwd");
}

#[test]
fn merge_json_deep_merges_objects() {
    let mut t = json!({"hooks": {"a": true, "b": true}, "scalar": {"x": 1}, "keep": 1});
    merge_json(&mut t, json!({"hooks": {"b": false, "c": true}, "scalar": {"y": 2}, "keep": {}, "new": {"z": 3}}));
    assert_eq!(t, json!({"hooks": {"a": true, "b": false, "c": true}, "scalar": {"x": 1, "y": 2}, "keep": {}, "new": {"z": 3}}));
    let mut t = json!({"k": 5});
    merge_json(&mut t, json!({"k": {"inner": 1}}));
    assert_eq!(t, json!({"k": {"inner": 1}}), "non-object replaced by object");
    let mut t = json!([1]);
    merge_json(&mut t, json!({"a": 1}));
    assert_eq!(t, json!([1]), "non-object target untouched");
    let mut t = json!({"a": 1});
    merge_json(&mut t, json!(3));
    assert_eq!(t, json!({"a": 1}));
}

#[test]
fn load_config_merges_global_and_local() {
    let _l = lock();
    let tmp = TempDir::new("adapter-cfg");
    let global = tmp.path().join("global.json");
    let local = tmp.path().join("local.json");
    fs::write(&global, r#"{"hooks": {"scout-block": false, "g": true}, "fileRoutingMode": "mcp"}"#).unwrap();
    fs::write(&local, r#"{"hooks": {"g": false}}"#).unwrap();
    let mut g = EnvGuard::default();
    g.set("EK_CONFIG_GLOBAL", &global);
    g.set("EK_CONFIG_LOCAL", &local);
    let cfg = load_config(tmp.path(), Runtime::Claude);
    assert_eq!(cfg["hooks"]["scout-block"], false);
    assert_eq!(cfg["hooks"]["g"], false);
    assert_eq!(cfg["hooks"]["privacy-block"], true);
    assert_eq!(cfg["fileRoutingMode"], "mcp");

    // Empty explicit global disables globals; invalid local JSON is ignored.
    g.set("EK_CONFIG_GLOBAL", "");
    fs::write(&local, "{not json").unwrap();
    let cfg = load_config(tmp.path(), Runtime::Claude);
    assert_eq!(cfg["hooks"]["scout-block"], true);
    assert!(cfg.get("fileRoutingMode").is_none());

    // Local defaults to <cwd>/.ek.json.
    g.unset("EK_CONFIG_LOCAL");
    fs::write(tmp.path().join(".ek.json"), r#"{"privacyBlock": false}"#).unwrap();
    assert_eq!(load_config(tmp.path(), Runtime::Claude)["privacyBlock"], false);
}

#[test]
fn load_config_home_globals_order_by_runtime() {
    let _l = lock();
    let tmp = TempDir::new("adapter-home");
    fs::create_dir_all(tmp.path().join(".claude")).unwrap();
    fs::create_dir_all(tmp.path().join(".gemini")).unwrap();
    fs::write(tmp.path().join(".claude/.ek.json"), r#"{"who": "claude"}"#).unwrap();
    fs::write(tmp.path().join(".gemini/.ek.json"), r#"{"who": "gemini"}"#).unwrap();
    let mut g = EnvGuard::default();
    g.unset("EK_CONFIG_GLOBAL");
    g.unset("EK_CONFIG_LOCAL");
    g.set("HOME", tmp.path());
    let cwd = tmp.path().join("nocfg");
    // Later file wins: Claude reads gemini then claude; Antigravity the reverse.
    assert_eq!(load_config(&cwd, Runtime::Claude)["who"], "claude");
    assert_eq!(load_config(&cwd, Runtime::Antigravity)["who"], "gemini");
}

#[test]
fn is_hook_enabled_defaults_true() {
    let cfg = json!({"hooks": {"off": false, "on": true, "weird": "no"}});
    assert!(!is_hook_enabled(&cfg, "off"));
    assert!(is_hook_enabled(&cfg, "on"));
    assert!(is_hook_enabled(&cfg, "weird"));
    assert!(is_hook_enabled(&cfg, "missing"));
    assert!(is_hook_enabled(&json!({}), "x"));
}

#[test]
fn emit_functions_return_codes_and_audit() {
    let _l = lock();
    let tmp = TempDir::new("adapter-emit");
    let mut g = EnvGuard::default();
    g.set("EK_FILE_METRICS_DIR", tmp.path());
    let t0 = Instant::now();
    let agy = event(Runtime::Antigravity, "s-emit", "");
    let cl = event(Runtime::Claude, "s-emit", "");

    assert_eq!(emit_allow(&agy, "h1", "PreToolUse", false, t0), 0);
    assert_eq!(emit_allow(&agy, "h2", "PostToolUse", true, t0), 0);
    assert_eq!(emit_allow(&cl, "h3", "PostToolUse", false, t0), 0);
    assert_eq!(emit_allow(&cl, "h4", "PreToolUse", false, t0), 0);
    assert_eq!(emit_block(&agy, "h5", "PreToolUse", " why ", "ask", t0), 0);
    assert_eq!(emit_block(&cl, "h6", "PreToolUse", "denied\n", "deny", t0), 2);
    assert_eq!(emit_block(&cl, "h7", "PreToolUse", "denied", "deny", t0), 2);
    assert_eq!(emit_inject(&agy, "h8", "SessionStart", "", t0), 0);
    assert_eq!(emit_inject(&cl, "h9", "SessionStart", "", t0), 0);
    assert_eq!(emit_inject(&agy, "h10", "SessionStart", "txt", t0), 0);
    assert_eq!(emit_inject(&cl, "h11", "SessionStart", "txt", t0), 0);

    let rows = hook_rows(tmp.path());
    let hooks: Vec<(&str, &str)> = rows.iter().map(|r| (r["hook"].as_str().unwrap(), r["decision"].as_str().unwrap())).collect();
    assert_eq!(hooks, vec![
        ("h1", "allow"), ("h3", "allow"), ("h4", "allow"), ("h5", "ask"), ("h6", "deny"), ("h7", "deny"),
        ("h8", "noop"), ("h9", "noop"), ("h10", "inject"), ("h11", "inject"),
    ]);
    assert_eq!(rows[3]["reason"], "why", "reason is trimmed by redaction");
}

#[test]
fn emit_allow_ctx_variants() {
    let _l = lock();
    let tmp = TempDir::new("adapter-ctx");
    let mut g = EnvGuard::default();
    g.set("EK_FILE_METRICS_DIR", tmp.path());
    let t0 = Instant::now();
    let art = tmp.path().join("art");
    let agy = event(Runtime::Antigravity, "s-ctx", &art.to_string_lossy());
    let cl = event(Runtime::Claude, "s-ctx", "");

    assert_eq!(emit_allow_ctx(&agy, "c0", "PreToolUse", None, t0), 0);
    assert_eq!(emit_allow_ctx(&agy, "c1", "PreToolUse", Some(""), t0), 0);
    assert_eq!(emit_allow_ctx(&agy, "c2", "PreToolUse", Some("notice one"), t0), 0);
    assert_eq!(emit_allow_ctx(&agy, "c3", "PostToolUse", Some("notice two"), t0), 0);
    assert_eq!(emit_allow_ctx(&cl, "c4", "PostToolUse", Some("ctx"), t0), 0);
    assert_eq!(emit_allow_ctx(&cl, "c5", "PreToolUse", Some("ctx"), t0), 0);

    let queued: Value = serde_json::from_str(&fs::read_to_string(art.join("scratch/.ek_notices_s-ctx.json")).unwrap()).unwrap();
    assert_eq!(queued, json!(["notice one", "notice two"]));
    let hooks: Vec<String> = hook_rows(tmp.path()).iter().map(|r| r["hook"].as_str().unwrap().to_string()).collect();
    assert_eq!(hooks, ["c0", "c1", "c2", "c3", "c4", "c5"]);
}
