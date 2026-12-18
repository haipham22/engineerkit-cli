use super::*;
use serde_json::json;

#[test]
fn near_change_window() {
    let ops: Vec<Op> = vec![(' ', 1, "a"), (' ', 2, "b"), (' ', 3, "c"), (' ', 4, "d"), (' ', 5, "e"), ('+', 6, "f")];
    assert!(!near_change(&ops, 0), "5 away");
    assert!(!near_change(&ops, 1), "4 away");
    assert!(near_change(&ops, 2));
    assert!(near_change(&ops, 5));
}

#[test]
fn push_lcs_rows_context_gaps_and_overflow() {
    let mut ops: Vec<Op> = vec![('-', 1, "old")];
    ops.extend((0..10).map(|i| (' ', i + 2, "ctx")));
    ops.push(('+', 12, "new"));
    let mut rows = Vec::new();
    push_lcs_rows(&mut rows, &ops, 10);
    assert_eq!(rows, vec!["-old", " ctx", " ctx", " ctx", " ...", " ctx", " ctx", " ctx", "+new"]);
    let ops2: Vec<Op> = (0..5).map(|i| ('+', i, "x")).collect();
    let mut rows2 = Vec::new();
    push_lcs_rows(&mut rows2, &ops2, 2);
    assert_eq!(rows2, vec!["+x", "+x", "... (+3 more changed lines)"]);
    // leading context far from any change before the first change is skipped (no gap marker yet)
    let ops3: Vec<Op> = vec![(' ', 1, "a"), (' ', 2, "b"), (' ', 3, "c"), (' ', 4, "d"), (' ', 5, "e"), ('-', 6, "z")];
    let mut rows3 = Vec::new();
    push_lcs_rows(&mut rows3, &ops3, 5);
    assert_eq!(rows3, vec![" c", " d", " e", "-z"]);
}

#[test]
fn push_halves_budget() {
    let mut rows = Vec::new();
    push_halves(&mut rows, &["r1", "r2", "r3"], &["a1"], 4);
    assert_eq!(rows, vec!["-r1", "-r2", "... (+1 more removed)", "+a1"]);
    let mut rows = Vec::new();
    push_halves(&mut rows, &[], &["a1", "a2"], 1);
    assert_eq!(rows, vec!["+a1", "... (+1 more added)"]);
}

#[test]
fn build_unified_diff_cases() {
    assert_eq!(build_unified_diff("a\nb", "a\nb", 10), "");
    assert_eq!(build_unified_diff("1\n2\n3\n4\n5\nX\n6\n7\n8\n9", "1\n2\n3\n4\n5\nY\n6\n7\n8\n9", 10),
        "@@ -3,7 +3,7 @@\n 3\n 4\n 5\n-X\n+Y\n 6\n 7\n 8");
    assert_eq!(build_unified_diff("", "new", 10), "@@ -1,0 +1,1 @@\n+new");
    // huge hunks fall back to halves instead of LCS
    let before: String = (0..250).map(|i| format!("o{i}\n")).collect();
    let after: String = (0..250).map(|i| format!("n{i}\n")).collect();
    let d = build_unified_diff(&before, &after, 4);
    assert_eq!(d, "@@ -1,250 +1,250 @@\n-o0\n-o1\n... (+248 more removed)\n+n0\n+n1\n... (+248 more added)");
}

#[test]
fn build_all_lines_diff_caps() {
    assert_eq!(build_all_lines_diff("", '+', 3), "");
    assert_eq!(build_all_lines_diff("a\nb", '-', 3), "-a\n-b");
    assert_eq!(build_all_lines_diff("a\nb\nc", '+', 2), "+a\n+b\n... (+1 more lines)");
}

#[test]
fn render_entry_formats() {
    let full = json!({"verb": "Update", "path": "p.rs", "summary": "s", "body": "+x"});
    let empty = json!({"path": "p.rs", "summary": "s"});
    assert_eq!(render_entry(&full, true), "**Update** `p.rs` (s)\n```diff\n+x\n```");
    assert_eq!(render_entry(&empty, true), "**Update** `p.rs` (s)");
    assert_eq!(render_entry(&full, false), "Update(p.rs): s\n+x");
    assert_eq!(render_entry(&json!({"verb": "Delete", "body": 3}), false), "Delete(): ");
    let fenced = json!({"verb": "Write", "path": "r.md", "summary": "w", "body": "+```"});
    assert_eq!(render_entry(&fenced, true), "**Write** `r.md` (w)\n````diff\n+```\n````");
}
