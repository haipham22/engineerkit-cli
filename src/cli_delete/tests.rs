use super::*;
use crate::cli_style::tests_support::{sv, TempDir, TestEnv};
use std::path::PathBuf;

#[test]
fn short_combo_detection_and_application() {
    for ok in ["-f", "-r", "-R", "-rf", "-Rf", "-frR"] { assert!(is_short_combo(ok), "{ok}"); }
    for bad in ["-", "--force", "-x", "-rfx", "f", ""] { assert!(!is_short_combo(bad), "{bad}"); }
    let mut o = RmOpts::default();
    apply_short_combo(&mut o, "f");
    assert!(o.force && !o.recursive);
    apply_short_combo(&mut o, "R");
    assert!(o.recursive);
}

#[test]
fn take_rm_flag_cases() {
    let _t = TestEnv::new("rm-flags");
    let (mut o, mut end) = (RmOpts::default(), false);
    assert_eq!(take_rm_flag("--force", &mut o, &mut end), Ok(true));
    assert_eq!(take_rm_flag("--recursive", &mut o, &mut end), Ok(true));
    assert!(o.force && o.recursive);
    assert_eq!(take_rm_flag("--no-diff", &mut o, &mut end), Ok(true));
    assert_eq!(take_rm_flag("file.txt", &mut o, &mut end), Ok(false));
    assert_eq!(take_rm_flag("-z", &mut o, &mut end), Err(2));
    assert_eq!(take_rm_flag("--help", &mut o, &mut end), Err(0));
    assert_eq!(take_rm_flag("-h", &mut o, &mut end), Err(0));
    assert_eq!(take_rm_flag("--", &mut o, &mut end), Ok(true));
    assert!(end);
}

#[test]
fn parse_rm_args_collects_targets() {
    let _t = TestEnv::new("rm-parse");
    let args = sv(&["-rf", "a", "--", "-f", "b"]);
    let (o, targets) = parse_rm_args(&args).unwrap_or_else(|c| panic!("exit {c}"));
    assert!(o.force && o.recursive);
    assert_eq!(targets, vec!["a", "-f", "b"]);
    assert_eq!(parse_rm_args(&sv(&["-f"])).err(), Some(2), "no targets");
    assert_eq!(parse_rm_args(&sv(&["--bogus", "a"])).err(), Some(2));
    assert_eq!(parse_rm_args(&sv(&["--help"])).err(), Some(0));
}

#[test]
fn count_dir_files_recurses_and_sums_bytes() {
    let d = TempDir::new("rm-count");
    d.write("a.txt", "12345");
    d.write("sub/b.txt", "123");
    d.write("sub/deeper/c.txt", "");
    assert_eq!(count_dir_files(d.path()), (3, 8));
    assert_eq!(count_dir_files(&d.path().join("nope")), (0, 0));
}

#[test]
fn is_unsafe_target_protects_roots() {
    let t = TestEnv::new("rm-unsafe");
    for raw in ["", ".", "..", "/", "~", "./", "  /  "] { assert!(is_unsafe_target(raw, Path::new(raw)), "{raw:?}"); }
    assert!(is_unsafe_target("repo/.git", Path::new("repo/.git")));
    let home = t.path("home");
    assert!(is_unsafe_target(&home.to_string_lossy(), &home), "HOME is protected");
    let cwd = env::current_dir().unwrap();
    assert!(is_unsafe_target(&cwd.to_string_lossy(), &cwd), "cwd is protected");
    let f = t.write("ok.txt", "x");
    assert!(!is_unsafe_target(&f, Path::new(&f)));
    let missing = t.path("missing").to_string_lossy().into_owned();
    assert!(!is_unsafe_target(&missing, Path::new(&missing)));
}

#[test]
fn run_cli_rm_file_records_metric_and_queue() {
    let mut t = TestEnv::new("rm-file");
    t.set("CLAUDE_SESSION_ID", "rm-sess");
    let f = t.write("doc.txt", "one\ntwo\n");
    assert_eq!(run_cli_rm(&sv(&[&f])), 0);
    assert!(!Path::new(&f).exists());
    assert!(t.metrics().contains("\"tool\":\"delete_file\""));
    let q = t.queue();
    assert!(q.contains("\"verb\":\"Delete\""), "{q}");
    assert!(q.contains("Removed 2 lines (-2, 8B)"), "{q}");
    assert!(q.contains("-one\\n-two"), "{q}");
}

#[test]
fn run_cli_rm_single_line_file_with_diff_preview() {
    let t = TestEnv::new("rm-file2");
    let f = t.write("one.txt", "only");
    assert_eq!(run_cli_rm(&sv(&["--diff", &f])), 0);
    assert!(!Path::new(&f).exists());
    // binary (non-UTF-8) content still removed, falling back to raw size
    let p = t.path("bin.dat");
    fs::write(&p, [0xff, 0xfe, 0x00]).unwrap();
    assert_eq!(run_cli_rm(&sv(&[&p.to_string_lossy()])), 0);
    assert!(!p.exists());
}

