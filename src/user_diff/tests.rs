use super::*;
use crate::cli_style::set_diff_override;
use crate::cli_style::tests_support::TestEnv;
use std::path::Path;

fn ev(runtime: Runtime, session: &str, cwd: &Path) -> NormalizedEvent {
    NormalizedEvent {
        runtime, hook_event: "Stop".into(), session_id: session.into(), transcript_path: String::new(), cwd: cwd.to_path_buf(),
        plugin_root: PathBuf::new(), artifact_dir: String::new(), invocation_num: None, tool_name: String::new(),
        tool_input: Value::Null, raw_args: Value::Null,
    }
}

#[test]
fn env_truthy_values() {
    let mut t = TestEnv::new("ud-truthy");
    for (v, want) in [("1", true), (" TRUE ", true), ("yes", true), ("on", true), ("0", false), ("no", false), ("", false)] {
        t.set("EK_UD_TEST_FLAG", v);
        assert_eq!(env_truthy("EK_UD_TEST_FLAG"), want, "{v:?}");
    }
    t.remove("EK_UD_TEST_FLAG");
    assert!(!env_truthy("EK_UD_TEST_FLAG"));
}

#[test]
fn sanitize_key_and_hash() {
    assert_eq!(sanitize_key("abc-DEF_1"), "abc-DEF_1");
    assert_eq!(sanitize_key("a/b c..d"), "a_b_c_d");
    assert_eq!(sanitize_key("é!x"), "_x");
    assert_eq!(sanitize_key(&"z".repeat(100)).len(), 64);
    assert_eq!(fnv1a_hex(""), "cbf29ce484222325");
    assert_ne!(fnv1a_hex("/a"), fnv1a_hex("/b"));
}

#[test]
fn queue_path_uses_override_or_temp_dir() {
    let mut t = TestEnv::new("ud-qpath");
    assert_eq!(queue_path_for("k/1"), t.path("queue").join("ek-udiff-k_1.jsonl"));
    t.set("EK_DIFF_QUEUE_DIR", "");
    let p = queue_path_for("k");
    assert_eq!(p.file_name().unwrap(), "ek-udiff-k.jsonl");
    let td = env::temp_dir();
    if !td.to_string_lossy().contains("/oacp-") { assert_eq!(p.parent().unwrap(), td.as_path()); }
}

#[test]
fn active_queue_key_sources() {
    let mut t = TestEnv::new("ud-key");
    assert_eq!(active_queue_key(), None, "no session markers");
    assert!(!is_queue_active());
    t.set("EK_SESSION_ID", "  sess/3 ");
    assert_eq!(active_queue_key().as_deref(), Some("sess_3"));
    t.set("CLAUDE_SESSION_ID", "   ");
    assert_eq!(active_queue_key().as_deref(), Some("sess_3"), "blank vars are skipped");
    t.set("ANTIGRAVITY_CONVERSATION_ID", "agy");
    assert_eq!(active_queue_key().as_deref(), Some("agy"), "antigravity id wins");
    t.set("EK_NO_USER_DIFF", "1");
    assert_eq!(active_queue_key(), None);
    t.remove("EK_NO_USER_DIFF");
    set_diff_override(true);
    assert_eq!(active_queue_key(), None, "inline diff display disables the queue");
    set_diff_override(false);
    t.remove("ANTIGRAVITY_CONVERSATION_ID");
    t.remove("EK_SESSION_ID");
    t.remove("CLAUDE_SESSION_ID");
    t.set("CLAUDECODE", "1");
    let root = t.root().to_path_buf();
    t.chdir(&root);
    let canon = fs::canonicalize(&root).unwrap();
    assert_eq!(active_queue_key(), Some(format!("cwd-{}", fnv1a_hex(&canon.to_string_lossy()))));
    t.remove("CLAUDECODE");
    t.set("CLAUDE_CODE_ENTRYPOINT", "cli");
    assert!(is_queue_active());
}

#[test]
fn plain_stat_pluralizes() {
    assert_eq!(plain_stat(1, 1), "Added 1 line, removed 1 line");
    assert_eq!(plain_stat(2, 2), "Added 2 lines, removed 2 lines");
    assert_eq!(plain_stat(1, 0), "Added 1 line");
    assert_eq!(plain_stat(3, 0), "Added 3 lines");
    assert_eq!(plain_stat(0, 1), "Removed 1 line");
    assert_eq!(plain_stat(0, 2), "Removed 2 lines");
    assert_eq!(plain_stat(0, 0), "No line changes");
}

#[test]
fn record_functions_noop_without_session() {
    let t = TestEnv::new("ud-noop");
    record_edit_diff("Update", "a", "s", "x", "y");
    record_new_file_diff("a", "s", "x");
    record_delete_diff("a", "s", Some("x"));
    assert_eq!(t.queue(), "");
}

