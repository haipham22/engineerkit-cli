use super::*;
use crate::cli_style::tests_support::{strip_ansi, unique_dir, TestEnv};
use crate::cli_style::{set_color_override, set_diff_override};
use std::fs;

#[test]
fn clean_rel_path_relativizes_against_cwd() {
    let mut t = TestEnv::new("diff-rel");
    let root = fs::canonicalize(t.root()).unwrap();
    t.write("sub/a.txt", "x");
    t.chdir(&root);
    assert_eq!(clean_rel_path(&root.join("sub/a.txt").to_string_lossy()), "sub/a.txt");
    assert_eq!(clean_rel_path("./sub/a.txt"), "sub/a.txt");
    // missing leaf: parent canonicalized + file name re-joined
    assert_eq!(clean_rel_path("sub/missing.txt"), "sub/missing.txt");
    // missing leaf whose parent is "" cannot be canonicalized -> raw fallback
    assert_eq!(clean_rel_path("./nofile.txt"), "nofile.txt");
    // cwd itself yields an empty relative path -> raw fallback
    assert_eq!(clean_rel_path(&root.to_string_lossy()), root.to_string_lossy());
    // outside cwd -> raw (with ./ trimmed and backslashes normalized)
    let other = unique_dir("diff-rel-other");
    let outside = other.join("o.txt");
    fs::write(&outside, "o").unwrap();
    assert_eq!(clean_rel_path(&outside.to_string_lossy()), outside.to_string_lossy());
    assert_eq!(clean_rel_path("./x\\y-missing-dir/z"), "x/y-missing-dir/z");
    let _ = fs::remove_dir_all(other);
}

#[test]
fn clip_chars_expands_tabs_and_truncates() {
    assert_eq!(clip_chars("a\tb\r", 20), ("a    b".to_string(), 6));
    assert_eq!(clip_chars("abcdefghij", 8), ("abcde...".to_string(), 8));
    assert_eq!(clip_chars("ééééé", 5), ("ééééé".to_string(), 5));
    assert_eq!(clip_chars("abcdef", 2), ("...".to_string(), 2));
}

#[test]
fn claude_header_plain_and_colored() {
    let _t = TestEnv::new("diff-hdr");
    assert_eq!(claude_header(DOT_GREEN, "Update", "rel/file.rs", "sum"), "Update(rel/file.rs): sum");
    set_color_override(true);
    let h = claude_header(DOT_RED, "Delete", "f.rs", "gone");
    assert_eq!(h, format!("{DOT_RED}●{RESET} {BOLD}Delete{RESET}(\x1b[4mf.rs\x1b[24m)\n  {DIM}⎿{RESET}  gone"));
}

#[test]
fn claude_stat_pluralizes() {
    let _t = TestEnv::new("diff-stat");
    assert_eq!(claude_stat(1, 1), "Added 1 line, removed 1 line");
    assert_eq!(claude_stat(2, 3), "Added 2 lines, removed 3 lines");
    assert_eq!(claude_stat(1, 0), "Added 1 line");
    assert_eq!(claude_stat(4, 0), "Added 4 lines");
    assert_eq!(claude_stat(0, 1), "Removed 1 line");
    assert_eq!(claude_stat(0, 5), "Removed 5 lines");
    assert_eq!(claude_stat(0, 0), "No line changes");
    set_color_override(true);
    assert_eq!(claude_stat(0, 0), format!("{DIM}No line changes{RESET}"));
    assert_eq!(strip_ansi(&claude_stat(2, 1)), "Added 2 lines, removed 1 line");
}

#[test]
fn common_affix_counts_non_overlapping() {
    assert_eq!(common_affix(&[1, 2, 3], &[1, 2, 3]), (3, 0));
    assert_eq!(common_affix(&[1, 2, 9, 3], &[1, 2, 3]), (2, 1));
    assert_eq!(common_affix(&[1, 1], &[1, 1, 1]), (2, 0));
    assert_eq!(common_affix::<i32>(&[], &[1]), (0, 0));
    assert_eq!(common_affix(&['a', 'b'], &['c', 'b']), (0, 1));
}

