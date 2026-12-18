use super::*;
use crate::cli_style::tests_support::{sv, TestEnv};

#[test]
fn run_cli_write_new_and_overwrite() {
    let mut t = TestEnv::new("ew-write");
    t.set("CLAUDE_SESSION_ID", "w-sess");
    let f = t.path("nested/dir/new.txt").to_string_lossy().into_owned();
    assert_eq!(run_cli_write(&sv(&[&f, "--text", "one\ntwo\n", "--no-diff"])), 0);
    assert_eq!(fs::read_to_string(&f).unwrap(), "one\ntwo\n");
    assert!(t.metrics().contains("\"tool\":\"write_file\""));
    assert!(t.queue().contains("Wrote 2 lines (+2, 8B)"), "{}", t.queue());
    let big: String = (0..20).map(|i| format!("l{i}\n")).collect();
    assert_eq!(run_cli_write(&sv(&[&f, "--content", &big])), 0);
    assert_eq!(run_cli_write(&sv(&["--stdin", "-", &f, "--text", "x", "ignored-second-file", "--bogus"])), 0);
    assert_eq!(fs::read_to_string(&f).unwrap(), "x");
    assert!(t.queue().contains("Overwrote 2 -> 20 lines"), "{}", t.queue());
    assert!(t.queue().contains("Overwrote 20 -> 1 lines (1B)"));
    let one = t.path("one.txt").to_string_lossy().into_owned();
    assert_eq!(run_cli_write(&sv(&[&one, "--text", "solo"])), 0);
    assert!(t.queue().contains("Wrote 1 line (+1, 4B)"));
}

#[test]
fn run_cli_write_errors() {
    let t = TestEnv::new("ew-write-err");
    assert_eq!(run_cli_write(&sv(&["--text", "x"])), 2, "missing file");
    assert_eq!(run_cli_write(&sv(&[".env", "--text", "x"])), 2, "privacy block");
    assert_eq!(run_cli_write(&sv(&["-h"])), 0);
    let blocker = t.write("blocker", "x");
    assert_eq!(run_cli_write(&sv(&[&format!("{blocker}/sub/f.txt"), "--text", "x"])), 1, "mkdir fails under a file");
    let dir = t.path("adir");
    fs::create_dir_all(&dir).unwrap();
    assert_eq!(run_cli_write(&sv(&[&dir.to_string_lossy(), "--text", "x"])), 1, "cannot write over a directory");
}

#[test]
fn parse_edit_args_flags() {
    let _t = TestEnv::new("ew-args");
    let a = parse_edit_args(&sv(&["f", "--old", "a", "--new", "b", "--old-text", "c", "--new-text", "d", "--json-stdin", "--diff", "g", "--zz"])).unwrap_or_else(|c| panic!("{c}"));
    assert_eq!(a.file.as_deref(), Some("f"));
    assert_eq!((a.olds, a.news, a.json_stdin), (sv(&["a", "c"]), sv(&["b", "d"]), true));
    assert!(parse_edit_args(&sv(&["--spec-stdin"])).unwrap_or_default().json_stdin);
    assert_eq!(parse_edit_args(&sv(&["--help"])).err(), Some(0));
    let a = parse_edit_args(&sv(&["f", "--old"])).unwrap_or_else(|c| panic!("{c}"));
    assert!(a.olds.is_empty(), "flag without value is skipped");
}

