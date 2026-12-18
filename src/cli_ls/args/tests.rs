use super::*;
use crate::cli_style::tests_support::{sv, TestEnv};

fn parse(v: &[&str]) -> Result<LsOpts, i32> { parse_ls_args(&sv(v)) }

#[test]
fn defaults() {
    let _t = TestEnv::new("lsargs-def");
    let o = parse(&[]).unwrap_or_else(|c| panic!("{c}"));
    assert_eq!(o.dir, ".");
    assert!(!o.recursive && !o.reverse && o.sort_by == SortBy::Name);
    assert!(o.grep_pat.is_none() && o.s_line.is_none() && o.e_line.is_none() && o.max_c.is_none());
}

#[test]
fn flags_and_values() {
    let _t = TestEnv::new("lsargs-all");
    let o = parse(&["src", "-R", "-r", "--sort", "size", "-g", "rs$", "-s", "2", "-e", "5", "--max", "99", "--no-color", "--zz"]).unwrap_or_else(|c| panic!("{c}"));
    assert_eq!(o.dir, "src");
    assert!(o.recursive && o.reverse && o.sort_by == SortBy::Size);
    assert_eq!((o.grep_pat.as_deref(), o.s_line, o.e_line, o.max_c), (Some("rs$"), Some(2), Some(5), Some(99)));
    let o = parse(&["--recursive", "--reverse", "--sort=MTIME", "--grep", "x", "--start", "a", "--end-line", "3", "--max-chars", "7", "d"]).unwrap_or_else(|c| panic!("{c}"));
    assert!(o.recursive && o.reverse && o.sort_by == SortBy::Mtime);
    assert_eq!((o.s_line, o.e_line, o.max_c, o.dir.as_str()), (None, Some(3), Some(7), "d"));
    let o = parse(&["--start-line", "4", "--end", "6", "--sort", "lines"]).unwrap_or_else(|c| panic!("{c}"));
    assert!(o.sort_by == SortBy::Lines);
    assert_eq!((o.s_line, o.e_line), (Some(4), Some(6)));
}

#[test]
fn bundled_rr() {
    let _t = TestEnv::new("lsargs-rr");
    assert!(is_bundled_rr("-Rr") && is_bundled_rr("-rR") && is_bundled_rr("-RR"));
    assert!(!is_bundled_rr("-R") && !is_bundled_rr("--Rr") && !is_bundled_rr("-Rx"));
    let o = parse(&["-Rr"]).unwrap_or_else(|c| panic!("{c}"));
    assert!(o.recursive && o.reverse);
    let o = parse(&["-RR"]).unwrap_or_else(|c| panic!("{c}"));
    assert!(o.recursive && !o.reverse);
}

#[test]
fn errors_and_help() {
    let _t = TestEnv::new("lsargs-err");
    assert_eq!(parse(&["--sort", "bogus"]).err(), Some(2));
    assert_eq!(parse(&["--sort=nope"]).err(), Some(2));
    assert_eq!(parse(&["-h"]).err(), Some(0));
    assert_eq!(parse(&["--help"]).err(), Some(0));
    let o = parse(&["d", "--sort"]).unwrap_or_else(|c| panic!("{c}"));
    assert!(o.sort_by == SortBy::Name, "--sort without value is ignored");
}
