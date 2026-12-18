use super::*;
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

fn lock() -> std::sync::MutexGuard<'static, ()> {
    crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

const BASE_CFG: &str = r#"{"hooks": {"ek-file-metrics-tap": false, "post-edit-simplify-reminder": false, "dev-rules-reminder": false}}"#;

/// Isolated project + env; all hook state lands under tmp.
struct Fx {
    tmp: TempDir,
    root: PathBuf,
    sid: String,
    _g: EnvGuard,
}

impl Fx {
    fn new(tag: &str) -> Self {
        let tmp = TempDir::new(tag);
        let root = tmp.path().join("proj");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/a.rs"), "fn a() {}\n").unwrap();
        let mut g = EnvGuard::default();
        g.set("HOME", tmp.path());
        g.set("EK_FILE_METRICS_DIR", tmp.path().join("metrics"));
        // A /nonexistent global config also disables the git ls-remote update check.
        g.set("EK_CONFIG_GLOBAL", "/nonexistent-ek-test/cfg.json");
        g.set("EK_CONFIG_LOCAL", tmp.path().join("ek.json"));
        g.set("CLAUDE_PROJECT_DIR", &root);
        g.set("CLAUDE_PLUGIN_ROOT", &root);
        g.set("EK_DIFF_QUEUE_DIR", tmp.path().join("udiff"));
        g.set("EK_FS_ROOTS", &root);
        g.unset("EK_NO_USER_DIFF");
        g.unset("MCP_TOOL_HUB_CONFIG");
        fs::write(tmp.path().join("ek.json"), BASE_CFG).unwrap();
        let sid = format!("ekt-{tag}-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::SeqCst));
        Fx { tmp, root, sid, _g: g }
    }

    fn cfg(&self, json: &str) { fs::write(self.tmp.path().join("ek.json"), json).unwrap(); }

    fn rows(&self) -> Vec<String> {
        fs::read_to_string(self.tmp.path().join("metrics/hook-events.jsonl")).unwrap_or_default().lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .map(|r| format!("{}:{}", r["hook"].as_str().unwrap(), r["decision"].as_str().unwrap()))
            .collect()
    }

    fn take_rows(&self) -> Vec<String> {
        let r = self.rows();
        let _ = fs::remove_file(self.tmp.path().join("metrics/hook-events.jsonl"));
        r
    }

    fn art(&self) -> String { self.tmp.path().join("art").to_string_lossy().into_owned() }

    fn agy(&self, name: &str, args: Value) -> Value {
        json!({"conversationId": self.sid, "artifactDirectoryPath": self.art(), "toolCall": {"name": name, "args": args}})
    }

    fn claude(&self, tool: &str, input: Value) -> Value {
        json!({"session_id": self.sid, "tool_name": tool, "tool_input": input})
    }

    fn queue_diff(&self, key: &str) {
        let dir = self.tmp.path().join("udiff");
        fs::create_dir_all(&dir).unwrap();
        let row = json!({"ts": 0, "verb": "Edit", "path": "src/a.rs", "summary": "1 line", "body": "-a\n+b"});
        fs::write(dir.join(format!("ek-udiff-{key}.jsonl")), format!("{row}\n")).unwrap();
    }

    fn notices(&self) -> Vec<String> {
        let p = Path::new(&self.art()).join(format!("scratch/.ek_notices_{}.json", self.sid));
        fs::read_to_string(p).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = fs::remove_file(env::temp_dir().join(format!("session-{}.json", self.sid)));
    }
}

fn t0() -> Instant { Instant::now() }

#[test]
fn claude_mcp_file_tool_names() {
    for t in ["call_tool", "mcp__filesystem__read", "mcp__ek__read", "mcp__mcp-tool-hub__call",
              "mcp__plugin_engineerkit_ek__read", "mcp__plugin_engineerkit_mcp-tool-hub__x"] {
        assert!(is_claude_mcp_file_tool(t), "{t}");
    }
    assert!(!is_claude_mcp_file_tool("Read"));
    assert!(!is_claude_mcp_file_tool("mcp__github__issue"));
}

#[test]
fn session_start_both_runtimes() {
    let _l = lock();
    let fx = Fx::new("lc-start");
    assert_eq!(run_session_start(&fx.claude("", json!({})), t0()), 0);
    assert!(fx.rows().is_empty(), "claude path is the silent update check");

    assert_eq!(run_session_start(&fx.agy("", json!({})), t0()), 0);
    assert_eq!(fx.take_rows(), ["session-start:inject"]);
    assert!(crate::fs_bypass::session_is_pilot_ready(&fx.sid));

    fx.cfg(r#"{"hooks": {"ek-mcp-fs-router": false}}"#);
    assert_eq!(run_session_start(&fx.agy("", json!({})), t0()), 0);
    assert_eq!(fx.rows(), ["session-start:noop"]);
}

#[test]
fn user_prompt_delegates_to_dev_rules() {
    let _l = lock();
    let fx = Fx::new("lc-prompt");
    assert_eq!(run_user_prompt(&fx.claude("", json!({})), t0()), 0);
    assert_eq!(fx.rows(), ["dev_rules_reminder.py:noop"]);
}

#[test]
fn pre_tool_antigravity_mcp_and_other_tools() {
    let _l = lock();
    let fx = Fx::new("lc-agy-mcp");
    let bad = fx.agy("call_mcp_tool", json!({"Arguments": {"file": "x/.env"}}));
    assert_eq!(run_pre_tool(&bad, t0()), 0);
    let ok = fx.agy("mcp_ek_read", json!({"file": "x/a.rs"}));
    assert_eq!(run_pre_tool(&ok, t0()), 0);
    assert_eq!(run_pre_tool(&fx.agy("browser_open", json!({})), t0()), 0);
    assert_eq!(fx.rows(), ["mcp_file_privacy_guard.py:ask"], "allows are passive (unlogged)");

    // With metrics tap enabled the pre-tap pending file is written.
    fx.cfg("{}");
    let tapped = json!({"conversationId": fx.sid, "toolCall": {"id": "c9", "name": "mcp_ek_read", "args": {}}});
    assert_eq!(run_pre_tool(&tapped, t0()), 0);
    let pending = env::temp_dir().join(format!("ek-ftap-{}-c9.json", fx.sid));
    assert!(pending.exists());
    let _ = fs::remove_file(pending);
}

#[test]
fn pre_tool_antigravity_native_guards() {
    let _l = lock();
    let fx = Fx::new("lc-agy-native");
    assert_eq!(run_pre_tool(&fx.agy("read_file", json!({"Path": "config/.env"})), t0()), 0);
    assert_eq!(fx.take_rows(), ["privacy_block.py:ask"]);

    // Not pilot-ready: router allows.
    assert_eq!(run_pre_tool(&fx.agy("read_file", json!({"Path": "src/a.rs"})), t0()), 0);
    assert_eq!(fx.take_rows(), ["pre-tool:allow"]);

    // Pilot-ready: native read under the root is redirected to ek.
    crate::fs_bypass::mark_session_pilot_ready(&fx.sid);
    assert_eq!(run_pre_tool(&fx.agy("read_file", json!({"Path": "src/a.rs"})), t0()), 0);
    assert_eq!(fx.take_rows(), ["ek-mcp-fs-router.py:deny"]);

    // Native prefix escape overwrites the path.
    assert_eq!(run_pre_tool(&fx.agy("read_file", json!({"Path": "/__native__ src/a.rs"})), t0()), 0);
    assert_eq!(fx.take_rows(), ["pre-tool:allow"]);
}

#[test]
fn pre_tool_antigravity_write_guards_and_notices() {
    let _l = lock();
    let fx = Fx::new("lc-agy-write");
    fs::create_dir_all(fx.root.join("prototype")).unwrap();
    fs::write(fx.root.join("prototype/tokens.json"), "{}").unwrap();
    let leak = fx.agy("write_file", json!({"Path": "src/view.tsx", "Content": "<div data-screen=\"s1\">x</div>\n"}));
    assert_eq!(run_pre_tool(&leak, t0()), 0);
    let rows = fx.take_rows();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].ends_with(":deny"), "{rows:?}");

