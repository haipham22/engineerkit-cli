use super::*;
use crate::adapter::Runtime;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Unique, self-cleaning temp dir (pid + tag + counter keeps parallel tests apart).
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("ek-pg-test-{}-{tag}-{n}", std::process::id()));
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

const TOKENS: &str = r##"{"color": {"--brand": "#123456", "nested": {"--accent": "#fff"}}, "--space": "4px", "plain": "x"}"##;

fn project(tag: &str) -> TempDir {
    let tmp = TempDir::new(tag);
    tmp.write("prototype/tokens.json", TOKENS);
    tmp
}

fn write_ev(tmp: &TempDir, rel: &str, content: &str) -> NormalizedEvent {
    event(tmp.path(), "Write", json!({"file_path": tmp.abs(rel), "content": content}))
}

#[test]
fn declared_tokens_walks_nested_double_dash_keys() {
    let tmp = project("tokens");
    let got = declared_tokens(&tmp.path().join("prototype/tokens.json"));
    let mut v: Vec<_> = got.into_iter().collect();
    v.sort();
    assert_eq!(v, vec!["--accent", "--brand", "--space"]);
    assert!(declared_tokens(&tmp.path().join("missing.json")).is_empty());
    tmp.write("bad.json", "{not json");
    assert!(declared_tokens(&tmp.path().join("bad.json")).is_empty());
}

#[test]
fn nudge_message_names_the_screen() {
    let m = nudge_message("prototype/gallery/screens/s1.html");
    assert!(m.starts_with("## Prototype is the spec:"));
    assert!(m.contains("gallery screen prototype/gallery/screens/s1.html"));
}

#[test]
fn skips_when_disabled_or_non_write_tool() {
    let tmp = project("skip");
    let ev = write_ev(&tmp, "prototype/a.css", "a { color: #ff0000; }");
    let off = json!({"hooks": {"ek-prototype-guard": false}});
    assert_eq!(evaluate_prototype_guard(&ev, &off), Ok(None));
    let read = event(tmp.path(), "Read", json!({"file_path": tmp.abs("prototype/a.css")}));
    assert_eq!(evaluate_prototype_guard(&read, &json!({})), Ok(None));
}

#[test]
fn blocks_raw_color_outside_root() {
    let tmp = project("color");
    let ev = write_ev(&tmp, "prototype/app.css", "body {\n  color: #ff0000;\n}");
    let err = evaluate_prototype_guard(&ev, &json!({})).unwrap_err();
    assert!(err.starts_with("prototype guard: blocked - tokens.json is the only color law"), "{err}");
    assert!(err.contains("raw color literal outside a :root block (line ~2 of the new content)"));
}

#[test]
fn allows_colors_inside_root_and_declared_vars() {
    let tmp = project("root-ok");
    let css = ":root {\n  --brand: #123456;\n  --x: rgb(1,2,3);\n}\nbody { color: var(--brand); margin: var( --space); }";
    let ev = write_ev(&tmp, "prototype/app.css", css);
    assert_eq!(evaluate_prototype_guard(&ev, &json!({})), Ok(None));
}

#[test]
fn blocks_undeclared_var() {
    let tmp = project("var");
    let ev = write_ev(&tmp, "prototype/page.html", "<div style=\"color: var(--nope)\"></div>");
    let err = evaluate_prototype_guard(&ev, &json!({})).unwrap_err();
    assert!(err.contains("var(--nope) is not declared in prototype/tokens.json"), "{err}");
}

#[test]
fn undeclared_var_ignored_when_tokens_declare_nothing() {
    let tmp = TempDir::new("empty-tokens");
    tmp.write("prototype/tokens.json", "{}");
    let ev = write_ev(&tmp, "prototype/page.html", "<p style=\"color: var(--free)\"></p>");
    assert_eq!(evaluate_prototype_guard(&ev, &json!({})), Ok(None));
}