#[test]
fn lcs_ops_produces_minimal_edit_script() {
    let ops = lcs_ops(&["a", "b", "c"], &["a", "x", "c", "d"], 10, 20);
    assert_eq!(ops, vec![(' ', 21, "a"), ('-', 12, "b"), ('+', 22, "x"), (' ', 23, "c"), ('+', 24, "d")]);
    assert_eq!(lcs_ops(&["only"], &[], 0, 0), vec![('-', 1, "only")]);
    assert_eq!(lcs_ops(&[], &["new"], 0, 0), vec![('+', 1, "new")]);
    assert!(lcs_ops(&[], &[], 0, 0).is_empty());
}

#[test]
fn render_all_lines_respects_diff_flag_and_cap() {
    let _t = TestEnv::new("diff-all");
    assert_eq!(render_all_lines("a\nb", '+', 5), "", "diff display off -> empty");
    set_diff_override(true);
    assert_eq!(render_all_lines("", '+', 5), "");
    assert_eq!(render_all_lines("a\n\tb", '-', 5), "     1 - a\n     2 -     b");
    assert_eq!(render_all_lines("a\nb\nc\nd", '+', 2), "     1 + a\n     2 + b\n       ... (+2 more lines)");
}

#[test]
fn fmt_diff_row_plain_context_and_signs() {
    let _t = TestEnv::new("diff-row");
    assert_eq!(fmt_diff_row(3, ' ', "ctx", None), "     3   ctx");
    assert_eq!(fmt_diff_row(12, '+', "add", Some("ignored")), "    12 + add");
}

#[test]
fn fmt_diff_row_colored_rows() {
    let _t = TestEnv::new("diff-row-c");
    set_color_override(true);
    let ctx = fmt_diff_row(1, ' ', "let x = 1;", None);
    assert!(ctx.starts_with(CTX_GUT_FG) && ctx.ends_with(RESET));
    assert_eq!(strip_ansi(&ctx), "     1   let x = 1;");
    let add = fmt_diff_row(2, '+', "let y = 2;", None);
    assert!(add.starts_with(&format!("{ADD_BG}{ADD_GUT_FG}")));
    let plain = strip_ansi(&add);
    assert_eq!(plain.len(), ROW_COLS, "row padded to full width");
    assert!(plain.starts_with("     2 + let y = 2;"));
    let rem = fmt_diff_row(3, '-', "let y = 3;", Some("let y = 4;"));
    assert!(rem.starts_with(&format!("{REM_BG}{REM_GUT_FG}")));
    assert!(rem.contains(REM_WRD_BG), "word-level highlight for differing middle");
    assert!(strip_ansi(&rem).starts_with("     3 - let y = 3;"));
}

#[test]
fn render_code_with_peer_branches() {
    let _t = TestEnv::new("diff-peer");
    assert_eq!(render_code_with_peer("abc", Some("abd"), ADD_BG, ADD_WRD_BG), "abc", "no color -> verbatim");
    set_color_override(true);
    // identical -> pre covers everything -> no word highlight
    assert!(!render_code_with_peer("same", Some("same"), ADD_BG, ADD_WRD_BG).contains(ADD_WRD_BG));
    // nothing shared -> no word highlight
    assert!(!render_code_with_peer("abc", Some("xyz"), ADD_BG, ADD_WRD_BG).contains(ADD_WRD_BG));
    // no peer -> plain highlight
    assert_eq!(strip_ansi(&render_code_with_peer("q", None, ADD_BG, ADD_WRD_BG)), "q");
    let w = render_code_with_peer("foo(1)", Some("foo(22)"), ADD_BG, ADD_WRD_BG);
    assert!(w.contains(ADD_WRD_BG) && w.contains(ADD_BG));
    assert_eq!(strip_ansi(&w), "foo(1)");
}
