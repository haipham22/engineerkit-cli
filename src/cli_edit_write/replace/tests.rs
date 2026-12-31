use super::*;
use crate::cli_style::set_color_override;
use crate::cli_style::tests_support::{strip_ansi, sv, TestEnv};

#[test]
fn parse_args_positionals_and_flags() {
    let _t = TestEnv::new("rep-args");
    let a = parse_args(&sv(&["pat", "rep", "d1", "-g", "*.rs", "-E", "--dry-run", "--no-color", "d2", "--zz"])).unwrap_or_else(|c| panic!("{c}"));
    assert_eq!((a.pat.as_deref(), a.rep.as_deref()), (Some("pat"), Some("rep")));
    assert_eq!(a.paths, vec!["d1", "d2"]);
    assert_eq!(a.glob.as_deref(), Some("*.rs"));
    assert!(a.use_rx && a.dry_run);
    let a = parse_args(&sv(&["--regex", "--glob", "x"])).unwrap_or_else(|c| panic!("{c}"));
    assert!(a.use_rx && a.pat.is_none());
    assert_eq!(parse_args(&sv(&["--help"])).err(), Some(0));
}

#[test]
fn build_regex_literal_and_regex() {
    let _t = TestEnv::new("rep-rx");
    assert!(build_regex("a.b", false).unwrap().is_match("a.b"));
    assert!(!build_regex("a.b", false).unwrap().is_match("axb"));
    assert!(build_regex("a.b", true).unwrap().is_match("axb"));
    assert_eq!(build_regex("(", true).err(), Some(1));
}

#[test]
fn collect_targets_filters() {
    let t = TestEnv::new("rep-collect");
    t.write("a.rs", "x");
    t.write("b.txt", "x");
    t.write("img.png", "x");
    t.write(".env", "SECRET=x");
    t.write("node_modules/m.rs", "x");
    t.write("sub/c.rs", "x");
    let base = t.root();
    let mut all = Vec::new();
    collect_targets(base, base, None, &mut all, &mut Vec::new());
    let mut names: Vec<String> = all.iter().map(|p| p.strip_prefix(base).unwrap().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, vec!["a.rs", "b.txt", "sub/c.rs"]);
    let rx = Glob::new("sub/*.rs").unwrap();
    let mut only = Vec::new();
    collect_targets(base, base, Some(&rx), &mut only, &mut Vec::new());
    assert_eq!(only, vec![base.join("sub/c.rs")], "glob matched against relative path");
    let single = base.join("b.txt");
    let mut one = Vec::new();
    collect_targets(&single, &single, Some(&rx), &mut one, &mut Vec::new());
    assert_eq!(one, vec![single.clone()], "explicit file is always included");
    let mut none = Vec::new();
    collect_targets(&base.join("missing"), base, None, &mut none, &mut Vec::new());
    assert!(none.is_empty());
    assert!(!is_candidate_file(&base.join("sub"), "sub", None), "directories are not candidates");
}

#[test]
fn replace_in_file_dry_and_real() {
    let mut t = TestEnv::new("rep-file");
    t.set("CLAUDE_SESSION_ID", "rep-sess");
    let f = t.write("f.txt", "foo foo bar");
    let p = Path::new(&f);
    let rx = build_regex("foo", false).unwrap();
    assert_eq!(replace_in_file(p, &rx, "baz", true), Some((f.clone(), 2)));
    assert_eq!(fs::read_to_string(p).unwrap(), "foo foo bar");
    assert_eq!(replace_in_file(p, &rx, "baz", false), Some((f.clone(), 2)));
    assert_eq!(fs::read_to_string(p).unwrap(), "baz baz bar");
    assert!(t.queue().contains("2 replacement(s)"));
    assert_eq!(replace_in_file(p, &rx, "baz", false), None, "no hits");
    assert_eq!(replace_in_file(&t.path("none"), &rx, "x", false), None);
    let caps = build_regex("(b)a(r)", true).unwrap();
    replace_in_file(p, &caps, "${2}a${1}", false).unwrap();
    assert_eq!(fs::read_to_string(p).unwrap(), "baz baz rab");
}

