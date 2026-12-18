use super::*;
use crate::tests::{hook_events, unique, EnvGuard, TempDir};

struct SessionFile(PathBuf);
impl Drop for SessionFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn claude_payload(sid: &str, cwd: &Path) -> Value {
    json!({"session_id": sid, "cwd": cwd.to_string_lossy(), "transcript_path": "/dev/null"})
}

fn agy_payload(sid: &str, cwd: &Path, inv: i64, art: &Path) -> Value {
    json!({"conversationId": sid, "workspacePaths": [cwd.to_string_lossy()], "invocationNum": inv, "artifactDirectoryPath": art.to_string_lossy()})
}

fn decisions(td: &TempDir, sid: &str, hook: &str) -> Vec<String> {
    hook_events(&td.join("metrics"))
        .into_iter()
        .filter(|r| r["session_id"] == sid && r["hook"] == hook)
        .map(|r| r["decision"].as_str().unwrap_or("").to_string())
        .collect()
}

#[test]
fn compute_text_gates_on_payload_config_and_invocation() {
    let td = TempDir::new("compute-gates");
    let mut g = EnvGuard::new();
    g.hermetic(&td);
    let sid = unique("compute-gates");
    let _sf = SessionFile(session_state_path(&sid));
    let payload = claude_payload(&sid, td.path());
    let ev = adapter::normalize_event(&payload);
    let on = json!({});
    assert_eq!(compute_dev_rules_text(&Value::Null, &ev, &on), "");
    assert_eq!(compute_dev_rules_text(&payload, &ev, &json!({"hooks": {"dev-rules-reminder": false}})), "");
    let agy = adapter::normalize_event(&agy_payload(&sid, td.path(), 3, &td.join("art")));
    assert_eq!(compute_dev_rules_text(&payload, &agy, &on), "", "antigravity only injects on invocation 0");
}

#[test]
fn compute_text_injects_once_per_scope() {
    let td = TempDir::new("compute-once");
    let mut g = EnvGuard::new();
    g.hermetic(&td);
    let sid = unique("compute-once");
    let _sf = SessionFile(session_state_path(&sid));
    let payload = claude_payload(&sid, td.path());
    let ev = adapter::normalize_event(&payload);
    let text = compute_dev_rules_text(&payload, &ev, &json!({}));
    assert!(text.contains("## Session"));
    assert!(text.contains(&format!("- CWD: {}", td.path().to_string_lossy())));
    assert_eq!(compute_dev_rules_text(&payload, &ev, &json!({})), "", "same scope suppressed");
}

#[test]
fn compute_text_allows_antigravity_first_invocation() {
    let td = TempDir::new("compute-agy");
    let mut g = EnvGuard::new();
    g.hermetic(&td);
    let sid = unique("compute-agy");
    let _sf = SessionFile(session_state_path(&sid));
    let payload = agy_payload(&sid, td.path(), 0, &td.join("art"));
    let ev = adapter::normalize_event(&payload);
    assert!(compute_dev_rules_text(&payload, &ev, &json!({})).contains("## Rules"));
}

#[test]
fn run_dev_rules_reminder_records_inject_then_noop() {
    let td = TempDir::new("run-reminder");
    let mut g = EnvGuard::new();
    g.hermetic(&td);
    assert_eq!(run_dev_rules_reminder(&Value::Null, Instant::now()), 0);
    assert!(hook_events(&td.join("metrics")).is_empty(), "null payload records nothing");
    let sid = unique("run-reminder");
    let _sf = SessionFile(session_state_path(&sid));
    let payload = claude_payload(&sid, td.path());
    assert_eq!(run_dev_rules_reminder(&payload, Instant::now()), 0);
    assert_eq!(run_dev_rules_reminder(&payload, Instant::now()), 0);
    assert_eq!(decisions(&td, &sid, "dev_rules_reminder.py"), ["inject", "noop"]);
}

#[test]
fn pre_invocation_delegates_for_claude() {
    let td = TempDir::new("preinv-claude");
    let mut g = EnvGuard::new();
    g.hermetic(&td);
    let sid = unique("preinv-claude");
    let _sf = SessionFile(session_state_path(&sid));
    assert_eq!(run_pre_invocation(&claude_payload(&sid, td.path()), Instant::now()), 0);
    assert_eq!(decisions(&td, &sid, "dev_rules_reminder.py"), ["inject"]);
    assert!(decisions(&td, &sid, "pre-invocation").is_empty());
}

#[test]
fn pre_invocation_antigravity_injects_rules_and_flushes_notices() {
    let td = TempDir::new("preinv-agy");
    let mut g = EnvGuard::new();
    g.hermetic(&td);
    let sid = unique("preinv-agy");
    let _sf = SessionFile(session_state_path(&sid));
    let art = td.mkdir("art");
    let first = agy_payload(&sid, td.path(), 0, &art);
    let ev = adapter::normalize_event(&first);
    assert!(notice_flush::queue_notice(&ev, "queued notice"));
    assert_eq!(run_pre_invocation(&first, Instant::now()), 0);
    assert!(notice_flush::flush_notices_vec(&ev).is_empty(), "notices consumed");
    // later turns: no rules (invocation != 0), periodic turn 12 has no pilot session -> nothing
    assert_eq!(run_pre_invocation(&agy_payload(&sid, td.path(), 5, &art), Instant::now()), 0);
    assert_eq!(run_pre_invocation(&agy_payload(&sid, td.path(), 12, &art), Instant::now()), 0);
    assert_eq!(decisions(&td, &sid, "pre-invocation"), ["inject", "noop", "noop"]);
}

#[test]
fn pre_invocation_antigravity_notice_only_turn_injects() {
    let td = TempDir::new("preinv-notice");
    let mut g = EnvGuard::new();
    g.hermetic(&td);
    let sid = unique("preinv-notice");
    let _sf = SessionFile(session_state_path(&sid));
    let art = td.mkdir("art");
    let payload = agy_payload(&sid, td.path(), 4, &art);
    let ev = adapter::normalize_event(&payload);
    assert!(notice_flush::queue_notice(&ev, "only notice"));
    assert_eq!(run_pre_invocation(&payload, Instant::now()), 0);
    assert_eq!(decisions(&td, &sid, "pre-invocation"), ["inject"]);
}
