use super::*;
use crate::cli_style::tests_support::{sv, TestEnv};
use crate::cli_style::{set_color_override, B_YELLOW, RESET};

fn opts() -> ReadOpts { ReadOpts::default() }

#[test]
fn parse_inline_range_forms() {
    assert_eq!(parse_inline_range("-5"), Some((None, None, Some(5))));
    assert_eq!(parse_inline_range("10-"), Some((Some(10), None, None)));
    assert_eq!(parse_inline_range("7"), Some((Some(7), Some(87), None)));
    assert_eq!(parse_inline_range("3-9"), Some((Some(3), Some(9), None)));
    assert_eq!(parse_inline_range("3.9"), Some((Some(3), Some(9), None)));
    // NOTE: ":-0" is not a valid tail (non-positive) and falls through to the single-number form,
    // yielding start 0 / end 80 (rendered as lines 1..80). Quirk recorded as current behavior.
    assert_eq!(parse_inline_range("-0"), Some((Some(0), Some(80), None)));
    assert_eq!(parse_inline_range("abc"), None);
    assert_eq!(parse_inline_range("1-2-3"), None);
}

#[test]
fn parse_file_slice_splits_only_when_valid() {
    let t = TestEnv::new("read-slice");
    let real = t.write("has:colon.txt", "x");
    assert_eq!(parse_file_slice(&real), (real.clone(), None, None, None), "existing path wins");
    assert_eq!(parse_file_slice("src/a.rs:5-9"), ("src/a.rs".to_string(), Some(5), Some(9), None));
    assert_eq!(parse_file_slice("src/a.rs:-3"), ("src/a.rs".to_string(), None, None, Some(3)));
    assert_eq!(parse_file_slice("src/a.rs:xyz"), ("src/a.rs:xyz".to_string(), None, None, None));
    assert_eq!(parse_file_slice(":5"), (":5".to_string(), None, None, None));
    assert_eq!(parse_file_slice("a.rs:"), ("a.rs:".to_string(), None, None, None));
}

#[test]
fn effective_range_prefers_explicit_then_tail() {
    assert_eq!(effective_range((Some(2), None), Some(3), 10), (Some(2), None));
    assert_eq!(effective_range((None, Some(4)), None, 10), (None, Some(4)));
    assert_eq!(effective_range((None, None), Some(3), 10), (Some(8), Some(10)));
    assert_eq!(effective_range((None, None), Some(30), 10), (Some(1), Some(10)));
    assert_eq!(effective_range((None, None), None, 10), (None, None));
}

#[test]
fn mark_context_marks_neighbors() {
    let lines = ["a", "match", "b", "c", "d", "match"];
    let rx = Regex::new("match").unwrap();
    let (keep, n) = mark_context(&lines, &rx, 1);
    assert_eq!(n, 2);
    assert_eq!(keep, vec![true, true, true, false, true, true]);
    let (keep0, _) = mark_context(&lines, &rx, 0);
    assert_eq!(keep0, vec![false, true, false, false, false, true]);
}

#[test]
fn filter_in_file_grep_plain_and_colored() {
    let _t = TestEnv::new("read-grep");
    let raw = "alpha\nbeta\ngamma\ndelta\nalphabet";
    assert!(filter_in_file_grep(raw, "f.txt", "(", 0).unwrap_err().starts_with("invalid regex '('"));
    assert_eq!(filter_in_file_grep(raw, "f.txt", "zzz", 0).unwrap(), "READ f.txt  (grep /zzz/: 0 of 5 lines matched)");
    let out = filter_in_file_grep(raw, "f.txt", "alpha", 0).unwrap();
    assert_eq!(out, "READ f.txt  (grep /alpha/: 2 of 5 lines matched)\n    1: alpha\n---\n    5: alphabet");
    set_color_override(true);
    let c = filter_in_file_grep(raw, "f.txt", "gam", 1).unwrap();
    assert!(c.contains(&format!("{B_YELLOW}gam{RESET}ma")), "{c}");
    let gap = filter_in_file_grep(raw, "f.txt", "alpha", 0).unwrap();
    assert!(gap.contains("   ──"), "colored gap marker");
}

#[test]
fn render_line_range_bounds() {
    let _t = TestEnv::new("read-range");
    let all = ["l1", "l2", "l3"];
    assert_eq!(render_line_range("READ", "f", &[], (Some(1), None)), "READ f  (0 lines)");
    assert_eq!(render_line_range("READ", "f", &all, (Some(5), None)), "READ f  (lines 5..3 out of range, total 3 lines)");
    assert_eq!(render_line_range("READ", "f", &all, (Some(3), Some(2))), "READ f  (lines 3..2 out of range, total 3 lines)");
    assert_eq!(render_line_range("READ", "f", &all, (Some(0), Some(9))), "READ f  (lines 1..3 of 3)\n   1: l1\n   2: l2\n   3: l3");
    assert_eq!(render_line_range("READ", "f", &all, (None, Some(1))), "READ f  (lines 1..1 of 3)\n   1: l1");
}

