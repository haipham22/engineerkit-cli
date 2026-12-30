use super::*;
use crate::cli_style::tests_support::{sv, TestEnv};

fn spec(start: &str, end: Option<&str>, near: Option<usize>, text: &str) -> PatchSpec {
    PatchSpec { start: start.into(), end: end.map(String::from), near, new_text: text.into() }
}

#[test]
fn fail_returns_code() {
    assert_eq!(fail::<()>(3, "boom"), Err(3));
}

#[test]
fn validate_syntax_by_extension() {
    assert_eq!(validate_syntax("a.json", "{\"a\":1}"), Ok("json"));
    assert!(validate_syntax("A.JSON", "{bad").unwrap_err().starts_with("JSON syntax error: "));
    assert_eq!(validate_syntax("a.txt", "{bad"), Ok("ok"));
    assert_eq!(validate_syntax("noext", ""), Ok("ok"));
    assert_eq!(validate_syntax("a.py", "x = 1\n"), Ok("py-ts"), "clean parse skips the python3 subprocess");
    // a suspected error defers to python3, which is optional: reject when present, skip when absent
    match validate_syntax("a.py", "def (:\n") {
        Err(e) => assert!(e.starts_with("Python syntax error: ")),
        other => assert_eq!(other, Ok("ok"), "python3 unavailable -> skipped"),
    }
}

#[test]
fn find_anchor_line_cases() {
    let lines = ["fn a() {", "  x", "}", "fn b() {", "  x", "}"];
    assert!(find_anchor_line(&lines, "  ", 0, None).unwrap_err().contains("non-empty single line"));
    assert!(find_anchor_line(&lines, "a\nb", 0, None).unwrap_err().contains("non-empty single line"));
    assert_eq!(find_anchor_line(&lines, "missing", 2, None).unwrap_err(), "anchor not found after line 3: \"missing\"");
    assert_eq!(find_anchor_line(&lines, "fn b", 0, None), Ok(3));
    assert_eq!(find_anchor_line(&lines, "  x  ", 2, None), Ok(4), "trimmed needle, min_idx respected");
    let err = find_anchor_line(&lines, "x", 0, None).unwrap_err();
    assert_eq!(err, "ambiguous anchor \"x\" matched 2 lines (L2, L5); pass --near <line>");
    assert_eq!(find_anchor_line(&lines, "x", 0, Some(6)), Ok(4));
    assert_eq!(find_anchor_line(&lines, "x", 0, Some(1)), Ok(1));
    assert_eq!(find_anchor_line(&lines, "x", 0, Some(4)), Ok(4));
    assert!(find_anchor_line(&["x", "y", "x"], "x", 0, Some(2)).is_err(), "equidistant -> still ambiguous");
}

#[test]
fn parse_patch_args_flags() {
    let _t = TestEnv::new("patch-args");
    let a = parse_patch_args(&sv(&["f.rs", "--start", "s", "--end", "e", "--near", "7", "--text", "t", "--stdin", "-", "--no-diff", "extra", "--weird"])).unwrap_or_else(|c| panic!("{c}"));
    assert_eq!(a.file.as_deref(), Some("f.rs"));
    assert_eq!((a.start.as_deref(), a.end.as_deref(), a.near, a.text.as_deref()), (Some("s"), Some("e"), Some(7), Some("t")));
    assert!(a.json.is_none());
    let a = parse_patch_args(&sv(&["--start-anchor", "s", "--end-anchor", "e", "--near-line", "x", "--new-text", "n", "--json", "[]", "g"])).unwrap_or_else(|c| panic!("{c}"));
    assert_eq!((a.near, a.json.as_deref(), a.file.as_deref()), (None, Some("[]"), Some("g")));
    assert_eq!(parse_patch_args(&sv(&["--help"])).err(), Some(0));
    assert_eq!(parse_patch_args(&sv(&["-h"])).err(), Some(0));
    let a = parse_patch_args(&sv(&["f", "--start"])).unwrap_or_else(|c| panic!("{c}"));
    assert!(a.start.is_none(), "flag without value is skipped");
}

#[test]
fn spec_from_value_aliases() {
    let s = spec_from_value(serde_json::json!({"start_anchor": "a", "end_anchor": "b", "near_line": 3, "new_text": "n"})).unwrap();
    assert_eq!((s.start.as_str(), s.end.as_deref(), s.near, s.new_text.as_str()), ("a", Some("b"), Some(3), "n"));
    let s = spec_from_value(serde_json::json!({"start": "a", "end": "", "near": "x", "text": "t"})).unwrap();
    assert_eq!((s.end, s.near, s.new_text.as_str()), (None, None, "t"));
    assert!(spec_from_value(serde_json::json!({"start": "a"})).is_none());
    assert!(spec_from_value(serde_json::json!({"text": "a"})).is_none());
    assert!(spec_from_value(serde_json::json!({"start": 1, "text": "a"})).is_none());
}

