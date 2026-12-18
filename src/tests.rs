//! Unit tests for the crate root (main.rs) plus shared hermetic helpers used by
//! other modules' test files (env guard + scratch dirs + metrics reader).
use super::*;
use serde_json::Value;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{MutexGuard, OnceLock};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// The OS temp dir as it was before any test redirected TMPDIR. Initialised at the
/// latest when an EnvGuard is created (lock held, TMPDIR still original), so scratch
/// dirs never land inside another test's redirected (and soon deleted) temp dir.
pub(crate) fn real_temp_dir() -> &'static Path {
    static BASE: OnceLock<PathBuf> = OnceLock::new();
    BASE.get_or_init(std::env::temp_dir)
}

/// Unique per-process/per-call suffix for temp names and session ids.
pub(crate) fn unique(tag: &str) -> String {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    format!("ek-ut-{}-{n}-{tag}", std::process::id())
}

/// Scratch dir under the OS temp dir, removed on drop.
pub(crate) struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub(crate) fn new(tag: &str) -> Self {
        let path = real_temp_dir().join(unique(tag));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
    pub(crate) fn join(&self, rel: impl AsRef<Path>) -> PathBuf {
        self.path.join(rel)
    }
    /// Writes rel (parents created) and returns its absolute path.
    pub(crate) fn write(&self, rel: &str, content: &str) -> PathBuf {
        let p = self.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(&p, content).expect("write file");
        p
    }
    pub(crate) fn mkdir(&self, rel: &str) -> PathBuf {
        let p = self.join(rel);
        fs::create_dir_all(&p).expect("mkdir");
        p
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Holds TEST_ENV_LOCK; every env var / cwd change made through it is restored on drop.
pub(crate) struct EnvGuard {
    saved: Vec<(String, Option<OsString>)>,
    cwd: Option<PathBuf>,
    _lock: MutexGuard<'static, ()>,
}

impl EnvGuard {
    pub(crate) fn new() -> Self {
        let lock = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        real_temp_dir();
        Self { saved: Vec::new(), cwd: None, _lock: lock }
    }
    fn remember(&mut self, key: &str) {
        if !self.saved.iter().any(|(k, _)| k == key) {
            self.saved.push((key.to_string(), env::var_os(key)));
        }
    }
    pub(crate) fn set(&mut self, key: &str, val: impl AsRef<OsStr>) -> &mut Self {
        self.remember(key);
        env::set_var(key, val);
        self
    }
    pub(crate) fn unset(&mut self, key: &str) -> &mut Self {
        self.remember(key);
        env::remove_var(key);
        self
    }
    pub(crate) fn chdir(&mut self, dir: &Path) -> &mut Self {
        if self.cwd.is_none() {
            self.cwd = env::current_dir().ok();
        }
        env::set_current_dir(dir).expect("chdir");
        self
    }
    /// Isolates hook code from the real machine: HOME, metrics dir, global config
    /// (the "/nonexistent" prefix also disables the git ls-remote update check),
    /// and every env var that redirects cwd/plugin root.
    pub(crate) fn hermetic(&mut self, td: &TempDir) -> &mut Self {
        self.set("HOME", td.join("home"))
            .unset("USERPROFILE")
            .set("EK_FILE_METRICS_DIR", td.join("metrics"))
            .set("EK_CONFIG_GLOBAL", "/nonexistent/ek-unit-test.json")
            .unset("EK_CONFIG_LOCAL")
            .unset("CLAUDE_PROJECT_DIR")
            .unset("CLAUDE_PLUGIN_ROOT")
            .unset("PLUGIN_ROOT")
            .unset("EK_NO_USER_DIFF")
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        if let Some(c) = self.cwd.take() {
            let _ = env::set_current_dir(c);
        }
        for (k, v) in self.saved.drain(..).rev() {
            match v {
                Some(v) => env::set_var(&k, v),
                None => env::remove_var(&k),
            }
        }
    }
}

/// Rows of hook-events.jsonl in the given metrics dir (empty when absent).
pub(crate) fn hook_events(metrics_dir: &Path) -> Vec<Value> {
    fs::read_to_string(metrics_dir.join("hook-events.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

#[test]
fn version_constant_is_set() {
    assert!(!VERSION.is_empty());
    assert!(!VERSION.contains(char::is_whitespace));
}

#[test]
fn print_hooks_list_returns_success() {
    assert_eq!(print_hooks_list(), 0);
}

#[test]
fn run_doctor_succeeds_for_each_sentry_state() {
    let td = TempDir::new("doctor");
    let mut g = EnvGuard::new();
    g.hermetic(&td).chdir(td.path()).unset("DO_NOT_TRACK").unset("SENTRY_DSN").unset("EK_NO_TELEMETRY");
    // default off
    assert!(!sentry::is_opted_out());
    assert!(sentry::resolve_config(VERSION).is_none());
    assert_eq!(run_doctor(), 0);
    // enabled
    g.set("SENTRY_DSN", "http://k@127.0.0.1:9/1");
    assert!(sentry::resolve_config(VERSION).is_some());
    assert_eq!(run_doctor(), 0);
    // opted out wins over DSN
    g.set("EK_NO_TELEMETRY", "1");
    assert!(sentry::is_opted_out());
    assert_eq!(run_doctor(), 0);
}

fn python_hook_fixture(td: &TempDir, file: &str) -> PathBuf {
    let script = "import sys\n\
data = sys.stdin.read()\n\
open(sys.argv[1], 'w').write(data + '|' + ' '.join(sys.argv[2:]))\n\
sys.exit(int(sys.argv[2]) if len(sys.argv) > 2 and sys.argv[2].isdigit() else 0)\n";
    td.write(&format!("hooks/{file}"), script)
}

#[test]
fn delegate_python_hook_without_script_is_noop() {
    let root = TempDir::new("deleg-none");
    let mut g = EnvGuard::new();
    g.set("CLAUDE_PLUGIN_ROOT", root.path()).set("PLUGIN_ROOT", root.path()).chdir(root.path());
    assert_eq!(delegate_python_hook("missing-hook", &[], "{}"), 0);
}

#[test]
fn delegate_python_hook_runs_snake_case_script_with_stdin_and_args() {
    let root = TempDir::new("deleg-snake");
    python_hook_fixture(&root, "my_hook.py");
    let out = root.join("out.txt");
    let mut g = EnvGuard::new();
    g.set("CLAUDE_PLUGIN_ROOT", root.path()).unset("PLUGIN_ROOT");
    let code = delegate_python_hook("my-hook", &[out.to_string_lossy().into_owned(), "7".into()], "PAYLOAD");
    assert_eq!(code, 7, "exit code of the python hook is propagated");
    assert_eq!(fs::read_to_string(&out).unwrap(), "PAYLOAD|7");
}

#[test]
fn delegate_python_hook_resolves_kebab_name_via_plugin_root() {
    let root = TempDir::new("deleg-kebab");
    let empty = TempDir::new("deleg-kebab-cwd");
    python_hook_fixture(&root, "other-hook.py");
    let out = root.join("out.txt");
    let mut g = EnvGuard::new();
    g.unset("CLAUDE_PLUGIN_ROOT").set("PLUGIN_ROOT", root.path()).chdir(empty.path());
    let code = delegate_python_hook("other_hook.py", &[out.to_string_lossy().into_owned(), "x".into()], "in");
    assert_eq!(code, 0);
    assert_eq!(fs::read_to_string(&out).unwrap(), "in|x");
}

#[test]
fn delegate_python_hook_falls_back_to_cwd_and_signal_exit_maps_to_zero() {
    let root = TempDir::new("deleg-cwd");
    root.write("hooks/killer.py", "import os, signal\nos.kill(os.getpid(), signal.SIGKILL)\n");
    let mut g = EnvGuard::new();
    g.unset("CLAUDE_PLUGIN_ROOT").unset("PLUGIN_ROOT").chdir(root.path());
    // killed by a signal: no exit code, fail-open to 0
    assert_eq!(delegate_python_hook("killer", &[], ""), 0);
}

#[test]
fn handle_panic_fail_open_consumes_last_panic_and_returns_zero() {
    let td = TempDir::new("panic");
    let mut g = EnvGuard::new();
    g.hermetic(&td).unset("SENTRY_DSN").set("EK_NO_TELEMETRY", "1");
    *LAST_PANIC.lock().unwrap_or_else(|e| e.into_inner()) = Some(("boom".into(), "src/x.rs".into(), 3));
    assert_eq!(handle_panic_fail_open(), 0);
    assert!(LAST_PANIC.lock().unwrap_or_else(|e| e.into_inner()).is_none(), "panic info is taken");
    // no recorded panic -> default info path, still fail-open
    assert_eq!(handle_panic_fail_open(), 0);
}
