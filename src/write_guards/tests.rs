use super::*;
use crate::adapter::Runtime;
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Unique, self-cleaning temp dir (pid + tag + counter keeps parallel tests apart).
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("ek-wg-test-{}-{tag}-{n}", std::process::id()));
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

/// Project root with prototype/tokens.json (enables the demo-leak guard).
fn proto_project(tag: &str) -> TempDir {
    let tmp = TempDir::new(tag);
    tmp.write("prototype/tokens.json", "{}");
    tmp
}

fn write_ev(tmp: &TempDir, rel: &str, content: &str) -> NormalizedEvent {
    event(tmp.path(), "Write", json!({"file_path": tmp.abs(rel), "content": content}))
}

#[test]
fn format_findings_trims_truncates_and_caps() {
    let long = format!("   {}   ", "x".repeat(150));
    let findings: Vec<(&str, String)> = (0..10).map(|_| ("R1", long.clone())).collect();
    let out = format_findings(&findings);
    let rows: Vec<&str> = out.lines().collect();
    assert_eq!(rows.len(), 8);
    assert_eq!(rows[0], format!("  R1  <-  {}", "x".repeat(100)));
    assert_eq!(format_findings(&[]), "");
}

#[test]
fn gallery_inventory_collects_components_from_html_tags() {
    let tmp = TempDir::new("inv");
    tmp.write("prototype/gallery/s1.html", "<div data-component=\"ChatBox\">\n<span\n data-component=\"Send-Btn\"></span></div>");
    tmp.write("prototype/gallery/sub/s2.html", "<p data-component=\"Footer_1\"></p> text data-component=\"NotInTag\"");
    tmp.write("prototype/gallery/notes.txt", "<p data-component=\"TxtOnly\"></p>");
    let inv = gallery_inventory(tmp.path());
    let mut names: Vec<_> = inv.into_iter().collect();
    names.sort();
    assert_eq!(names, vec!["ChatBox", "Footer_1", "Send-Btn"]);
    assert!(gallery_inventory(&tmp.path().join("nowhere")).is_empty());
}

#[test]
fn demo_leak_skips_out_of_scope_events() {
    let tmp = proto_project("leak-skip");
    let bad = "<div data-screen=\"s1\"></div>";
    let off = json!({"hooks": {"ek-demo-leak-guard": false}});
    assert_eq!(evaluate_demo_leak_guard(&write_ev(&tmp, "src/a.tsx", bad), &off), Ok(()));
    let read = event(tmp.path(), "Read", json!({"file_path": tmp.abs("src/a.tsx")}));
    assert_eq!(evaluate_demo_leak_guard(&read, &json!({})), Ok(()));
    let other = TempDir::new("leak-outside");
    assert_eq!(evaluate_demo_leak_guard(&write_ev(&other, "src/a.tsx", bad), &json!({})), Ok(()), "no tokens.json in that project");
    let outside_root = event(tmp.path(), "Write", json!({"file_path": other.abs("a.tsx"), "content": bad}));
    assert_eq!(evaluate_demo_leak_guard(&outside_root, &json!({})), Ok(()), "outside project");
    for rel in ["prototype/x.html", "docs/a.md", "src/tests/a.tsx", "src/A.Test.tsx", "src/__tests__/b.ts", "e2e/c.ts", "src/d.spec.ts"] {
        assert_eq!(evaluate_demo_leak_guard(&write_ev(&tmp, rel, bad), &json!({})), Ok(()), "{rel}");
    }
    let no_tokens = TempDir::new("leak-no-tokens");
    assert_eq!(evaluate_demo_leak_guard(&write_ev(&no_tokens, "src/a.tsx", bad), &json!({})), Ok(()));
}

