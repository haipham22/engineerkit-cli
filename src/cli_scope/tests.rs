use super::*;
use crate::cli_style::tests_support::{sv, TestEnv};

#[test]
fn parse_target_accepts_line_lists_only() {
    assert_eq!(parse_target("a b.py:3,17"), Some(("a b.py", vec![2, 16])));
    assert_eq!(parse_target("C:\\a.rs:3"), Some(("C:\\a.rs", vec![2])));
    for bad in ["a.py", "a.py:", "a.py:0", "a.py:3-5", ":3", "a.py:3,"] {
        assert_eq!(parse_target(bad), None, "{bad}");
    }
}

#[test]
fn overloads_stay_apart_and_unusable_files_are_skipped() {
    let t = TestEnv::new("scope");
    let api = t.write("api.py", "class Api:\n    def get(self):\n        return 1\n\n    def get(self, a):\n        return a\n");
    let secret = t.write(".env.py", "def key():\n    return 1\n");
    let mut out = Vec::new();
    scopes_of(&api, &[2, 5], &mut out);
    assert_eq!(out, vec![format!("  ↳ {api}:2-3 Api/get ← 3"), format!("  ↳ {api}:5-6 Api/get ← 6")]);
    out.clear();
    scopes_of(&secret, &[1], &mut out);
    scopes_of("no-such-file.py", &[1], &mut out);
    assert!(out.is_empty(), "{out:?}");
}

#[test]
fn exit_codes() {
    assert_eq!(run_cli_scope(&[]), 2);
    assert_eq!(run_cli_scope(&sv(&["--help"])), 0);
    assert_eq!(run_cli_scope(&sv(&["--", "no-such-file.py:1"])), 0);
    assert_eq!(run_cli_scope(&sv(&["a.py"])), 2);
}