#[test]
fn record_and_flush_roundtrip_plain() {
    let mut t = TestEnv::new("ud-flush");
    t.set("CLAUDE_SESSION_ID", "flush-sess");
    record_edit_diff("Update", "f.rs", "Added 1 line", "a\n", "a\nb\n");
    record_edit_diff("Update", "same.rs", "none", "same", "same");
    record_new_file_diff("n.rs", "Wrote 1 line", "hello");
    record_delete_diff("d.rs", "Removed", None);
    let rows: Vec<Value> = t.queue().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(rows.len(), 3, "unchanged edit is not queued");
    assert_eq!(rows[0]["verb"], "Update");
    assert_eq!(rows[2]["body"], "");
    let e = ev(Runtime::Claude, "flush-sess", t.root());
    let cfg = json!({});
    let out = flush_user_diffs(&e, &cfg).expect("entries");
    assert_eq!(out, "Update(f.rs): Added 1 line\n@@ -1,1 +1,2 @@\n a\n+b\n\nWrite(n.rs): Wrote 1 line\n+hello\n\nDelete(d.rs): Removed");
    assert_eq!(flush_user_diffs(&e, &cfg), None, "queue consumed");
    assert_eq!(t.queue(), "");
}

#[test]
fn flush_respects_disable_switches_and_markdown() {
    let mut t = TestEnv::new("ud-flush2");
    t.set("CLAUDE_SESSION_ID", "md-sess");
    record_new_file_diff("n.md", "Wrote", "```code```");
    let e = ev(Runtime::Antigravity, "md-sess", t.root());
    assert_eq!(flush_user_diffs(&e, &json!({"hooks": {"user-diff": false}})), None);
    t.set("EK_NO_USER_DIFF", "true");
    assert_eq!(flush_user_diffs(&e, &json!({})), None);
    t.remove("EK_NO_USER_DIFF");
    assert_eq!(flush_user_diffs(&e, &json!({})).unwrap(), "**Write** `n.md` (Wrote)\n````diff\n+```code```\n````");
}

#[test]
fn flush_caps_files_and_reports_remainder() {
    let mut t = TestEnv::new("ud-flush3");
    t.set("CLAUDE_SESSION_ID", "cap-sess");
    for i in 0..8 { record_delete_diff(&format!("f{i}"), "gone", None); }
    let out = flush_user_diffs(&ev(Runtime::Claude, "cap-sess", t.root()), &json!({})).unwrap();
    assert_eq!(out.matches("Delete(").count(), MAX_FILES_PER_FLUSH);
    assert!(out.ends_with("... (+2 more file changes)"));
    for i in 0..7 { record_delete_diff(&format!("g{i}"), "gone", None); }
    let out = flush_user_diffs(&ev(Runtime::Claude, "cap-sess", t.root()), &json!({})).unwrap();
    assert!(out.ends_with("... (+1 more file change)"));
}

#[test]
fn pop_queue_filters_stale_and_bad_rows() {
    let t = TestEnv::new("ud-ttl");
    assert!(pop_queue_file("").is_empty());
    assert!(pop_queue_file("absent").is_empty());
    let now = audit::now_sec_ms();
    let body = format!("{}\n{}\nnot json\n{}\n", json!({"ts": now, "verb": "A"}), json!({"ts": now - ENTRY_TTL_SECS - 10.0, "verb": "Old"}), json!({"verb": "NoTs"}));
    fs::write(t.path("queue").join("ek-udiff-ttl.jsonl"), body).unwrap();
    let rows = pop_queue_file("ttl");
    let verbs: Vec<&str> = rows.iter().map(|r| r["verb"].as_str().unwrap()).collect();
    assert_eq!(verbs, vec!["A", "NoTs"]);
    assert!(!t.path("queue").join("ek-udiff-ttl.jsonl").exists());
}

#[test]
fn pop_session_entries_falls_back_to_cwd_key_for_claude() {
    let mut t = TestEnv::new("ud-cwd");
    t.set("CLAUDECODE", "1");
    let root = t.root().to_path_buf();
    t.chdir(&root);
    record_delete_diff("x", "gone", None);
    let agy = pop_session_entries(&ev(Runtime::Antigravity, "", &root));
    assert!(agy.is_empty(), "antigravity never uses the cwd fallback");
    let rows = pop_session_entries(&ev(Runtime::Claude, "unknown-session", &root));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["path"], "x");
}

#[test]
fn user_markdown_step_shape() {
    assert_eq!(user_markdown_step("**hi**"), json!({"systemMessage": {"systemMessage": "", "metadata": {"user_markdown": "**hi**"}}}));
}