#[test]
fn demo_leak_reports_each_rule() {
    let tmp = proto_project("leak-rules");
    tmp.write("prototype/gallery/s1.html", "<div data-component=\"ChatBox\"></div>");
    let content = [
        "<main data-screen=\"s1\">",
        "<div data-component=\"ChatBox\">",
        "<div data-component=\"RealAppThing\">",
        "<button data-state=\"sending\">",
        "<section data-pattern=\"empty\">",
        "// AC traceability: AC-1",
        "<p>clean</p>",
    ].join("\n");
    let err = evaluate_demo_leak_guard(&write_ev(&tmp, "src/chat.tsx", &content), &json!({})).unwrap_err();
    assert!(err.starts_with("demo leak guard: gallery/demo markup must not leak into app code"), "{err}");
    assert!(err.contains("S1 data-screen  <-  <main data-screen=\"s1\">"));
    assert!(err.contains("S2 data-component  <-  <div data-component=\"ChatBox\">"));
    assert!(!err.contains("RealAppThing"), "components not in the gallery are allowed");
    assert_eq!(err.matches("S3/S4 data-state|data-pattern").count(), 2);
    assert!(err.contains("S5 AC-traceability-comment"));
    assert!(err.contains("hooks.\"ek-demo-leak-guard\": false"));
}

#[test]
fn demo_leak_clean_content_passes() {
    let tmp = proto_project("leak-clean");
    let ev = write_ev(&tmp, "src/chat.tsx", "<div data-state=\"open\" className=\"x\"></div>");
    assert_eq!(evaluate_demo_leak_guard(&ev, &json!({})), Ok(()));
}

#[test]
fn integrity_skips_disabled_non_write_and_outside() {
    let tmp = TempDir::new("int-skip");
    let bad = "caf\u{c3}\u{a9}";
    let off = json!({"hooks": {"ek-write-integrity-guard": false}});
    assert_eq!(evaluate_write_integrity_guard(&write_ev(&tmp, "src/a.rs", bad), &off), Ok(None));
    let read = event(tmp.path(), "Read", json!({"file_path": tmp.abs("src/a.rs")}));
    assert_eq!(evaluate_write_integrity_guard(&read, &json!({})), Ok(None));
    let other = TempDir::new("int-other");
    let outside = event(tmp.path(), "Write", json!({"file_path": other.abs("a.rs"), "content": bad}));
    assert_eq!(evaluate_write_integrity_guard(&outside, &json!({})), Ok(None));
    assert_eq!(evaluate_write_integrity_guard(&write_ev(&tmp, "src/a.rs", "fn main() {}"), &json!({})), Ok(None));
}

#[test]
fn integrity_log_only_warns_and_enforce_blocks() {
    let tmp = TempDir::new("int-mode");
    let ev = write_ev(&tmp, "src/a.rs", "let s = \"caf\u{c3}\u{a9}\";");
    let warn = evaluate_write_integrity_guard(&ev, &json!({})).unwrap().expect("warning");
    assert!(warn.starts_with("write integrity guard: newly written lines look corrupted"), "{warn}");
    assert!(warn.contains("C2 mojibake"));
    assert!(warn.contains("context/, skills/, docs/, plans/, guide/, templates/*.tmpl, *.example"));
    let enforce = json!({"integrity": {"mode": "enforce"}});
    let err = evaluate_write_integrity_guard(&ev, &enforce).unwrap_err();
    assert!(err.contains("C2 mojibake"));
}

#[test]
fn integrity_detects_replacement_placeholder_duplicate_and_mixed_script() {
    let tmp = TempDir::new("int-rules");
    let content = [
        "broken \u{FFFD}\u{FFFD} text",
        "name = {{PROJECT_NAME}}",
        "a repeated line here",
        "a repeated line here",
        "a repeated line here",
        "plain english words with one \u{4e2d} hanzi sprinkled in among many latin letters",
    ].join("\n");
    let msg = evaluate_write_integrity_guard(&write_ev(&tmp, "src/a.txt", &content), &json!({})).unwrap().unwrap();
    assert!(msg.contains("C1 replacement-char"), "{msg}");
    assert!(msg.contains("C4 placeholder"));
    assert_eq!(msg.matches("C3 duplicate-block").count(), 1);
    assert!(msg.contains("C5 mixed-script"));
}

#[test]
fn integrity_placeholder_allowed_in_template_zones() {
    let tmp = TempDir::new("int-zone");
    let content = "title: {{PROJECT_NAME}} on {{DATE}}";
    for rel in ["docs/a.md", "context/x.md", "src/page.tmpl", "cfg.example", "src/my-template.txt"] {
        assert_eq!(evaluate_write_integrity_guard(&write_ev(&tmp, rel, content), &json!({})), Ok(None), "{rel}");
    }
}
