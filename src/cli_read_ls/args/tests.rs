use super::*;
use crate::cli_style::tests_support::{sv, TestEnv};

#[test]
fn parse_read_args_all_valued_options() {
    let _t = TestEnv::new("readargs-all");
    let o = parse_read_args(&sv(&[
        "a.rs", "-o", "--raw", "-s", "3", "-e", "9", "-t", "4", "-g", "fn", "-C", "2", "--json-path", "x.y",
        "--entry", "m.txt", "--max", "100", "b.rs", "--color", "--unknown",
    ])).unwrap_or_else(|c| panic!("exit {c}"));
    assert_eq!(o.files, vec!["a.rs", "b.rs"]);
    assert!(o.outline && o.raw_mode);
    assert_eq!((o.s_line, o.e_line, o.tail_n, o.ctx, o.max_c), (Some(3), Some(9), Some(4), 2, Some(100)));
    assert_eq!(o.grep_pat.as_deref(), Some("fn"));
    assert_eq!(o.jpath.as_deref(), Some("x.y"));
    assert_eq!(o.entry.as_deref(), Some("m.txt"));
}

#[test]
fn parse_read_args_aliases_and_invalid_numbers() {
    let _t = TestEnv::new("readargs-alias");
    let o = parse_read_args(&sv(&["--outline", "--start-line", "x", "--end", "2", "--tail", "0", "--context", "bad", "--max-chars", "-1", "f"])).unwrap_or_else(|c| panic!("exit {c}"));
    assert!(o.outline);
    assert_eq!((o.s_line, o.e_line, o.tail_n, o.ctx, o.max_c), (None, Some(2), None, 0, None));
    assert_eq!(o.files, vec!["f"]);
    let o = parse_read_args(&sv(&["--grep", "pat", "--start", "1", "--end-line", "5", "f", "-s"])).unwrap_or_else(|c| panic!("exit {c}"));
    assert_eq!(o.grep_pat.as_deref(), Some("pat"));
    assert_eq!((o.s_line, o.e_line), (Some(1), Some(5)));
    assert_eq!(o.files, vec!["f"], "trailing valued flag without value is ignored");
}

#[test]
fn parse_read_args_help_exits_zero() {
    let _t = TestEnv::new("readargs-help");
    assert_eq!(parse_read_args(&sv(&["f", "-h"])).err(), Some(0));
    assert_eq!(parse_read_args(&sv(&["--help"])).err(), Some(0));
}