    // Corrupted text yields an integrity notice that is queued for the next turn.
    let moji = "caf\u{00C3}\u{00A9} \u{00E2}\u{20AC}\u{201C} ok\n".repeat(3);
    let w = fx.agy("write_file", json!({"Path": "src/notes.rs", "Content": moji}));
    assert_eq!(run_pre_tool(&w, t0()), 0);
    let rows = fx.take_rows();
    assert_eq!(rows, ["pre-tool:allow"]);
    let notes = fx.notices();
    assert!(notes.iter().any(|n| n.contains("write integrity guard")), "{notes:?}");

    // Native-prefix overwrite: Path is outside the project for the integrity guard, but the
    // descriptive-name guidance is still queued.
    let _ = fs::remove_dir_all(fx.art());
    crate::fs_bypass::mark_session_pilot_ready(&fx.sid);
    let w2 = fx.agy("write_file", json!({"Path": "/__native__ src/notes2.rs", "Content": moji}));
    assert_eq!(run_pre_tool(&w2, t0()), 0);
    assert_eq!(fx.take_rows(), ["pre-tool:allow"]);
    let notes = fx.notices();
    assert!(notes.iter().any(|n| n.to_lowercase().contains("naming")), "{notes:?}");
    assert!(!notes.iter().any(|n| n.contains("write integrity guard")));
}

