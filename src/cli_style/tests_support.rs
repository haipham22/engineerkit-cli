//! Shared helpers for unit tests: an env/cwd/color-state guard plus temp-dir utilities.
use super::{set_color_override, set_diff_override};
use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::MutexGuard;

static SEQ: AtomicUsize = AtomicUsize::new(0);

/// Env vars cleared on entry so host session state (e.g. running inside Claude Code) never leaks in.
const CLEARED: &[&str] = &[
    "EK_COLOR", "NO_COLOR", "EK_DIFF", "EK_NO_USER_DIFF", "CLAUDE_SESSION_ID", "ANTIGRAVITY_CONVERSATION_ID",
    "EK_SESSION_ID", "CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT",
];

/// Unique, empty temp dir (not removed automatically; see `TestEnv` / `TempDir`).
pub(crate) fn unique_dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let d = env::temp_dir().join(format!("ek-ut-{}-{tag}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).expect("create temp dir");
    d
}

/// Temp dir removed on drop; for tests that touch no env state.
pub(crate) struct TempDir(pub PathBuf);

impl TempDir {
    pub(crate) fn new(tag: &str) -> Self { TempDir(unique_dir(tag)) }
    pub(crate) fn path(&self) -> &Path { &self.0 }
    /// Writes `rel` (parents created) and returns its full path as a String.
    pub(crate) fn write(&self, rel: &str, content: &str) -> String {
        let p = self.0.join(rel);
        if let Some(parent) = p.parent() { fs::create_dir_all(parent).expect("mkdir"); }
        fs::write(&p, content).expect("write file");
        p.to_string_lossy().into_owned()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

/// Holds `TEST_ENV_LOCK`, isolates HOME / metrics / diff-queue / tee dirs into a fresh temp dir,
/// forces color+diff off, and restores env, cwd and display overrides on drop.
pub(crate) struct TestEnv {
    saved: Vec<(String, Option<OsString>)>,
    saved_cwd: Option<PathBuf>,
    pub(crate) tmp: TempDir,
    _lock: MutexGuard<'static, ()>,
}

impl TestEnv {
    pub(crate) fn new(tag: &str) -> Self {
        let lock = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = TempDir::new(tag);
        let mut t = TestEnv { saved: Vec::new(), saved_cwd: None, tmp, _lock: lock };
        let root = t.tmp.0.clone();
        for (k, sub) in [("HOME", "home"), ("EK_FILE_METRICS_DIR", "metrics"), ("EK_DIFF_QUEUE_DIR", "queue"), ("MCP_TOOL_HUB_TEE_DIR", "tee")] {
            let d = root.join(sub);
            fs::create_dir_all(&d).expect("mkdir sub");
            t.set(k, &d.to_string_lossy());
        }
        for k in CLEARED { t.remove(k); }
        set_color_override(false);
        set_diff_override(false);
        t
    }

    fn save(&mut self, k: &str) {
        if !self.saved.iter().any(|(s, _)| s == k) { self.saved.push((k.to_string(), env::var_os(k))); }
    }

    pub(crate) fn set(&mut self, k: &str, v: &str) { self.save(k); env::set_var(k, v); }
    pub(crate) fn remove(&mut self, k: &str) { self.save(k); env::remove_var(k); }

    /// Changes the process cwd (restored on drop).
    pub(crate) fn chdir(&mut self, p: &Path) {
        if self.saved_cwd.is_none() { self.saved_cwd = env::current_dir().ok(); }
        env::set_current_dir(p).expect("chdir");
    }

    pub(crate) fn root(&self) -> &Path { self.tmp.path() }
    pub(crate) fn path(&self, sub: &str) -> PathBuf { self.tmp.0.join(sub) }
    pub(crate) fn write(&self, rel: &str, content: &str) -> String { self.tmp.write(rel, content) }

    /// Contents of the metrics log written by `record_cli_metric` (empty when absent).
    pub(crate) fn metrics(&self) -> String {
        fs::read_to_string(self.path("metrics").join("hub-events.jsonl")).unwrap_or_default()
    }

    /// Contents of all diff-queue files (empty when none).
    pub(crate) fn queue(&self) -> String {
        let mut out = String::new();
        if let Ok(rd) = fs::read_dir(self.path("queue")) {
            for e in rd.flatten() { out.push_str(&fs::read_to_string(e.path()).unwrap_or_default()); }
        }
        out
    }
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        if let Some(c) = self.saved_cwd.take() { let _ = env::set_current_dir(c); }
        for (k, v) in self.saved.drain(..) {
            match v { Some(val) => env::set_var(&k, val), None => env::remove_var(&k) }
        }
        set_color_override(false);
        set_diff_override(false);
    }
}

/// Removes ANSI SGR escapes (`ESC[...m`).
pub(crate) fn strip_ansi(s: &str) -> String {
    regex::Regex::new("\x1b\\[[0-9;]*m").expect("ansi regex").replace_all(s, "").into_owned()
}

/// `&[&str]` -> `Vec<String>` for CLI arg slices.
pub(crate) fn sv(items: &[&str]) -> Vec<String> { items.iter().map(|s| (*s).to_string()).collect() }
