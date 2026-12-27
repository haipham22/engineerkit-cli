use super::*;
use serde_json::json;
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
