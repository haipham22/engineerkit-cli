use super::*;
use serde_json::json;
use std::path::PathBuf;

fn ev_in(cwd: PathBuf) -> NormalizedEvent {
    let mut ev = adapter::normalize_event(&json!({"hook_event_name": "PostToolUse", "tool_name": "Grep"}));
    ev.cwd = cwd;
    ev
}

#[test]
fn match_rows_skips_context_lines() {
    let rows = match_rows("a.py:3:hit\na.py-4-ctx\nsub/b.ts:10:  x\nnot a match\n");
    assert_eq!(rows.get("a.py"), Some(&vec![2]));
    assert_eq!(rows.get("sub/b.ts"), Some(&vec![9]));
    assert_eq!(rows.len(), 2);
}

#[test]
fn annotates_native_grep_with_overloads_apart() {
    let dir = std::env::temp_dir().join(format!("ek-grep-scope-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("api.py"), "class Api:\n    def get(self):\n        return 1\n\n    def get(self, a):\n        return a\n").unwrap();
    let payload = json!({"tool_name": "Grep", "tool_response": {"mode": "content", "content": "api.py:3:        return 1\napi.py:6:        return a"}});
    let ctx = annotate_grep(&payload, &ev_in(dir.clone()), &json!({})).expect("annotated");
    assert!(ctx.contains("  ↳ api.py:2-3 Api/get ← 3\n  ↳ api.py:5-6 Api/get ← 6"), "{ctx}");
    assert!(annotate_grep(&payload, &ev_in(dir.clone()), &json!({"hooks": {"grep-scope": false}})).is_none());
    let files_only = json!({"tool_name": "Grep", "tool_response": {"mode": "files_with_matches", "filenames": ["api.py"]}});
    assert!(annotate_grep(&files_only, &ev_in(dir.clone()), &json!({})).is_none());
    let _ = fs::remove_dir_all(dir);
}
