use super::*;
use crate::adapter::Runtime;
use serde_json::json;
use std::ffi::OsString;
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Unique, self-cleaning temp dir (pid + tag + counter keeps parallel tests apart).
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("ek-wh-test-{}-{tag}-{n}", std::process::id()));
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

#[test]
fn descriptive_name_only_for_enabled_write() {
    let tmp = TempDir::new("dn");
    let on = json!({});
    let off = json!({"hooks": {"descriptive-name": false}});
    assert_eq!(evaluate_descriptive_name(&event(tmp.path(), "Write", json!({})), &on), Some(NAMING_GUIDANCE));
    assert_eq!(evaluate_descriptive_name(&event(tmp.path(), "Edit", json!({})), &on), None);
    assert_eq!(evaluate_descriptive_name(&event(tmp.path(), "Write", json!({})), &off), None);
    assert!(NAMING_GUIDANCE.starts_with("## File naming guidance:"));
}

#[test]
fn run_descriptive_name_returns_zero_enabled_and_disabled() {
    let _g = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("run-dn");
    let _e = EnvGuard::hermetic(tmp.path());
    let payload = json!({"session_id": "s", "tool_name": "Write", "cwd": tmp.abs(""), "tool_input": {"file_path": tmp.abs("a.ts")}});
    assert_eq!(run_descriptive_name(&payload, Instant::now()), 0);
    let hooks_log = tmp.path().join("metrics/hook-events.jsonl");
    let logged = fs::read_to_string(&hooks_log).expect("hook event recorded");
    assert!(logged.contains("descriptive_name.py"));

    tmp.write(".ek.json", r#"{"hooks": {"descriptive-name": false}}"#);
    assert_eq!(run_descriptive_name(&payload, Instant::now()), 0);
    let lines = fs::read_to_string(&hooks_log).unwrap().lines().count();
    assert_eq!(lines, 2, "disabled path still records an allow event");
}

#[test]
fn rel_inside_project_resolves_relative_and_absolute() {
    let tmp = TempDir::new("rel");
    tmp.write("src/a.rs", "x");
    assert_eq!(rel_inside_project(tmp.path(), ""), None);
    assert_eq!(rel_inside_project(tmp.path(), "src/a.rs").as_deref(), Some("src/a.rs"));
    assert_eq!(rel_inside_project(tmp.path(), &tmp.abs("src/a.rs")).as_deref(), Some("src/a.rs"));
    // not-yet-existing files resolve too
    assert_eq!(rel_inside_project(tmp.path(), &tmp.abs("new/dir/b.rs")).as_deref(), Some("new/dir/b.rs"));
}

#[test]
fn rel_inside_project_rejects_outside_and_root() {
    let tmp = TempDir::new("rel-out");
    let other = TempDir::new("rel-other");
    assert_eq!(rel_inside_project(tmp.path(), &other.abs("x.rs")), None);
    assert_eq!(rel_inside_project(tmp.path(), "../escape.rs"), None);
    assert_eq!(rel_inside_project(tmp.path(), &tmp.abs("")), None, "root itself has empty rel");
}

#[test]
fn new_write_lines_write_skips_existing_lines() {
    let tmp = TempDir::new("nwl-write");
    let fp = tmp.write("f.txt", "keep\nold\n");
    let input = json!({"file_path": fp, "content": "keep\nnew\nnew\nother"});
    assert_eq!(new_write_lines("Write", &input, false), vec!["new", "new", "other"]);
    assert_eq!(new_write_lines("Write", &input, true), vec!["new", "other"]);
}

#[test]
fn new_write_lines_write_without_existing_file_or_fields() {
    let input = json!({"content": "a\nb"});
    assert_eq!(new_write_lines("Write", &input, false), vec!["a", "b"]);
    assert!(new_write_lines("Write", &json!({}), false).is_empty());
}

#[test]
fn new_write_lines_multiedit_and_edit() {
    let multi = json!({"edits": [{"new_string": "x\ny"}, {"old_string": "no new"}, {"new_string": "z"}]});
    assert_eq!(new_write_lines("MultiEdit", &multi, false), vec!["x", "y", "z"]);
    assert!(new_write_lines("MultiEdit", &json!({}), false).is_empty());
    assert_eq!(new_write_lines("Edit", &json!({"new_string": "p\nq"}), false), vec!["p", "q"]);
    assert!(new_write_lines("Edit", &json!({}), false).is_empty());
}

#[test]
fn glob_regex_translates_stars_and_escapes() {
    let deep = glob_regex("src/**").unwrap();
    assert!(deep.is_match("src/a/b/c.tsx"));
    assert!(!deep.is_match("lib/a.tsx"));
    let single = glob_regex("*.rs").unwrap();
    assert!(single.is_match("main.rs"));
    assert!(!single.is_match("src/main.rs"), "single star must not cross '/'");
    let lit = glob_regex("a.b").unwrap();
    assert!(lit.is_match("a.b"));
    assert!(!lit.is_match("axb"), "dot is escaped");
    assert_eq!(glob_regex("").unwrap().as_str(), "^$");
}

#[test]
fn path_matches_any_pattern() {
    let pats = vec!["docs/**".to_string(), "*.md".to_string()];
    assert!(path_matches(&pats, "docs/x/y.txt"));
    assert!(path_matches(&pats, "README.md"));
    assert!(!path_matches(&pats, "src/README.rs"));
    assert!(!path_matches(&[], "anything"));
}

#[test]
fn walk_files_rec_lists_sorted_recursive_files() {
    let tmp = TempDir::new("walk");
    tmp.write("b.txt", "");
    tmp.write("a/z.txt", "");
    tmp.write("a/deep/y.txt", "");
    let mut out = Vec::new();
    walk_files_rec(tmp.path(), &mut out);
    let rels: Vec<String> = out.iter().map(|p| p.strip_prefix(tmp.path()).unwrap().to_string_lossy().replace('\\', "/")).collect();
    assert_eq!(rels, vec!["a/deep/y.txt", "a/z.txt", "b.txt"]);

    let mut none = Vec::new();
    walk_files_rec(&tmp.path().join("missing"), &mut none);
    assert!(none.is_empty());
}
