use super::*;
use crate::tests::{hook_events, real_temp_dir, unique, EnvGuard, TempDir};

/// Per-process TMPDIR redirect target. Not inside a TempDir: code running concurrently
/// in other tests may create files here while TMPDIR is redirected, so only our own
/// tracking file is removed afterwards (plus the dir itself when it ends up empty).
struct TrackDir(PathBuf);
impl TrackDir {
    fn new() -> Self {
        let p = real_temp_dir().join(format!("ek-ut-{}-tmpdir", std::process::id()));
        fs::create_dir_all(&p).expect("create tmpdir");
        Self(p)
    }
}
impl Drop for TrackDir {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0.join("simplify-session.json"));
        let _ = fs::remove_dir(&self.0);
    }
}

/// Field order matters: cleanup runs before the guard releases TEST_ENV_LOCK.
struct Ctx {
    tmp: TrackDir,
    td: TempDir,
    _g: EnvGuard,
}

/// Hermetic env + TMPDIR redirected so the fixed simplify-session.json is private.
fn setup(tag: &str) -> Ctx {
    let td = TempDir::new(tag);
    let mut g = EnvGuard::new();
    let tmp = TrackDir::new();
    let _ = fs::remove_file(tmp.0.join("simplify-session.json"));
    g.hermetic(&td).set("TMPDIR", &tmp.0);
    Ctx { tmp, td, _g: g }
}

fn edit_event(tool: &str, input: Value) -> adapter::NormalizedEvent {
    adapter::normalize_event(&json!({"session_id": "s", "tool_name": tool, "tool_input": input}))
}

fn track(c: &Ctx) -> Value {
    serde_json::from_str(&fs::read_to_string(c.tmp.0.join("simplify-session.json")).expect("track file")).unwrap()
}

#[test]
fn fresh_simplify_session_shape() {
    assert_eq!(
        fresh_simplify_session(42.0),
        json!({"startTime": 42.0, "editCount": 0, "modifiedFiles": [], "lastReminder": 0.0, "simplifierRun": false})
    );
}

#[test]
fn post_edit_ignores_disabled_hook_and_non_edit_tools() {
    let c = setup("pe-skip");
    let ev = edit_event("Edit", json!({"file_path": "/a.rs"}));
    assert_eq!(evaluate_post_edit_reminder(&ev, &json!({"hooks": {"post-edit-simplify-reminder": false}})), None);
    assert_eq!(evaluate_post_edit_reminder(&edit_event("Read", json!({"file_path": "/a.rs"})), &json!({})), None);
    assert!(!c.tmp.0.join("simplify-session.json").exists(), "nothing tracked");
}

#[test]
fn post_edit_reminds_on_fifth_edit_then_cools_down() {
    let c = setup("pe-threshold");
    let cfg = json!({});
    let inputs = [
        ("Edit", json!({"file_path": "/a.rs"})),
        ("Write", json!({"path": "/b.rs"})),
        ("MultiEdit", json!({"file_path": "/a.rs"})),
        ("Edit", json!({})),
    ];
    for (tool, input) in inputs {
        assert_eq!(evaluate_post_edit_reminder(&edit_event(tool, input), &cfg), None);
    }
    let msg = evaluate_post_edit_reminder(&edit_event("Edit", json!({"file_path": "/c.rs"})), &cfg).expect("5th edit reminds");
    assert!(msg.starts_with("\n\n[Over-Engineering Review Reminder] You have modified 3 files in this session."), "{msg}");
    let st = track(&c);
    assert_eq!(st["editCount"], 5);
    assert_eq!(st["modifiedFiles"], json!(["/a.rs", "/b.rs", "/c.rs"]));
    assert!(st["lastReminder"].as_f64().unwrap() > 0.0);
    assert_eq!(evaluate_post_edit_reminder(&edit_event("Edit", json!({"file_path": "/c.rs"})), &cfg), None, "cooldown");
    assert_eq!(track(&c)["editCount"], 6);
}

#[test]
fn post_edit_respects_simplifier_run_and_resets_expired_or_corrupt_sessions() {
    let c = setup("pe-state");
    let cfg = json!({});
    let now = audit::now_sec_ms() * 1000.0;
    let ev = edit_event("Edit", json!({"file_path": "/z.rs"}));
    let path = c.tmp.0.join("simplify-session.json");
    fs::write(&path, json!({"startTime": now, "editCount": 10, "modifiedFiles": [], "lastReminder": 0.0, "simplifierRun": true}).to_string()).unwrap();
    assert_eq!(evaluate_post_edit_reminder(&ev, &cfg), None, "simplifier already ran");
    assert_eq!(track(&c)["editCount"], 11);
    fs::write(&path, json!({"startTime": now - SESSION_TTL_MS - 1000.0, "editCount": 10}).to_string()).unwrap();
    assert_eq!(evaluate_post_edit_reminder(&ev, &cfg), None);
    assert_eq!(track(&c)["editCount"], 1, "expired session restarts");
    fs::write(&path, "not json").unwrap();
    assert_eq!(evaluate_post_edit_reminder(&ev, &cfg), None);
    let st = track(&c);
    assert_eq!(st["editCount"], 1, "corrupt file restarts");
    assert_eq!(st["modifiedFiles"], json!(["/z.rs"]));
}