#[test]
fn literal_mode_writes_dollar_replacement_verbatim() {
    let t = TestEnv::new("rep-dollar");
    let f = t.write("price.txt", "cost: PRICE");
    let rx = build_regex("PRICE", false).unwrap();
    replace_in_file(Path::new(&f), &rx, &replacement_for("$5 or $name", false), false).unwrap();
    assert_eq!(fs::read_to_string(&f).unwrap(), "cost: $5 or $name");
}

#[test]
fn regex_mode_keeps_group_expansion() {
    assert_eq!(replacement_for("${1}x$2", true), "${1}x$2");
    assert_eq!(replacement_for("$$", false), "$$$$");
}

#[test]
fn render_receipt_plain_and_colored() {
    let _t = TestEnv::new("rep-receipt");
    let per: Vec<(String, usize)> = (0..7).map(|i| (format!("d/f{i}.rs"), i + 1)).collect();
    let r = render_receipt("a", "b", false, &per);
    let lines: Vec<&str> = r.lines().collect();
    assert_eq!(lines[0], "REPLACE 28 replacement(s) across 7 file(s)  (\"a\" -> \"b\")");
    assert_eq!(lines[1], "  - d/f0.rs (1)");
    assert_eq!(lines.len(), 7);
    assert_eq!(lines[6], "  ... (+2 more files)");
    assert_eq!(render_receipt("a", "b", true, &[]), "DRY-RUN 0 replacement(s) across 0 file(s)  (\"a\" -> \"b\")");
    set_color_override(true);
    let c = render_receipt("a", "b", true, &per[..1]);
    assert_eq!(strip_ansi(&c), "⇄ DRY-RUN 1 replacement(s) across 1 file(s)  (\"a\" -> \"b\")\n  • d/f0.rs (1)");
}

#[test]
fn run_cli_replace_end_to_end() {
    let mut t = TestEnv::new("rep-run");
    t.write("src/a.rs", "let old = 1;");
    t.write("src/b.txt", "old");
    let dir = t.path("src").to_string_lossy().into_owned();
    assert_eq!(run_cli_replace(&sv(&["old", "new", &dir, "--dry-run"])), 0);
    assert_eq!(fs::read_to_string(t.path("src/a.rs")).unwrap(), "let old = 1;");
    assert_eq!(run_cli_replace(&sv(&["old", "new", &dir, "-g", "*.rs"])), 0);
    assert_eq!(fs::read_to_string(t.path("src/a.rs")).unwrap(), "let new = 1;");
    assert_eq!(fs::read_to_string(t.path("src/b.txt")).unwrap(), "old");
    assert!(t.metrics().contains("\"tool\":\"replace_in_files\""));
    assert_eq!(run_cli_replace(&sv(&["only-pattern"])), 2);
    assert_eq!(run_cli_replace(&sv(&["(", "x", &dir, "-E"])), 1);
    assert_eq!(run_cli_replace(&sv(&["-h"])), 0);
    // no paths -> current directory
    let root = t.root().to_path_buf();
    t.chdir(&root.join("src"));
    assert_eq!(run_cli_replace(&sv(&["old", "fresh"])), 0);
    assert_eq!(fs::read_to_string(t.path("src/b.txt")).unwrap(), "fresh");
}

#[cfg(unix)]
#[test]
fn collect_targets_skips_links() {
    let t = TestEnv::new("rep-links");
    t.write("out/a.txt", "x");
    t.write("in/credentials.ts", "x");
    t.write("in/credentials-prod/db.txt", "x");
    std::os::unix::fs::symlink("../out/a.txt", t.root().join("in/file.txt")).unwrap();
    std::os::unix::fs::symlink("../out", t.root().join("in/dir")).unwrap();
    let (base, mut found) = (t.root().join("in"), Vec::new());
    let mut left_out = Vec::new();
    collect_targets(&base, &base, None, &mut found, &mut left_out);
    assert_eq!(found, [base.join("credentials.ts")]);
    assert_eq!(left_out, [display_full(&base.join("credentials-prod/db.txt"))]);
}
