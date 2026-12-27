use super::*;
use crate::cli_style::set_diff_override;
use crate::cli_style::tests_support::TestEnv;
use serde_json::Value;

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
fn record_functions_queue_one_row_per_change() {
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
    assert_eq!(rows[0]["summary"], "Added 1 line");
    assert_eq!(rows[0]["body"], "@@ -1,1 +1,2 @@\n a\n+b");
    assert_eq!(rows[1], json!({"ts": rows[1]["ts"], "verb": "Write", "path": "n.rs", "summary": "Wrote 1 line", "body": "+hello"}));
    assert!(rows[1]["ts"].as_f64().is_some_and(|ts| ts > 0.0));
}
