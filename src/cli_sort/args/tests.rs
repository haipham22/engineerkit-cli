use super::*;
use crate::cli_style::tests_support::{sv, TestEnv};

fn parse(v: &[&str]) -> Result<(SortOpts, Vec<String>), i32> { parse_sort_args(&sv(v)) }

#[test]
fn bundled_flag_detection() {
    assert!(is_bundled_flags("-unr"));
    assert!(is_bundled_flags("-fw"));
    assert!(!is_bundled_flags("-u"), "single flag is not a bundle");
    assert!(!is_bundled_flags("--un"));
    assert!(!is_bundled_flags("-ux"));
    assert!(!is_bundled_flags("un"));
}

#[test]
fn switches_long_and_short() {
    let _t = TestEnv::new("sortargs-sw");
    let (o, files) = parse(&["--unique", "--numeric", "--human-numeric", "--reverse", "--ignore-case", "--in-place", "a.txt"]).unwrap_or_else(|c| panic!("{c}"));
    assert!(o.unique && o.numeric && o.human && o.reverse && o.ignore_case && o.write);
    assert_eq!(files, vec!["a.txt"]);
    let (o, _) = parse(&["-u", "-n", "-h", "-r", "-f", "-w"]).unwrap_or_else(|c| panic!("{c}"));
    assert!(o.unique && o.numeric && o.human && o.reverse && o.ignore_case && o.write);
    let (o, _) = parse(&["-i", "--write"]).unwrap_or_else(|c| panic!("{c}"));
    assert!(o.ignore_case && o.write && !o.unique);
    let (o, files) = parse(&["-unrihfw", "-", "--no-diff", "b"]).unwrap_or_else(|c| panic!("{c}"));
    assert!(o.unique && o.numeric && o.reverse && o.ignore_case && o.human && o.write);
    assert_eq!(files, vec!["b"], "'-' and display flags are not files");
}

#[test]
fn valued_and_attached_options() {
    let _t = TestEnv::new("sortargs-val");
    let (o, _) = parse(&["-k", "2", "-t", ",", "-s", "3", "-e", "9", "--max", "50"]).unwrap_or_else(|c| panic!("{c}"));
    assert_eq!((o.key_col, o.sep.as_deref(), o.s_line, o.e_line, o.max_c), (Some(2), Some(","), Some(3), Some(9), Some(50)));
    let (o, _) = parse(&["--key", "3,4", "--field-separator", ":", "--start-line", "x", "--end-line", "4", "--max-chars", "y"]).unwrap_or_else(|c| panic!("{c}"));
    assert_eq!((o.key_col, o.sep.as_deref(), o.s_line, o.e_line, o.max_c), (Some(3), Some(":"), None, Some(4), None));
    let (o, _) = parse(&["--sep", ";", "--start", "1", "--end", "2"]).unwrap_or_else(|c| panic!("{c}"));
    assert_eq!((o.sep.as_deref(), o.s_line, o.e_line), (Some(";"), Some(1), Some(2)));
    let (o, _) = parse(&["--key=5", "--sep=|"]).unwrap_or_else(|c| panic!("{c}"));
    assert_eq!((o.key_col, o.sep.as_deref()), (Some(5), Some("|")));
    let (o, _) = parse(&["-k7", "-t\t"]).unwrap_or_else(|c| panic!("{c}"));
    assert_eq!((o.key_col, o.sep.as_deref()), (Some(7), Some("\t")));
}

#[test]
fn invalid_inputs_exit_codes() {
    let _t = TestEnv::new("sortargs-err");
    assert_eq!(parse(&["-k", "0"]).err(), Some(2));
    assert_eq!(parse(&["--key=x"]).err(), Some(2));
    assert_eq!(parse(&["-kz"]).err(), Some(2));
    assert_eq!(parse(&["--bogus"]).err(), Some(2));
    assert_eq!(parse(&["--help"]).err(), Some(0));
    // trailing "-k" without value is neither valued nor attached -> unknown option
    assert_eq!(parse(&["-k"]).err(), Some(2));
}