#[test]
fn build_specs_from_json_and_flags() {
    let _t = TestEnv::new("patch-specs");
    let a = PatchArgs { json: Some(r#"[{"start":"a","text":"x"},{"bad":1},{"start":"b","text":"y"}]"#.into()), ..Default::default() };
    assert_eq!(build_specs(a).unwrap().len(), 2);
    let a = PatchArgs { json: Some(r#"{"start":"a","text":"x"}"#.into()), ..Default::default() };
    assert_eq!(build_specs(a).unwrap()[0].start, "a");
    assert_eq!(build_specs(PatchArgs { json: Some("{".into()), ..Default::default() }).err(), Some(2));
    assert_eq!(build_specs(PatchArgs { json: Some("[]".into()), ..Default::default() }).err(), Some(2));
    assert_eq!(build_specs(PatchArgs::default()).err(), Some(2), "no --start nor --json");
    let a = PatchArgs { start: Some("s".into()), end: Some("e".into()), near: Some(2), text: Some("t".into()), ..Default::default() };
    let s = build_specs(a).unwrap();
    assert_eq!((s[0].start.as_str(), s[0].end.as_deref(), s[0].near, s[0].new_text.as_str()), ("s", Some("e"), Some(2), "t"));
}

#[test]
fn resolve_and_apply_blocks() {
    let _t = TestEnv::new("patch-resolve");
    let orig = "a\nb\nc\nd\ne\n";
    let specs = vec![spec("b", Some("c"), None, "B1\nB2\nB3"), spec("e", None, None, "")];
    let (blocks, input, added) = resolve_blocks(orig, &specs).unwrap();
    assert_eq!(blocks, vec![(4, 4, ""), (1, 2, "B1\nB2\nB3")], "sorted bottom-up");
    assert_eq!((input, added), (3, 3));
    assert_eq!(apply_blocks(orig, blocks), "a\nB1\nB2\nB3\nd\n");
    let overlapping = vec![spec("b", Some("d"), None, "x"), spec("c", None, None, "y")];
    assert_eq!(resolve_blocks(orig, &overlapping).err(), Some(1));
    assert_eq!(resolve_blocks(orig, &[spec("zzz", None, None, "")]).err(), Some(1));
    // end anchor must come at/after the start
    assert_eq!(resolve_spec(&["x", "s", "e"], &spec("s", Some("x"), None, "")), Err("anchor not found after line 2: \"x\"".into()));
    assert_eq!(resolve_spec(&["s", "e", "e"], &spec("s", Some("e"), Some(1), "")), Ok((0, 1)), "near clamped to start+1");
    // file without trailing newline / emptied file
    assert_eq!(apply_blocks("a\nb", vec![(0, 0, "z")]), "z\nb");
    assert_eq!(apply_blocks("a\n", vec![(0, 0, "")]), "");
}

#[test]
fn run_cli_patch_end_to_end() {
    let mut t = TestEnv::new("patch-run");
    t.set("CLAUDE_SESSION_ID", "patch-sess");
    let f = t.write("code.txt", "one\ntwo\nthree\n");
    assert_eq!(run_cli_patch(&sv(&[&f, "--start", "two", "--text", "TWO\n2b"])), 0);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "one\nTWO\n2b\nthree\n");
    assert!(t.metrics().contains("\"tool\":\"patch_anchor\""));
    assert!(t.queue().contains("Added 2 lines, removed 1 line"), "{}", t.queue());
    let j = t.write("c.json", "{\n  \"a\": 1\n}\n");
    assert_eq!(run_cli_patch(&sv(&[&j, "--json", r#"[{"start":"\"a\"","text":"  \"a\": 2"}]"#])), 0);
    assert_eq!(std::fs::read_to_string(&j).unwrap(), "{\n  \"a\": 2\n}\n");
    assert!(t.queue().contains("(syntax:json)"));
    assert_eq!(run_cli_patch(&sv(&[&j, "--start", "\"a\"", "--text", "  \"a\": "])), 1, "invalid JSON result rejected");
    assert_eq!(std::fs::read_to_string(&j).unwrap(), "{\n  \"a\": 2\n}\n", "file untouched on syntax error");
    assert_eq!(run_cli_patch(&sv(&["--start", "x"])), 2, "missing file arg");
    assert_eq!(run_cli_patch(&sv(&[".env", "--start", "x"])), 2, "privacy block");
    assert_eq!(run_cli_patch(&sv(&[&t.path("nope").to_string_lossy(), "--start", "x", "--text", ""])), 1);
    assert_eq!(run_cli_patch(&sv(&[&f, "--start", "absent", "--text", ""])), 1);
    assert_eq!(run_cli_patch(&sv(&["--help"])), 0);
}

#[test]
fn a_patch_keeps_every_other_byte_or_changes_nothing() {
    let run = |orig: &str, text: &str| resolve_blocks(orig, &[spec("dev", None, None, text)]).map(|(b, _, _)| apply_blocks(orig, b));
    for (orig, want) in [("a\r\ndev\r\nb\r\n", "a\r\nx\r\ny\r\nb\r\n"), ("a\r\ndev", "a\r\nx\r\ny"), ("a\ndev\r\nb\n", "a\nx\r\ny\r\nb\n"), ("a\rb\ndev\n", "a\rb\nx\ny\n")] {
        assert_eq!(run(orig, "x\ny\n").unwrap(), want, "{orig:?}");
    }
    for orig in ["a\rdev\rb\r", "a\n10%\r50%\rdev\nb\n"] { assert_eq!(run(orig, "x"), Err(1), "{orig:?}"); }
}