#[test]
fn json_str_and_edits_from_json() {
    let _t = TestEnv::new("ew-json");
    let v = serde_json::json!({"oldText": "o", "new_text": "n"});
    assert_eq!(json_str(&v, "old_text", "oldText"), Some("o"));
    assert_eq!(json_str(&v, "new_text", "newText"), Some("n"));
    assert_eq!(json_str(&v, "missing", "alsoMissing"), None);
    let multi = r#"{"edits": [{"old_text": "a", "new_text": "b"}, {"oldText": "c", "newText": "d"}, {"old_text": "skip"}]}"#;
    assert_eq!(edits_from_json(multi).unwrap(), vec![("a".into(), "b".into()), ("c".into(), "d".into())]);
    assert_eq!(edits_from_json(r#"{"old_text": "x"}"#).unwrap(), vec![("x".to_string(), String::new())]);
    assert_eq!(edits_from_json(r#"{"new_text": "x"}"#).err(), Some(2));
    assert_eq!(edits_from_json("not json").err(), Some(2));
}

#[test]
fn collect_edits_requires_pairs() {
    let _t = TestEnv::new("ew-collect");
    let a = EditArgs { olds: sv(&["a"]), news: sv(&["b"]), ..Default::default() };
    assert_eq!(collect_edits(a).unwrap(), vec![("a".to_string(), "b".to_string())]);
    assert_eq!(collect_edits(EditArgs::default()).err(), Some(2));
    let a = EditArgs { olds: sv(&["a", "c"]), news: sv(&["b"]), ..Default::default() };
    assert_eq!(collect_edits(a).err(), Some(2));
}

#[test]
fn apply_edits_stats_and_missing() {
    let _t = TestEnv::new("ew-apply");
    let mut c = "x\ny\nx\n".to_string();
    let st = apply_edits(&mut c, &[("x".into(), "A\nB".into()), ("y\nx".into(), "".into())], "f").unwrap();
    assert_eq!(c, "A\nB\n\n", "replacen replaces only the first match");
    assert_eq!((st.added, st.removed, st.max_old_l), (2, 3, 2));
    let mut c2 = "abc".to_string();
    assert_eq!(apply_edits(&mut c2, &[("zzz".into(), "q".into())], "f").err(), Some(1));
    let mut c3 = "abc".to_string();
    let st = apply_edits(&mut c3, &[("".into(), "pre-".into())], "f").unwrap();
    assert_eq!((c3.as_str(), st.removed), ("pre-abc", 1), "empty old_text counts as one line and prepends");
}

#[test]
fn edit_tip_rules() {
    let _t = TestEnv::new("ew-tip");
    assert_eq!(edit_tip("CFG.JSON", 1).unwrap(), "tip: prefer `ek patch-json <file> --set k=v` for JSON edits");
    assert_eq!(edit_tip("a.rs", 8).unwrap(), "tip: old_text was 8L - prefer `ek patch` for >=8L blocks");
    assert_eq!(edit_tip("a.rs", 7), None);
}

#[test]
fn run_cli_edit_end_to_end() {
    let mut t = TestEnv::new("ew-edit");
    t.set("CLAUDE_SESSION_ID", "e-sess");
    let f = t.write("a.rs", "fn main() {\n    old();\n}\n");
    assert_eq!(run_cli_edit(&sv(&[&f, "--old", "old()", "--new", "new()"])), 0);
    assert_eq!(fs::read_to_string(&f).unwrap(), "fn main() {\n    new();\n}\n");
    assert!(t.metrics().contains("\"tool\":\"edit_file\""));
    assert!(t.queue().contains("-    old();\\n+    new();"), "{}", t.queue());
    let j = t.write("c.json", "{\"a\": 1}");
    assert_eq!(run_cli_edit(&sv(&[&j, "--old", "1", "--new", "2"])), 0);
    assert_eq!(fs::read_to_string(&j).unwrap(), "{\"a\": 2}");
    assert_eq!(run_cli_edit(&sv(&[&j, "--old", "2}", "--new", "2"])), 1, "invalid JSON result rejected");
    assert_eq!(fs::read_to_string(&j).unwrap(), "{\"a\": 2}");
    assert_eq!(run_cli_edit(&sv(&[&f, "--old", "absent", "--new", "x"])), 1);
    assert_eq!(run_cli_edit(&sv(&[&f, "--old", "x"])), 2);
    assert_eq!(run_cli_edit(&sv(&["--old", "a", "--new", "b"])), 2);
    assert_eq!(run_cli_edit(&sv(&[".env", "--old", "a", "--new", "b"])), 2);
    assert_eq!(run_cli_edit(&sv(&[&t.path("none").to_string_lossy(), "--old", "a", "--new", "b"])), 1);
    assert_eq!(run_cli_edit(&sv(&["-h"])), 0);
}

#[test]
fn run_cli_edit_without_queue_or_diff() {
    let t = TestEnv::new("ew-edit2");
    let f = t.write("b.txt", "hello");
    assert_eq!(run_cli_edit(&sv(&[&f, "--old", "hello", "--new", "bye"])), 0);
    assert_eq!(fs::read_to_string(&f).unwrap(), "bye");
    assert_eq!(t.queue(), "");
}