#[test]
fn run_cli_rm_directory_requires_recursive() {
    let mut t = TestEnv::new("rm-dir");
    t.set("CLAUDE_SESSION_ID", "rm-dir-sess");
    t.write("tree/a.txt", "aa");
    t.write("tree/sub/b.txt", "bbb");
    let dir = t.path("tree").to_string_lossy().into_owned();
    assert_eq!(run_cli_rm(&sv(&[&dir])), 1);
    assert!(Path::new(&dir).exists());
    assert_eq!(run_cli_rm(&sv(&["-r", &format!("{dir}/")])), 0);
    assert!(!Path::new(&dir).exists());
    assert!(t.queue().contains("Removed directory (2 files, 5B)"));
}

#[test]
fn run_cli_rm_missing_and_protected() {
    let t = TestEnv::new("rm-missing");
    let missing = t.path("ghost.txt").to_string_lossy().into_owned();
    assert_eq!(run_cli_rm(&sv(&[&missing])), 1);
    assert_eq!(run_cli_rm(&sv(&["-f", &missing])), 0);
    assert_eq!(run_cli_rm(&sv(&["-rf", "."])), 1, "protected path refused");
    assert_eq!(run_cli_rm(&sv(&[".env"])), 2, "privacy-blocked path");
    assert_eq!(run_cli_rm(&sv(&[])), 2);
    // stops at the first failing target
    let keep = t.write("keep.txt", "k");
    assert_eq!(run_cli_rm(&sv(&[&missing, &keep])), 1);
    assert!(Path::new(&keep).exists());
}

#[cfg(unix)]
#[test]
fn run_cli_rm_symlink_to_dir_removes_link_only() {
    let t = TestEnv::new("rm-link");
    t.write("real/x.txt", "x");
    let link = t.path("link");
    std::os::unix::fs::symlink(t.path("real"), &link).unwrap();
    assert_eq!(run_cli_rm(&sv(&[&link.to_string_lossy()])), 0);
    assert!(!link.exists() && t.path("real/x.txt").exists());
}

#[test]
fn take_shell_rm_flag_cases() {
    let (mut o, mut end) = (RmOpts::default(), false);
    assert_eq!(take_shell_rm_flag("--force", &mut o, &mut end), Ok(true));
    assert_eq!(take_shell_rm_flag("--recursive", &mut o, &mut end), Ok(true));
    assert_eq!(take_shell_rm_flag("-rf", &mut o, &mut end), Ok(true));
    assert_eq!(take_shell_rm_flag("-i", &mut o, &mut end), Err(()));
    assert_eq!(take_shell_rm_flag("x", &mut o, &mut end), Ok(false));
    assert_eq!(take_shell_rm_flag("--", &mut o, &mut end), Ok(true));
    assert!(end);
}

#[test]
fn parse_shell_rm_redirect_builds_hint() {
    let t = TestEnv::new("rm-shell");
    let root = fs::canonicalize(t.root()).unwrap();
    let roots: Vec<PathBuf> = vec![root.clone()];
    t.write("a.txt", "a");
    t.write("d/b.txt", "b");
    let toks = |v: &[&str]| sv(v);
    assert!(parse_shell_rm_redirect(&toks(&["rm"]), &root, &roots).is_none());
    assert!(parse_shell_rm_redirect(&toks(&["rm", "-f"]), &root, &roots).is_none(), "no paths");
    assert!(parse_shell_rm_redirect(&toks(&["rm", "-i", "a.txt"]), &root, &roots).is_none(), "unsupported flag");
    assert!(parse_shell_rm_redirect(&toks(&["rm", "/etc/passwd"]), &root, &roots).is_none(), "outside roots");
    let (msg, paths) = parse_shell_rm_redirect(&toks(&["rm", "a.txt"]), &root, &roots).unwrap();
    assert_eq!(msg, "File CLI Routing: avoid raw shell rm on workspace files — run `ek rm a.txt`.");
    assert_eq!(paths, vec![root.join("a.txt").to_string_lossy().into_owned()]);
    for (flags, want) in [(vec!["-rf"], "ek rm -rf d"), (vec!["-f"], "ek rm -f d"), (vec!["--recursive"], "ek rm -r d")] {
        let mut v = vec!["rm"];
        v.extend(flags);
        v.push("d");
        let (msg, _) = parse_shell_rm_redirect(&toks(&v), &root, &roots).unwrap();
        assert!(msg.contains(&format!("`{want}`")), "{msg}");
    }
    let (msg, paths) = parse_shell_rm_redirect(&toks(&["rm", "--", "a.txt", "d/b.txt"]), &root, &roots).unwrap();
    assert!(msg.contains("`ek rm a.txt d/b.txt`"), "{msg}");
    assert_eq!(paths.len(), 2);
}
