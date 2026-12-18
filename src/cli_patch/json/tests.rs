use super::*;
use crate::cli_style::tests_support::{sv, TestEnv};
use serde_json::json;

fn obj(v: Value) -> Map<String, Value> { v.as_object().cloned().unwrap() }

#[test]
fn parse_args_collects_all_flags() {
    let _t = TestEnv::new("pj-args");
    let a = parse_args(&sv(&["f.json", "--set", "a=1", "-s", "b=x", "--del", "c", "--delete-key", "d", "--updates", "{}", "--delete", "[]", "--diff", "other", "--zz"])).unwrap_or_else(|c| panic!("{c}"));
    assert_eq!(a.file.as_deref(), Some("f.json"));
    assert_eq!(a.sets, vec!["a=1", "b=x"]);
    assert_eq!(a.dels, vec!["c", "d"]);
    assert_eq!((a.updates.as_deref(), a.delete.as_deref()), (Some("{}"), Some("[]")));
    assert_eq!(parse_args(&sv(&["--help"])).err(), Some(0));
}

#[test]
fn split_dotted_strips_quotes() {
    assert_eq!(split_dotted("a.b.c"), vec!["a", "b", "c"]);
    assert_eq!(split_dotted(" \"a.b\" "), vec!["a", "b"]);
    assert_eq!(split_dotted("'x'"), vec!["x"]);
    assert_eq!(split_dotted("..a..b."), vec!["a", "b"]);
    assert!(split_dotted("").is_empty());
    assert_eq!(split_dotted("\""), vec!["\""], "single quote char is not stripped");
}

#[test]
fn set_and_del_dotted() {
    let mut m = obj(json!({"a": 1, "b": {"c": 2}}));
    set_dotted(&mut m, &["b".into(), "d".into()], json!(3));
    set_dotted(&mut m, &["a".into(), "x".into()], json!(true));
    set_dotted(&mut m, &["n".into(), "m".into(), "o".into()], json!("v"));
    assert_eq!(Value::Object(m.clone()), json!({"a": {"x": true}, "b": {"c": 2, "d": 3}, "n": {"m": {"o": "v"}}}));
    assert!(del_dotted(&mut m, &["b".into(), "c".into()]));
    assert!(!del_dotted(&mut m, &["b".into(), "c".into()]));
    assert!(!del_dotted(&mut m, &[]));
    assert!(!del_dotted(&mut m, &["zz".into(), "q".into()]));
    assert!(del_dotted(&mut m, &["n".into()]));
    assert_eq!(Value::Object(m), json!({"a": {"x": true}, "b": {"d": 3}}));
}

#[test]
fn apply_all_orders_and_validates() {
    let _t = TestEnv::new("pj-apply");
    let mut m = obj(json!({"keep": 1, "gone": 2, "also": 3, "x": {"y": 1}}));
    let mut ch = Changes::default();
    let a = JsonArgs {
        updates: Some(r#"{"u.v": 5}"#.into()),
        sets: vec!["n=42".into(), "s=plain text".into(), "\"q.r\"=[1]".into(), "=ignored".into()],
        delete: Some(r#"["gone", 7, "missing"]"#.into()),
        dels: vec!["x.y".into()],
        ..Default::default()
    };
    apply_all(&mut m, a, &mut ch).unwrap();
    assert_eq!(Value::Object(m), json!({"keep": 1, "also": 3, "x": {}, "u": {"v": 5}, "n": 42, "s": "plain text", "q": {"r": [1]}}));
    assert_eq!((ch.updated, ch.removed), (4, 2));
    assert_eq!(ch.preview, vec!["  ~ u.v = 5", "  ~ n = 42", "  ~ s = \"plain text\"", "  ~ q.r = [1]", "  - gone", "  - x.y"]);

    let mut m2 = Map::new();
    let bad_upd = JsonArgs { updates: Some("[1]".into()), ..Default::default() };
    assert_eq!(apply_all(&mut m2, bad_upd, &mut Changes::default()).err(), Some(2));
    let bad_set = JsonArgs { sets: vec!["novalue".into()], ..Default::default() };
    assert_eq!(apply_all(&mut m2, bad_set, &mut Changes::default()).err(), Some(2));
    let bad_del = JsonArgs { delete: Some("not json".into()), ..Default::default() };
    assert_eq!(apply_all(&mut m2, bad_del, &mut Changes::default()), Ok(()), "unparseable --delete is ignored");
}

#[test]
fn run_cli_patch_json_end_to_end() {
    let mut t = TestEnv::new("pj-run");
    t.set("CLAUDE_SESSION_ID", "pj-sess");
    let f = t.write("c.json", "{\"a\": 1, \"b\": 2}");
    assert_eq!(run_cli_patch_json(&sv(&[&f, "--set", "a.z=true", "--del", "b"])), 0);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "{\n  \"a\": {\n    \"z\": true\n  }\n}\n");
    assert!(t.metrics().contains("\"tool\":\"patch_json\""));
    assert!(t.queue().contains("updated 1, deleted 1"));
    let arr = t.write("arr.json", "[1]");
    assert_eq!(run_cli_patch_json(&sv(&[&arr, "--set", "a=1"])), 1, "root must be object");
    let bad = t.write("bad.json", "{");
    assert_eq!(run_cli_patch_json(&sv(&[&bad, "--set", "a=1"])), 1);
    assert_eq!(run_cli_patch_json(&sv(&[&t.path("none.json").to_string_lossy()])), 1);
    assert_eq!(run_cli_patch_json(&sv(&["--set", "a=1"])), 2);
    assert_eq!(run_cli_patch_json(&sv(&[".env"])), 2);
    assert_eq!(run_cli_patch_json(&sv(&[&f, "--set", "oops"])), 2);
    assert_eq!(run_cli_patch_json(&sv(&["-h"])), 0);
}
