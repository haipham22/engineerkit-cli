use super::*;
use crate::adapter::Runtime;
use serde_json::json;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Unique, self-cleaning temp dir (pid + tag + counter keeps parallel tests apart).
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("ek-wgp-test-{}-{tag}-{n}", std::process::id()));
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

fn event(cwd: &Path, tool: &str, input: Value) -> NormalizedEvent {
    NormalizedEvent {
        runtime: Runtime::Claude,
        hook_event: String::new(),
        session_id: "test-session".into(),
        transcript_path: String::new(),
        cwd: cwd.to_path_buf(),
        plugin_root: cwd.to_path_buf(),
        artifact_dir: String::new(),
        invocation_num: None,
        tool_name: tool.into(),
        tool_input: input.clone(),
        raw_args: input,
    }
}

fn write_ev(tmp: &TempDir, rel: &str, content: &str) -> NormalizedEvent {
    event(tmp.path(), "Write", json!({"file_path": tmp.abs(rel), "content": content}))
}

#[test]
fn pre_write_collects_guidance_and_integrity_warning() {
    let tmp = TempDir::new("pre-ok");
    let ctxs = evaluate_pre_write(&write_ev(&tmp, "src/a.rs", "fn main() {}"), &json!({})).unwrap();
    assert_eq!(ctxs, vec![crate::write_helpers::NAMING_GUIDANCE.to_string()]);
    let warn = evaluate_pre_write(&write_ev(&tmp, "src/a.rs", "caf\u{c3}\u{a9}"), &json!({})).unwrap();
    assert_eq!(warn.len(), 2);
    assert!(warn[1].contains("C2 mojibake"));
    let edit = event(tmp.path(), "Edit", json!({"file_path": tmp.abs("src/a.rs"), "new_string": "ok"}));
    assert!(evaluate_pre_write(&edit, &json!({})).unwrap().is_empty());
}

#[test]
fn pre_write_includes_prototype_nudge() {
    let tmp = TempDir::new("pre-nudge");
    tmp.write("prototype/screens-map.json", r#"{"uiDirs": ["src/**"], "galleryScreens": "g"}"#);
    tmp.write("g/s1.html", "");
    tmp.write("prototype/APPROVED.md", "Status: APPROVED\n");
    let ctxs = evaluate_pre_write(&write_ev(&tmp, "src/home.tsx", "x"), &json!({})).unwrap();
    assert_eq!(ctxs.len(), 2);
    assert!(ctxs[1].starts_with("## Prototype is the spec:"));
}

#[test]
fn pre_write_maps_errors_to_hook_names() {
    let tmp = TempDir::new("pre-err");
    tmp.write("prototype/tokens.json", r#"{"--a": "1"}"#);
    let (hook, msg) = evaluate_pre_write(&write_ev(&tmp, "prototype/x.css", "a { color: rgba(0,0,0,1); }"), &json!({})).unwrap_err();
    assert_eq!(hook, "ek_prototype_guard.py");
    assert!(msg.contains("color law"));
    let (hook, _) = evaluate_pre_write(&write_ev(&tmp, "src/x.tsx", "<p data-screen=\"s1\">"), &json!({})).unwrap_err();
    assert_eq!(hook, "ek_demo_leak_guard.py");
    let enforce = json!({"integrity": {"mode": "enforce"}});
    let (hook, _) = evaluate_pre_write(&write_ev(&tmp, "src/y.rs", "_TO_FILL_"), &enforce).unwrap_err();
    assert_eq!(hook, "ek_write_integrity_guard.py");
}

fn claude_payload(tmp: &TempDir, rel: &str, content: &str) -> Value {
    json!({"session_id": "wg", "tool_name": "Write", "cwd": tmp.abs(""),
        "tool_input": {"file_path": tmp.abs(rel), "content": content}})
}

#[test]
fn run_entry_points_return_exit_codes() {
    let _g = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("run");
    let _e = EnvGuard::hermetic(tmp.path());
    tmp.write("prototype/tokens.json", "{}");
    let t0 = Instant::now();
    let leak = claude_payload(&tmp, "src/a.tsx", "<p data-screen=\"s1\">");
    let clean = claude_payload(&tmp, "src/a.tsx", "<p>ok</p>");
    let corrupt = claude_payload(&tmp, "src/b.rs", "caf\u{c3}\u{a9}");
    assert_eq!(run_demo_leak_guard(&leak, t0), 2);
    assert_eq!(run_demo_leak_guard(&clean, t0), 0);
    assert_eq!(run_write_integrity_guard(&corrupt, t0), 0, "log-only mode allows with context");
    assert_eq!(run_write_integrity_guard(&clean, t0), 0);
    assert_eq!(run_pre_write(&clean, t0), 0);
    assert_eq!(run_pre_write(&leak, t0), 2);
    tmp.write(".ek.json", r#"{"integrity": {"mode": "enforce"}, "hooks": {"descriptive-name": false}}"#);
    assert_eq!(run_write_integrity_guard(&corrupt, t0), 2);
    let edit = json!({"session_id": "wg", "tool_name": "Edit", "cwd": tmp.abs(""), "tool_input": {"file_path": tmp.abs("src/c.rs"), "new_string": "ok"}});
    assert_eq!(run_pre_write(&edit, t0), 0, "no contexts -> plain allow");
    let log = fs::read_to_string(tmp.path().join("metrics/hook-events.jsonl")).expect("events");
    assert!(log.contains("ek_demo_leak_guard.py") && log.contains("ek_write_integrity_guard.py") && log.contains("pre-write"));
}
