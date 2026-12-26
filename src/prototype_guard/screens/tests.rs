use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Unique, self-cleaning temp dir (pid + tag + counter keeps parallel tests apart).
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("ek-pgs-test-{}-{tag}-{n}", std::process::id()));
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

fn map(tmp: &TempDir, json: &str) {
    tmp.write("prototype/screens-map.json", json);
}

#[test]
fn str_vec_and_rel_str_helpers() {
    let cfg = serde_json::json!({"a": ["x", 1, "y"], "b": "not-array"});
    assert_eq!(str_vec(&cfg, "a"), vec!["x", "y"]);
    assert!(str_vec(&cfg, "b").is_empty());
    assert!(str_vec(&cfg, "missing").is_empty());
    assert_eq!(rel_str(Path::new("/r/a/b"), Path::new("/r")).as_deref(), Some("a/b"));
    assert_eq!(rel_str(Path::new("/x/a"), Path::new("/r")), None);
}

#[test]
fn ui_target_preconditions() {
    let tmp = TempDir::new("target");
    let fp = tmp.abs("src/login.tsx");
    // no screens-map yet
    assert!(ui_target(tmp.path(), "Write", &fp).is_none());
    map(&tmp, "{bad json");
    assert!(ui_target(tmp.path(), "Write", &fp).is_none());
    map(&tmp, r#"{"uiDirs": []}"#);
    assert!(ui_target(tmp.path(), "Write", &fp).is_none(), "empty uiDirs disables the law");
    map(&tmp, r#"{"uiDirs": ["src/**"], "waive": ["src/login.*"]}"#);
    assert!(ui_target(tmp.path(), "Write", &fp).is_none(), "waived");
    map(&tmp, r#"{"uiDirs": ["app/**"]}"#);
    assert!(ui_target(tmp.path(), "Write", &fp).is_none(), "outside uiDirs");
    map(&tmp, r#"{"uiDirs": ["src/**"]}"#);
    let (rel, cfg) = ui_target(tmp.path(), "Write", &fp).expect("under law");
    assert_eq!(rel, "src/login.tsx");
    assert_eq!(cfg["uiDirs"][0], "src/**");
    assert!(ui_target(tmp.path(), "Edit", &fp).is_none());
    assert!(ui_target(tmp.path(), "Write", "").is_none());
    assert!(ui_target(tmp.path(), "Write", &tmp.abs("prototype/x.html")).is_none());
    assert!(ui_target(tmp.path(), "Write", &tmp.abs("src/doc.md")).is_none());
    let existing = tmp.write("src/existing.tsx", "x");
    assert!(ui_target(tmp.path(), "Write", &existing).is_none(), "only new files");
}

#[test]
fn gallery_dirs_skips_empty_and_missing() {
    let root = Path::new("/r");
    let cfg = serde_json::json!({"galleryScreens": "g/s", "galleryEmails": ""});
    assert_eq!(gallery_dirs(&cfg, root), vec![PathBuf::from("/r/g/s")]);
    assert!(gallery_dirs(&serde_json::json!({}), root).is_empty());
}

#[test]
fn find_screen_prefers_stem_match_then_s_id() {
    let tmp = TempDir::new("find");
    tmp.write("g/s1.html", "");
    tmp.write("g/login-form.html", "");
    let dirs = vec![tmp.path().join("g"), tmp.path().join("missing")];
    assert_eq!(find_screen(&dirs, "login", tmp.path()).as_deref(), Some("g/login-form.html"));
    assert_eq!(find_screen(&dirs, "dashboard", tmp.path()).as_deref(), Some("g/s1.html"));
    assert_eq!(find_screen(&dirs, "", tmp.path()).as_deref(), Some("g/s1.html"), "empty stem falls back to s<id>");
    assert_eq!(find_screen(&[tmp.path().join("missing")], "login", tmp.path()), None);
}

#[test]
fn missing_screen_error_hints() {
    let tmp = TempDir::new("hint");
    fs::create_dir_all(tmp.path().join("g/screens")).unwrap();
    let dirs = vec![tmp.path().join("g/screens"), tmp.path().join("g/emails")];
    let msg = missing_screen_error("src/a.tsx", "a", &dirs, tmp.path());
    assert!(msg.contains("src/a.tsx is new UI source but no gallery screen matches 'a'"));
    assert!(msg.contains("in g/screens."), "{msg}");
    let none = missing_screen_error("src/a.tsx", "a", &[tmp.path().join("nope")], tmp.path());
    assert!(none.contains("in prototype/gallery."), "{none}");
}

#[test]
fn new_ui_needs_screen_blocks_without_screen() {
    let tmp = TempDir::new("needs");
    map(&tmp, r#"{"uiDirs": ["src/**"], "galleryScreens": "prototype/gallery/screens"}"#);
    let err = new_ui_needs_screen(tmp.path(), "Write", &tmp.abs("src/pages/home.tsx")).unwrap_err();
    assert!(err.starts_with("prototype guard: blocked - new UI needs a gallery screen first"), "{err}");
    assert!(err.contains("'home'"));
}

#[test]
fn new_ui_needs_screen_approval_gate() {
    let tmp = TempDir::new("approval");
    map(&tmp, r#"{"uiDirs": ["src/**"], "galleryScreens": "prototype/gallery/screens", "requireApproval": true}"#);
    tmp.write("prototype/gallery/screens/home.html", "");
    let fp = tmp.abs("src/home.tsx");
    let err = new_ui_needs_screen(tmp.path(), "Write", &fp).unwrap_err();
    assert!(err.contains("prototype/APPROVED.md is missing."), "{err}");
    // a scaffolded PENDING sheet is not a sign-off
    tmp.write("prototype/APPROVED.md", "# approval\n\nStatus: PENDING\n");
    let err = new_ui_needs_screen(tmp.path(), "Write", &fp).unwrap_err();
    assert!(err.contains("prototype/APPROVED.md is pending."), "{err}");
    tmp.write("prototype/APPROVED.md", "Status: APPROVED\nApproved screens: home\nDate: 2026-12-26\n");
    let nudge = new_ui_needs_screen(tmp.path(), "Write", &fp).unwrap().expect("nudge");
    assert!(nudge.contains("gallery screen prototype/gallery/screens/home.html"), "{nudge}");
    // legacy sheets were only ever hand-written at sign-off time
    tmp.write("prototype/APPROVED.md", "approved s1 2026-12-18");
    assert!(new_ui_needs_screen(tmp.path(), "Write", &fp).unwrap().is_some());
}

#[test]
fn only_an_approved_status_passes() {
    let tmp = TempDir::new("approval-status");
    for (text, expected) in [
        ("Status: REJECTED", Some("pending")), ("Status: DRAFT", Some("pending")), ("Status:", Some("pending")),
        ("Status: NOT APPROVED", Some("pending")), ("Status:\nApproved screens: s1", Some("pending")),
        ("**Status:** PENDING", Some("pending")), ("- Status: PENDING", Some("pending")), ("## Status: pending", Some("pending")),
        ("**Status:** APPROVED", None), ("**Status: APPROVED**", None), ("status: approved by owner", None),
    ] {
        tmp.write("prototype/APPROVED.md", &format!("# approval\n\n{text}\n"));
        assert_eq!(unapproved_state(tmp.path()), expected, "{text}");
    }
}

#[test]
fn approval_gate_defaults_on_and_opts_out() {
    let tmp = TempDir::new("approval-default");
    map(&tmp, r#"{"uiDirs": ["src/**"], "galleryScreens": "prototype/gallery/screens"}"#);
    tmp.write("prototype/gallery/screens/home.html", "");
    let fp = tmp.abs("src/home.tsx");
    assert!(new_ui_needs_screen(tmp.path(), "Write", &fp).unwrap_err().contains("prototype not approved yet"));
    map(&tmp, r#"{"uiDirs": ["src/**"], "galleryScreens": "prototype/gallery/screens", "requireApproval": false}"#);
    assert!(new_ui_needs_screen(tmp.path(), "Write", &fp).unwrap().is_some());
}

#[test]
fn new_ui_needs_screen_not_applicable() {
    let tmp = TempDir::new("na");
    assert_eq!(new_ui_needs_screen(tmp.path(), "Write", &tmp.abs("src/a.tsx")), Ok(None));
}
