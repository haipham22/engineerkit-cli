use super::*;
use crate::fs_bypass::mark_session_pilot_ready;
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Unique, self-cleaning temp dir for one test.
pub(super) struct TempDir(pub(super) PathBuf);
impl TempDir {
    pub(super) fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let p = env::temp_dir().join(format!("ek-test-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        TempDir(fs::canonicalize(&p).unwrap())
    }
    pub(super) fn path(&self) -> &Path { &self.0 }
}
impl Drop for TempDir {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

/// Sets env vars and restores previous values on drop. Hold TEST_ENV_LOCK while alive.
#[derive(Default)]
pub(super) struct EnvGuard(Vec<(&'static str, Option<OsString>)>);
impl EnvGuard {
    fn remember(&mut self, k: &'static str) {
        if !self.0.iter().any(|(n, _)| *n == k) { self.0.push((k, env::var_os(k))); }
    }
    pub(super) fn set(&mut self, k: &'static str, v: impl AsRef<OsStr>) { self.remember(k); env::set_var(k, v); }
    pub(super) fn unset(&mut self, k: &'static str) { self.remember(k); env::remove_var(k); }
}
impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (k, v) in self.0.drain(..).rev() {
            match v { Some(val) => env::set_var(k, val), None => env::remove_var(k) }
        }
    }
}

pub(super) fn lock() -> std::sync::MutexGuard<'static, ()> {
    crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Project root (with src/a.rs) plus isolated env: roots = [root], metrics/config in tmp.
pub(super) struct Fixture {
    pub(super) tmp: TempDir,
    pub(super) root: PathBuf,
    pub(super) sid: String,
    pub(super) g: EnvGuard,
}

impl Fixture {
    pub(super) fn new(tag: &str) -> Self {
        let tmp = TempDir::new(tag);
        let root = tmp.path().join("proj");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/a.rs"), "fn main() {}\n").unwrap();
        let mut g = EnvGuard::default();
        g.set("HOME", tmp.path());
        g.set("EK_FS_ROOTS", &root);
        g.set("EK_FILE_METRICS_DIR", tmp.path().join("metrics"));
        g.set("EK_CONFIG_GLOBAL", "");
        g.set("EK_CONFIG_LOCAL", tmp.path().join("ek.json"));
        g.set("CLAUDE_PROJECT_DIR", &root);
        g.unset("MCP_TOOL_HUB_CONFIG");
        let sid = format!("ekt-{tag}-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::SeqCst));
        Fixture { tmp, root, sid, g }
    }

    pub(super) fn ready(&self) -> &Self {
        mark_session_pilot_ready(&self.sid);
        self
    }

    pub(super) fn ev(&self, tool: &str, tool_input: Value, raw_args: Value) -> NormalizedEvent {
        NormalizedEvent {
            runtime: Runtime::Antigravity,
            hook_event: String::new(),
            session_id: self.sid.clone(),
            transcript_path: String::new(),
            cwd: self.root.clone(),
            plugin_root: self.root.clone(),
            artifact_dir: String::new(),
            invocation_num: None,
            tool_name: tool.into(),
            tool_input,
            raw_args,
        }
    }

    pub(super) fn jsonl(&self, name: &str) -> Vec<Value> {
        fs::read_to_string(self.tmp.path().join("metrics").join(name)).unwrap_or_default().lines()
            .map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    pub(super) fn a_rs(&self) -> String { self.root.join("src/a.rs").to_string_lossy().into_owned() }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_file(env::temp_dir().join(format!("session-{}.json", self.sid)));
    }
}

pub(super) fn cli_cfg() -> Value { json!({}) }
pub(super) fn mcp_cfg() -> Value { json!({"fileRoutingMode": "mcp"}) }

#[test]
fn cli_mode_flag() {
    assert!(is_cli_mode(&json!({})));
    assert!(is_cli_mode(&json!({"fileRoutingMode": "cli"})));
    assert!(!is_cli_mode(&mcp_cfg()));
}

#[test]
fn cheatsheet_cli_and_mcp_modes() {
    let tmp = TempDir::new("router-cheat");
    let root = tmp.path().to_path_buf();
    fs::create_dir_all(root.join("sub")).unwrap();
    let roots = vec![root.clone()];
    let cli = session_cheatsheet(&roots, &root.join("sub"), true);
    assert!(cli.starts_with("## Fast File CLI Routing"));
    assert!(cli.contains(&format!("under `{}`", root.display())));

    let mcp_sub = session_cheatsheet(&roots, &root.join("sub"), false);
    assert!(mcp_sub.starts_with("## Fast File MCP Routing"));
    assert!(mcp_sub.contains(r#"{"dir":"sub"}"#), "{mcp_sub}");
    assert!(mcp_sub.contains(r#""file":"sub/src/app.py""#));

    let mcp_root = session_cheatsheet(&roots, &root, false);
    assert!(mcp_root.contains(r#"{"dir":"."}"#));
    assert!(mcp_root.contains(r#""file":"src/app.py""#));
    let mcp_out = session_cheatsheet(&roots, Path::new("/ek-outside"), false);
    assert!(mcp_out.contains(r#"{"dir":"."}"#));
}

#[test]
fn exemptions() {
    let _l = lock();
    let fx = Fixture::new("router-exempt");
    let roots = vec![fx.root.clone()];
    let a = fx.a_rs();
    let read = fx.ev("Read", json!({}), json!({}));
    assert!(is_exempt(&read, "", &roots));
    assert!(is_exempt(&read, &a, &[]));
    assert!(!is_exempt(&read, &a, &roots));
    assert!(is_exempt(&fx.ev("Write", json!({}), json!({"ArtifactMetadata": {"k": 1}})), &a, &roots));
    assert!(!is_exempt(&fx.ev("Write", json!({}), json!({"ArtifactMetadata": false})), &a, &roots));
    assert!(!is_exempt(&fx.ev("Write", json!({}), json!({"ArtifactMetadata": null})), &a, &roots));
    assert!(is_exempt(&read, &fx.root.join(".gemini/x.md").to_string_lossy(), &roots));
    let mut art = fx.ev("Write", json!({}), json!({}));
    art.artifact_dir = fx.root.join("src").to_string_lossy().into_owned();
    assert!(is_exempt(&art, &a, &roots));
    assert!(is_exempt(&read, &fx.root.join("img.PNG").to_string_lossy(), &roots));
    assert!(!is_exempt(&fx.ev("Write", json!({}), json!({})), &fx.root.join("img.png").to_string_lossy(), &roots));
    assert!(!is_exempt(&read, &fx.root.join("b.tar.gz").to_string_lossy(), &roots), "archives are routed to ek read");
    assert!(is_exempt(&read, "/ek-outside/x.rs", &roots));
}

#[test]
fn effective_roots_fallbacks() {
    let _l = lock();
    let mut fx = Fixture::new("router-roots");
    let ev = fx.ev("Read", json!({}), json!({}));
    assert_eq!(effective_roots(&ev, true), vec![fx.root.clone()]);
    fx.g.unset("EK_FS_ROOTS");
    assert_eq!(effective_roots(&ev, true), vec![fx.root.clone()], "cli mode falls back to cwd");
    assert!(effective_roots(&ev, false).is_empty());
    let mut missing = fx.ev("Read", json!({}), json!({}));
    missing.cwd = fx.root.join("nope");
    assert!(effective_roots(&missing, true).is_empty());
}

#[test]
fn compact_reminder_conditions() {
    let _l = lock();
    let fx = Fixture::new("router-remind");
    let ev = fx.ev("Read", json!({}), json!({}));
    assert!(compact_cli_reminder(&ev, &cli_cfg()).is_none(), "session not ready");
    fx.ready();
    assert!(compact_cli_reminder(&ev, &cli_cfg()).unwrap().starts_with("Reminder (`ek` File CLI Routing)"));
    assert!(compact_cli_reminder(&ev, &mcp_cfg()).is_none());
    assert!(compact_cli_reminder(&ev, &json!({"hooks": {"ek-mcp-fs-router": false}})).is_none());
    let mut claude = fx.ev("Read", json!({}), json!({}));
    claude.runtime = Runtime::Claude;
    assert!(compact_cli_reminder(&claude, &cli_cfg()).is_none());
}

#[test]
fn session_start_text_marks_ready() {
    let _l = lock();
    let mut fx = Fixture::new("router-start");
    let ev = fx.ev("Read", json!({}), json!({}));
    assert!(session_start_text(&ev, &json!({"hooks": {"ek-mcp-fs-router": false}})).is_none());
    assert!(!session_is_pilot_ready(&fx.sid));
    let text = session_start_text(&ev, &cli_cfg()).unwrap();
    assert!(text.contains("Fast File CLI Routing"));
    assert!(session_is_pilot_ready(&fx.sid));
    let mut anon = fx.ev("Read", json!({}), json!({}));
    anon.session_id.clear();
    assert!(session_start_text(&anon, &mcp_cfg()).unwrap().contains("Fast File MCP Routing"));
    fx.g.unset("EK_FS_ROOTS");
    assert!(session_start_text(&ev, &mcp_cfg()).is_none(), "mcp mode without roots");
}