#[test]
fn run_post_edit_reminder_tracks_and_records() {
    let c = setup("pe-run");
    let td = &c.td;
    let sid = unique("pe-run");
    let payload = json!({"session_id": sid, "cwd": td.path().to_string_lossy(), "tool_name": "Write", "tool_input": {"file_path": "/w.rs"}});
    assert_eq!(run_post_edit_reminder(&payload, Instant::now()), 0);
    assert_eq!(track(&c)["editCount"], 1);
    let rows: Vec<Value> = hook_events(&td.join("metrics")).into_iter().filter(|r| r["session_id"] == sid).collect();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["hook"], "post_edit_simplify_reminder.py");
    assert_eq!(rows[0]["decision"], "allow");
}

fn router_payload(sid: &str, cwd: &Path, tool: &str, plan: &str) -> Value {
    json!({"session_id": sid, "cwd": cwd.to_string_lossy(), "tool_name": tool, "tool_input": {"plan": plan}})
}

const BIG_PLAN: &str = "Touch src/a.rs, SRC/A.RS, src/b.rs, web/c.tsx, lib/d.py, conf.yaml, README.md, logo.png and v1.2 too.";

fn router_rows(td: &TempDir, sid: &str) -> Vec<Value> {
    hook_events(&td.join("metrics")).into_iter().filter(|r| r["session_id"] == sid && r["hook"] == "ek_factory_router.py").collect()
}

#[test]
fn factory_router_allows_when_not_applicable() {
    let c = setup("router-allow");
    let td = &c.td;
    let sid = unique("router-allow");
    let t0 = Instant::now();
    // no ROADMAP yet
    assert_eq!(run_factory_router(&router_payload(&sid, td.path(), "ExitPlanMode", BIG_PLAN), t0), 0);
    td.write("context/ROADMAP.md", "# roadmap");
    assert_eq!(run_factory_router(&router_payload(&sid, td.path(), "Edit", BIG_PLAN), t0), 0, "other tool");
    assert_eq!(run_factory_router(&router_payload(&sid, td.path(), "ExitPlanMode", ""), t0), 0, "empty plan");
    assert_eq!(run_factory_router(&router_payload(&sid, td.path(), "ExitPlanMode", "edit a.rs b.rs c.rs d.rs e.rs"), t0), 0, "below threshold");
    let agy = json!({"conversationId": sid, "workspacePaths": [td.path().to_string_lossy()], "toolCall": {"name": "ExitPlanMode", "args": {"plan": BIG_PLAN}}});
    assert_eq!(run_factory_router(&agy, t0), 0, "antigravity is never routed");
    td.write(".ek.json", r#"{"hooks": {"ek-factory-router": false}}"#);
    assert_eq!(run_factory_router(&router_payload(&sid, td.path(), "ExitPlanMode", BIG_PLAN), t0), 0, "disabled");
    let rows = router_rows(td, &sid);
    assert_eq!(rows.len(), 6);
    assert!(rows.iter().all(|r| r["decision"] == "allow"));
}

#[test]
fn factory_router_blocks_factory_sized_plans() {
    let c = setup("router-block");
    let td = &c.td;
    let sid = unique("router-block");
    td.write("context/ROADMAP.md", "# roadmap");
    assert_eq!(run_factory_router(&router_payload(&sid, td.path(), "ExitPlanMode", BIG_PLAN), Instant::now()), 2);
    let rows = router_rows(td, &sid);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["decision"], "deny");
    let reason = rows[0]["reason"].as_str().unwrap();
    assert!(reason.contains("6 distinct files touched (threshold 6): conf.yaml, lib/d.py, readme.md, src/a.rs, src/b.rs, web/c.tsx"), "{reason}");
}

#[test]
fn factory_router_threshold_is_configurable() {
    let c = setup("router-min");
    let td = &c.td;
    let sid = unique("router-min");
    td.write("context/ROADMAP.md", "# roadmap");
    td.write(".ek.json", r#"{"factoryRouter": {"minFiles": 2}}"#);
    let t0 = Instant::now();
    assert_eq!(run_factory_router(&router_payload(&sid, td.path(), "ExitPlanMode", "only x.rs here"), t0), 0);
    assert_eq!(run_factory_router(&router_payload(&sid, td.path(), "ExitPlanMode", "x.rs and y.go"), t0), 2);
}

#[test]
fn semver_tuple_parses_strict_triples() {
    assert_eq!(semver_tuple("v1.2.3"), Some((1, 2, 3)));
    assert_eq!(semver_tuple("  0.10.0 "), Some((0, 10, 0)));
    for bad in ["", "v1.2", "1.2.3.4", "1.2.x", "V1.2.3", "v 1.2.3", "1.2.3-rc1"] {
        assert_eq!(semver_tuple(bad), None, "{bad:?}");
    }
}