#[test]
fn violations_capped_at_eight_lines() {
    let tmp = project("cap");
    let css: String = (0..12).map(|i| format!("a{i} {{ color: #00000{}; }}\n", i % 10)).collect();
    let err = evaluate_prototype_guard(&write_ev(&tmp, "prototype/many.css", &css), &json!({})).unwrap_err();
    assert_eq!(err.matches("raw color literal").count(), 8);
}

#[test]
fn non_style_and_exempt_prototype_files_pass() {
    let tmp = project("exempt");
    let js = write_ev(&tmp, "prototype/app.js", "const c = '#ff0000';");
    assert_eq!(evaluate_prototype_guard(&js, &json!({})), Ok(None));
    let md = write_ev(&tmp, "prototype/notes.md", "#ff0000");
    assert_eq!(evaluate_prototype_guard(&md, &json!({})), Ok(None));
    let tok = write_ev(&tmp, "prototype/tokens.json", "{\"--a\": \"#fff\"}");
    assert_eq!(evaluate_prototype_guard(&tok, &json!({})), Ok(None));
    let outside = write_ev(&tmp, "src/app.css", "a { color: #ff0000; }");
    assert_eq!(evaluate_prototype_guard(&outside, &json!({})), Ok(None));
}

#[test]
fn no_tokens_file_means_no_color_law() {
    let tmp = TempDir::new("no-tokens");
    let ev = write_ev(&tmp, "prototype/app.css", "a { color: #ff0000; }");
    assert_eq!(evaluate_prototype_guard(&ev, &json!({})), Ok(None));
}

#[test]
fn generated_file_is_blocked() {
    let tmp = project("generated");
    let fp = tmp.write("prototype/gen.css", "/* GENERATED \u{2014} do not edit */\na {}\n");
    let ev = event(tmp.path(), "Edit", json!({"file_path": fp, "old_string": "a {}", "new_string": "b {}"}));
    let err = evaluate_prototype_guard(&ev, &json!({})).unwrap_err();
    assert!(err.starts_with("prototype guard: this file is generated"), "{err}");
}

#[test]
fn edit_inside_existing_root_block_is_exempt() {
    let tmp = project("edit-root");
    let fp = tmp.write("prototype/app.css", ":root {\n  --brand: #111111;\n}\nbody { color: var(--brand); }\n");
    let ok = event(tmp.path(), "Edit", json!({"file_path": fp, "old_string": "--brand: #111111;", "new_string": "--brand: #222222;"}));
    assert_eq!(evaluate_prototype_guard(&ok, &json!({})), Ok(None));
    let bad = event(tmp.path(), "Edit", json!({"file_path": fp, "old_string": "body { color: var(--brand); }", "new_string": "body { color: #222222; }"}));
    assert!(evaluate_prototype_guard(&bad, &json!({})).unwrap_err().contains("raw color literal"));
}

#[test]
fn multiedit_new_root_block_is_exempt() {
    let tmp = project("multi");
    let fp = tmp.write("prototype/app.css", "body {}\n");
    let ev = event(tmp.path(), "MultiEdit", json!({"file_path": fp, "edits": [
        {"old_string": "body {}", "new_string": ":root {\n  --brand: hsl(1, 2%, 3%);\n}"}
    ]}));
    assert_eq!(evaluate_prototype_guard(&ev, &json!({})), Ok(None));
}

#[test]
fn gallery_screen_name_must_be_s_id() {
    let tmp = project("screen-name");
    fs::create_dir_all(tmp.path().join("prototype/gallery/screens")).unwrap();
    let bad = write_ev(&tmp, "prototype/gallery/screens/login-page.html", "<p></p>");
    let err = evaluate_prototype_guard(&bad, &json!({})).unwrap_err();
    assert!(err.contains("login-page.html does not match s<id>.html"), "{err}");
    let good = write_ev(&tmp, "prototype/gallery/screens/s12.html", "<p></p>");
    assert_eq!(evaluate_prototype_guard(&good, &json!({})), Ok(None));
    // Non-html file in the screens dir and Edits are not name-checked.
    let txt = write_ev(&tmp, "prototype/gallery/screens/readme.txt", "x");
    assert_eq!(evaluate_prototype_guard(&txt, &json!({})), Ok(None));
}

