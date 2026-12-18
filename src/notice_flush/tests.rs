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
        let dir = std::env::temp_dir().join(format!("ek-nf-test-{}-{tag}-{n}", std::process::id()));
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

fn agy_event(session: &str, artifact_dir: &str) -> NormalizedEvent {
    NormalizedEvent {
        runtime: Runtime::Antigravity,
        hook_event: String::new(),
        session_id: session.into(),
        transcript_path: String::new(),
        cwd: PathBuf::from("."),
        plugin_root: PathBuf::from("."),
        artifact_dir: artifact_dir.into(),
        invocation_num: None,
        tool_name: String::new(),
        tool_input: json!({}),
        raw_args: json!({}),
    }
}

#[test]
fn sanitize_sid_rules() {
    assert_eq!(sanitize_sid(""), "default");
    assert_eq!(sanitize_sid("abc-1_2"), "abc-1_2");
    assert_eq!(sanitize_sid("a b/.c"), "a_b_c");
    assert_eq!(sanitize_sid(&"x".repeat(80)).len(), 64);
}

#[test]
fn queue_path_prefers_artifact_scratch_dir() {
    let tmp = TempDir::new("path");
    let ev = agy_event("s 1", &tmp.abs("art"));
    assert_eq!(notice_queue_path(&ev), tmp.path().join("art/scratch/.ek_notices_s_1.json"));
    assert!(tmp.path().join("art/scratch").is_dir());
    assert_eq!(notice_queue_path(&agy_event("", "")), env::temp_dir().join("ek-notices-default.json"));
    // artifact dir that cannot be created (a regular file in the way) falls back to temp
    let blocker = tmp.write("file", "x");
    assert_eq!(notice_queue_path(&agy_event("z", &blocker)), env::temp_dir().join("ek-notices-z.json"));
}

#[test]
fn queue_dedupes_and_flush_drains() {
    let tmp = TempDir::new("queue");
    let ev = agy_event("q", &tmp.abs("art"));
    assert!(!queue_notice(&ev, "   "), "blank notices are rejected");
    assert!(queue_notice(&ev, "  first  "));
    assert!(queue_notice(&ev, "first"));
    assert!(queue_notice(&ev, "second"));
    let path = notice_queue_path(&ev);
    let stored: Vec<String> = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(stored, vec!["first", "second"]);
    assert_eq!(flush_notices_vec(&ev), vec!["first", "second"]);
    assert!(!path.exists(), "flush removes the queue");
    assert!(flush_notices_vec(&ev).is_empty());
}

#[test]
fn queue_and_flush_tolerate_corrupt_files() {
    let tmp = TempDir::new("corrupt");
    let ev = agy_event("c", &tmp.abs("art"));
    let path = notice_queue_path(&ev);
    fs::write(&path, "{not json").unwrap();
    assert!(queue_notice(&ev, "fresh"), "corrupt queue is replaced");
    assert_eq!(flush_notices_vec(&ev), vec!["fresh"]);
    fs::write(&path, r#"["  ok  ", 3, "", "  "]"#).unwrap();
    assert_eq!(flush_notices_vec(&ev), vec!["ok"], "non-strings and blanks dropped");
    fs::write(&path, r#"{"a": 1}"#).unwrap();
    assert!(flush_notices_vec(&ev).is_empty());
}

#[test]
fn queue_fails_when_tmp_write_fails() {
    let tmp = TempDir::new("fail");
    let ev = agy_event("f", &tmp.abs("art"));
    let path = notice_queue_path(&ev);
    // a directory at the tmp-file location makes fs::write fail
    fs::create_dir_all(path.with_extension(format!("{}.tmp", process::id()))).unwrap();
    assert!(!queue_notice(&ev, "msg"));
}

#[test]
fn run_notice_flush_injects_queued_notices() {
    let _g = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("run");
    let _e = EnvGuard::hermetic(tmp.path());
    let t0 = Instant::now();
    assert_eq!(run_notice_flush(&json!({"session_id": "c"}), t0), 0, "claude runtime is a no-op");
    let payload = json!({"conversationId": "run-nf", "artifactDirectoryPath": tmp.abs("art"), "workspacePaths": [tmp.abs("")]});
    assert_eq!(run_notice_flush(&payload, t0), 0, "empty queue");
    let ev = agy_event("run-nf", &tmp.abs("art"));
    assert!(queue_notice(&ev, "hello"));
    assert_eq!(run_notice_flush(&payload, t0), 0);
    assert!(!notice_queue_path(&ev).exists());
    let log = fs::read_to_string(tmp.path().join("metrics/hook-events.jsonl")).unwrap();
    assert!(log.contains("ek_notice_flush.py") && log.contains("\"decision\":\"inject\""), "{log}");
}