#[test]
fn pre_tool_claude_paths() {
    let _l = lock();
    let fx = Fx::new("lc-claude");
    // Empty payload: blocked by scout-block, or passed when it is disabled.
    let mut g = EnvGuard::default();
    g.unset("PLUGIN_ROOT");
    assert_eq!(run_pre_tool(&Value::Null, t0()), 2);
    assert_eq!(fx.take_rows(), ["scout_block.py:deny"]);
    fx.cfg(r#"{"hooks": {"scout-block": false, "ek-file-metrics-tap": false}}"#);
    assert_eq!(run_pre_tool(&Value::Null, t0()), 0);
    assert!(fx.take_rows().is_empty());
    fx.cfg(BASE_CFG);

    assert_eq!(run_pre_tool(&fx.claude("ExitPlanMode", json!({"plan": ""})), t0()), 0);
    assert_eq!(fx.take_rows(), ["ek_factory_router.py:allow"]);

    assert_eq!(run_pre_tool(&fx.claude("mcp__ek__read", json!({"file": "a/.env"})), t0()), 2);
    assert_eq!(fx.take_rows(), ["mcp_file_privacy_guard.py:deny"]);

    assert_eq!(run_pre_tool(&fx.claude("Read", json!({"file_path": "/p/.env"})), t0()), 2);
    assert_eq!(fx.take_rows(), ["privacy_block.py:deny"]);

    assert_eq!(run_pre_tool(&fx.claude("Read", json!({"file_path": "src/a.rs"})), t0()), 0);
    assert_eq!(fx.take_rows(), ["pre-tool:allow"]);

    // Non-object tool_input skips the scout/privacy guards.
    assert_eq!(run_pre_tool(&fx.claude("Read", json!("/p/.env")), t0()), 0);
    assert_eq!(fx.take_rows(), ["pre-tool:allow"]);

    let w = fx.claude("Write", json!({"file_path": fx.root.join("src/b.rs").to_string_lossy(), "content": "fn b() {}\n"}));
    assert_eq!(run_pre_tool(&w, t0()), 0);
    assert_eq!(fx.take_rows(), ["pre-tool:allow"]);

    fs::create_dir_all(fx.root.join("prototype")).unwrap();
    fs::write(fx.root.join("prototype/tokens.json"), "{}").unwrap();
    let leak = fx.claude("Write", json!({"file_path": fx.root.join("src/v.tsx").to_string_lossy(), "content": "<i data-screen=\"a\"/>\n"}));
    assert_eq!(run_pre_tool(&leak, t0()), 2);
    assert!(fx.take_rows()[0].ends_with(":deny"));
}

#[test]
fn pre_tool_claude_scout_block() {
    let _l = lock();
    let fx = Fx::new("lc-scout");
    let code = run_pre_tool(&fx.claude("Read", json!({"file_path": "node_modules/x/index.js"})), t0());
    assert_eq!(code, 2);
    assert_eq!(fx.rows(), ["scout_block.py:deny"]);
}

#[test]
fn post_tool_paths() {
    let _l = lock();
    let fx = Fx::new("lc-post");
    assert_eq!(run_post_tool(&fx.agy("write_file", json!({"Path": "src/a.rs"})), t0()), 0);
    assert!(fx.take_rows().is_empty(), "antigravity post-tool is passive");

    assert_eq!(run_post_tool(&fx.claude("Read", json!({})), t0()), 0);
    assert!(fx.take_rows().is_empty());

    assert_eq!(run_post_tool(&fx.claude("Edit", json!({"file_path": "src/a.rs"})), t0()), 0);
    assert_eq!(fx.take_rows(), ["post_edit_simplify_reminder.py:allow"]);

    fx.queue_diff(&fx.sid);
    assert_eq!(run_post_tool(&fx.claude("Bash", json!({"command": "ls"})), t0()), 0);
    assert_eq!(fx.take_rows(), ["post-tool:allow"]);
    assert!(!fx.tmp.path().join(format!("udiff/ek-udiff-{}.jsonl", fx.sid)).exists(), "queue drained");
}

#[test]
fn post_invocation_paths() {
    let _l = lock();
    let fx = Fx::new("lc-postinv");
    assert_eq!(run_post_invocation(&fx.claude("Read", json!({})), t0()), 0);
    assert!(fx.take_rows().is_empty());
    assert_eq!(run_post_invocation(&fx.agy("", json!({})), t0()), 0);
    assert_eq!(fx.take_rows(), ["post-invocation:noop"]);
    fx.queue_diff(&fx.sid);
    assert_eq!(run_post_invocation(&fx.agy("", json!({})), t0()), 0);
    assert_eq!(fx.take_rows(), ["post-invocation:inject"]);
}