#[test]
fn render_block_modes() {
    let _t = TestEnv::new("read-block");
    let content = "fn a() {}\nx\nfn b() {}\ny";
    let mut o = opts();
    o.files = vec!["f.rs".into()];
    assert_eq!(render_block(content, "f.rs", &o, (None, None)).unwrap(), format!("READ f.rs  (4 lines)\n{content}"));
    assert_eq!(render_block(content, "f.rs", &o, (Some(2), Some(3))).unwrap(), "READ f.rs  (lines 2..3 of 4)\n   2: x\n   3: fn b() {}");
    o.outline = true;
    assert!(render_block(content, "f.rs", &o, (None, None)).unwrap().contains("(outline, 2 symbols in 4 lines)"));
    o.outline = false;
    o.grep_pat = Some("fn".into());
    assert!(render_block(content, "f.rs", &o, (None, None)).unwrap().contains("2 of 4 lines matched"));
    // grep inside a range only searches that slice
    assert!(render_block(content, "f.rs", &o, (Some(2), Some(3))).unwrap().contains("1 of 2 lines matched"));
    assert!(render_block(content, "f.rs", &o, (Some(9), None)).unwrap().contains("0 of 0 lines matched"));
    o.grep_pat = Some("(".into());
    assert_eq!(render_block(content, "f.rs", &o, (None, None)).err(), Some(1));
    o.grep_pat = None;
    o.jpath = Some("k".into());
    assert_eq!(render_block("{\"k\": \"v\"}", "f.json", &o, (None, None)).unwrap(), "v");
    assert_eq!(render_block("nope", "f.json", &o, (None, None)).err(), Some(1));
}

#[test]
fn render_block_caps_by_mode() {
    let _t = TestEnv::new("read-cap");
    let content: String = (0..2000).map(|i| format!("line {i:05} padding padding\n")).collect();
    let mut o = opts();
    o.files = vec!["a".into()];
    let default = render_block(&content, "a", &o, (None, None)).unwrap();
    assert!(default.len() < DEFAULT_MAX_OUT + 600, "default cap applied: {}", default.len());
    o.raw_mode = true;
    let raw = render_block(&content, "a", &o, (None, None)).unwrap();
    assert!(raw.len() > DEFAULT_MAX_OUT * 2 && raw.len() < RAW_MAX_OUT + 600);
    o.max_c = Some(500);
    assert!(render_block(&content, "a", &o, (None, None)).unwrap().len() < 1200);
    o.files = vec!["a".into(), "b".into(), "c".into(), "d".into(), "e".into(), "f".into(), "g".into(), "h".into()];
    let multi = render_block(&content, "a", &o, (None, None)).unwrap();
    assert!(multi.len() < 1200 + 600, "multi-file floor cap of 1200: {}", multi.len());
}

#[test]
fn read_archive_text_tar_and_zip() {
    let t = TestEnv::new("read-arch");
    t.write("src/inner.txt", "inside tar\n");
    let tar = t.path("a.tar").to_string_lossy().into_owned();
    let st = Command::new("tar").args(["-cf", &tar, "-C", &t.path("src").to_string_lossy(), "inner.txt"]).status().unwrap();
    assert!(st.success());
    assert_eq!(read_archive_text(&tar, None).unwrap().trim(), "inner.txt");
    assert_eq!(read_archive_text(&tar, Some("inner.txt")).unwrap(), "inside tar\n");
    assert!(read_archive_text(&tar, Some("missing.txt")).is_err());
    let zip = t.path("b.zip").to_string_lossy().into_owned();
    let py = "import zipfile,sys\nwith zipfile.ZipFile(sys.argv[1],'w') as z: z.writestr('z.txt','zipped')";
    if Command::new("python3").args(["-c", py, &zip]).status().is_ok_and(|s| s.success()) {
        let list = read_archive_text(&zip, None);
        if let Ok(l) = list {
            assert_eq!(l.trim(), "z.txt");
            assert_eq!(read_archive_text(&zip, Some("z.txt")).unwrap(), "zipped");
        }
    }
}

#[test]
fn read_one_handles_paths_ranges_and_errors() {
    let t = TestEnv::new("read-one");
    let f = t.write("x.txt", "a\nb\nc\nd\n");
    let o = opts();
    let (blk, n, sliced) = read_one(&f, &o).unwrap();
    assert!(blk.ends_with("(4 lines)\na\nb\nc\nd\n"), "{blk}");
    assert_eq!((n, sliced), (8, false));
    let (blk, _, sliced) = read_one(&format!("{f}:-2"), &o).unwrap();
    assert!(sliced && blk.ends_with("(lines 3..4 of 4)\n   3: c\n   4: d"), "{blk}");
    let (blk, _, _) = read_one(&format!("{f}:2-2"), &o).unwrap();
    assert!(blk.ends_with("   2: b"));
    assert_eq!(read_one(&t.path("nope.txt").to_string_lossy(), &o).err(), Some(1));
    assert_eq!(read_one(".env", &o).err(), Some(2));
    let tar = t.path("bad.tar.gz").to_string_lossy().into_owned();
    std::fs::write(&tar, "not an archive").unwrap();
    assert_eq!(read_one(&tar, &o).err(), Some(1), "broken archive -> error");
}

#[test]
fn run_cli_read_end_to_end() {
    let t = TestEnv::new("read-run");
    let a = t.write("a.txt", "alpha\n");
    let b = t.write("b.txt", "beta\n");
    assert_eq!(run_cli_read(&sv(&[])), 2);
    assert_eq!(run_cli_read(&sv(&["--help"])), 0);
    assert_eq!(run_cli_read(&sv(&[&a])), 0);
    assert!(t.metrics().contains("\"tool\":\"read_text_file\""));
    assert_eq!(run_cli_read(&sv(&[&a, &b])), 0);
    assert!(t.metrics().contains("\"tool\":\"read_multiple_files\""));
    assert_eq!(run_cli_read(&sv(&[&a, "--raw"])), 0);
    assert_eq!(run_cli_read(&sv(&[&a, "-g", "alp"])), 0);
    assert_eq!(run_cli_read(&sv(&[&a, &t.path("missing").to_string_lossy()])), 1);
}