#[test]
fn check_screen_name_needs_existing_screens_dir() {
    let tmp = TempDir::new("no-screens-dir");
    let ev = write_ev(&tmp, "prototype/gallery/screens/whatever.html", "");
    assert_eq!(check_screen_name(&ev, &tmp.abs("prototype/gallery/screens/whatever.html")), Ok(()));
    assert_eq!(check_screen_name(&ev, ""), Ok(()));
}

#[test]
fn guarded_tokens_path_rules() {
    let tmp = project("guarded");
    let ev = event(tmp.path(), "Write", json!({}));
    assert_eq!(guarded_tokens_path(&ev, &tmp.abs("prototype/x.css")), Some(tmp.path().join("prototype/tokens.json")));
    assert_eq!(guarded_tokens_path(&ev, &tmp.abs("prototype/tokens.json")), None);
    assert_eq!(guarded_tokens_path(&ev, &tmp.abs("prototype/a.md")), None);
    assert_eq!(guarded_tokens_path(&ev, &tmp.abs("src/x.css")), None);
    assert_eq!(guarded_tokens_path(&ev, ""), None);
}

#[test]
fn new_ui_nudge_flows_through_evaluate() {
    let tmp = TempDir::new("nudge");
    tmp.write("prototype/screens-map.json", r#"{"uiDirs": ["src/**"], "galleryScreens": "prototype/gallery/screens"}"#);
    tmp.write("prototype/gallery/screens/s1.html", "<p></p>");
    tmp.write("prototype/APPROVED.md", "Status: APPROVED\n");
    let ev = write_ev(&tmp, "src/pages/login.tsx", "export {}");
    let nudge = evaluate_prototype_guard(&ev, &json!({})).unwrap().expect("nudge");
    assert!(nudge.contains("prototype/gallery/screens/s1.html"), "{nudge}");
}

#[test]
fn run_prototype_guard_exit_codes() {
    let _g = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = project("run");
    let saved: Vec<_> = ["HOME", "EK_FILE_METRICS_DIR", "EK_CONFIG_GLOBAL", "EK_CONFIG_LOCAL", "CLAUDE_PROJECT_DIR", "CLAUDE_PLUGIN_ROOT", "PLUGIN_ROOT"]
        .iter().map(|k| (*k, std::env::var_os(k))).collect();
    std::env::set_var("HOME", tmp.path().join("home"));
    std::env::set_var("EK_FILE_METRICS_DIR", tmp.path().join("metrics"));
    std::env::set_var("EK_CONFIG_GLOBAL", "");
    for k in ["EK_CONFIG_LOCAL", "CLAUDE_PROJECT_DIR", "CLAUDE_PLUGIN_ROOT", "PLUGIN_ROOT"] { std::env::remove_var(k); }

    let blocked = json!({"session_id": "s", "tool_name": "Write", "cwd": tmp.abs(""),
        "tool_input": {"file_path": tmp.abs("prototype/a.css"), "content": "a { color: #ff0000; }"}});
    let allowed = json!({"session_id": "s", "tool_name": "Write", "cwd": tmp.abs(""),
        "tool_input": {"file_path": tmp.abs("prototype/a.css"), "content": "a { color: var(--brand); }"}});
    let codes = (run_prototype_guard(&blocked, Instant::now()), run_prototype_guard(&allowed, Instant::now()));
    let log = fs::read_to_string(tmp.path().join("metrics/hook-events.jsonl")).unwrap_or_default();

    for (k, v) in saved {
        match v { Some(val) => std::env::set_var(k, val), None => std::env::remove_var(k) }
    }
    assert_eq!(codes, (2, 0));
    assert!(log.contains("\"decision\":\"deny\"") && log.contains("\"decision\":\"allow\""), "{log}");
}
