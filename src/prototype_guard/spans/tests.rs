use super::*;
use serde_json::json;

#[test]
fn root_line_spans_single_multi_and_unterminated() {
    assert_eq!(root_line_spans(&[":root { --a: #fff; }"]), vec![(0, 0)]);
    let lines = ["a {}", ":root {", "  --a: #fff;", "  @media x { b {} }", "}", "c { }"];
    assert_eq!(root_line_spans(&lines), vec![(1, 4)]);
    let open = ["x", ":root {", "  --a: 1;"];
    assert_eq!(root_line_spans(&open), vec![(1, 2)]);
    assert!(root_line_spans(&[":root", "{", "}"]).is_empty(), ":root without '{{' on same line is not a span");
    assert!(root_line_spans(&[]).is_empty());
}

#[test]
fn root_line_spans_multiple_blocks() {
    let lines = [":root {", "}", "body {}", "  :root { --b: 1; }"];
    assert_eq!(root_line_spans(&lines), vec![(0, 1), (3, 3)]);
}

#[test]
fn edit_pairs_for_edit_and_multiedit() {
    let e = json!({"old_string": "o", "new_string": "n"});
    assert_eq!(edit_pairs("Edit", &e), vec![("o".to_string(), "n".to_string())]);
    let m = json!({"edits": [{"old_string": "a", "new_string": "b"}, {"new_string": "c"}]});
    assert_eq!(edit_pairs("MultiEdit", &m), vec![("a".into(), "b".into()), (String::new(), "c".into())]);
    assert!(edit_pairs("MultiEdit", &json!({})).is_empty());
    assert_eq!(str_field(&json!({"k": 1}), "k"), "");
}

#[test]
fn old_inside_root_detects_location() {
    let disk = "body {}\n:root {\n  --a: #fff;\n  --b: #000;\n}\n";
    let lines: Vec<&str> = disk.lines().collect();
    assert!(old_inside_root(disk, &lines, "--a: #fff;\n  --b: #000;"));
    assert!(!old_inside_root(disk, &lines, "body {}"));
    assert!(!old_inside_root(disk, &lines, "missing"));
    assert!(!old_inside_root(disk, &lines, ""));
    assert!(!old_inside_root("", &[], "x"));
}

#[test]
fn color_spans_exempt_write_uses_new_content() {
    let input = json!({"content": "a {}\n:root {\n --x: #fff;\n}"});
    assert_eq!(color_spans_exempt("Write", &input, ""), vec![(1, 3)]);
    assert!(color_spans_exempt("Write", &json!({}), "").is_empty());
}

#[test]
fn color_spans_exempt_edit_inside_disk_root_exempts_everything() {
    let disk = ":root {\n  --a: #fff;\n}\n";
    let input = json!({"old_string": "--a: #fff;", "new_string": "--a: #000;"});
    assert_eq!(color_spans_exempt("Edit", &input, disk), vec![(0, 1_000_000_000)]);
    let outside = json!({"old_string": "nope", "new_string": ":root { --c: #111; }"});
    assert_eq!(color_spans_exempt("Edit", &outside, disk), vec![(0, 0)]);
    let multi = json!({"edits": [{"old_string": "--a: #fff;", "new_string": "x"}, {"old_string": "", "new_string": "y"}]});
    assert_eq!(color_spans_exempt("MultiEdit", &multi, disk), vec![(0, 1_000_000_000)]);
}
